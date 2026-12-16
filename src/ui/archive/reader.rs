//! One reader for the album. Replacing a request drops its receiver so a slow
//! read cannot update the next page, or hold up scrolling with stale work.
use super::*;
use std::{
    path::Path,
    sync::{Arc, Weak, mpsc},
    time::SystemTime,
};

pub(super) struct Preview {
    data: persistence::SavePreview,
    modified: Option<SystemTime>,
    backup: bool,
}

impl Preview {
    pub(super) fn read(path: &Path) -> Option<Self> {
        let (data, source) = persistence::read_preview(path).ok()?;
        let modified = source.metadata().and_then(|m| m.modified()).ok();
        Some(Self {
            data,
            modified,
            backup: source != path,
        })
    }

    pub(super) fn card(self, ui: &Ui, slot: usize) -> Option<Card> {
        self.card_inner(ui, slot, true)
    }

    /// Latest-save probing must reject unusable previews, not placeholder them.
    pub(super) fn card_strict(self, ui: &Ui, slot: usize) -> Option<Card> {
        self.card_inner(ui, slot, false)
    }

    fn card_inner(self, ui: &Ui, slot: usize, placeholder: bool) -> Option<Card> {
        let saved_at = self.data.saved_at;
        let mut card = match ui.archive_card(self.data, slot, self.modified) {
            Ok(card) => card,
            Err(reason) if !placeholder => return None,
            Err(reason) => {
                // The snapshot parses, so the save is probably loadable;
                // only its preview failed. Placeholder, not "corrupt".
                eprintln!("存档槽 {slot} 预览不可用（{reason}），仍可尝试读取");
                Card {
                    picture: Vec::new(),
                    date: "—".to_owned(),
                    title: format!("存档 {slot:02}"),
                    line: format!("预览不可用（{reason}），仍可尝试读取"),
                    saved_at: saved_at
                        .and_then(|secs| {
                            chrono::DateTime::from_timestamp(secs as i64, 0)
                                .map(|t| t.with_timezone(&chrono::Local))
                        })
                        .map(|time| time.format("保存于  %Y.%m.%d   %H:%M").to_string())
                        .unwrap_or_default(),
                }
            }
        };
        if self.backup {
            card.saved_at = card.saved_at.replacen("保存于", "备份于", 1);
        }
        Some(card)
    }
}

pub(super) enum Event {
    Index {
        occupied: BTreeSet<usize>,
        quick: bool,
        resume: bool,
        branches: std::io::Result<Vec<PathBuf>>,
    },
    Latest(usize, Box<Preview>),
    Row(usize, Option<Box<Preview>>),
}

pub(super) enum Request {
    Open { dir: PathBuf, load: bool },
    Page(Vec<(usize, PathBuf)>),
}

impl Request {
    fn run(self, token: Weak<()>, out: mpsc::SyncSender<Event>) {
        let cancelled = || token.strong_count() == 0;
        if cancelled() {
            return;
        }
        match self {
            Self::Open { dir, load } => {
                let occupied = clannad_legacy::apply::occupied_slots(&dir);
                let mut newest = Vec::new();
                if load {
                    for &id in &occupied {
                        if cancelled() {
                            return;
                        }
                        let path = dir.join(format!("slot-{id}.json"));
                        if let Ok(meta) = path.metadata()
                            && meta.is_file()
                        {
                            // Console save files report no mtime; rank by
                            // the time stamped into the save when present.
                            let stamped = persistence::read_preview(&path)
                                .ok()
                                .and_then(|(preview, _)| preview.saved_at)
                                .and_then(|secs| {
                                    std::time::UNIX_EPOCH
                                        .checked_add(std::time::Duration::from_secs(secs))
                                });
                            // saved_at first (console files have no mtime),
                            // mtime as tiebreak for same-second saves.
                            newest.push((
                                std::cmp::Reverse((
                                    stamped.or_else(|| meta.modified().ok()),
                                    meta.modified().ok(),
                                )),
                                id,
                            ));
                        }
                    }
                    newest.sort_unstable();
                }
                if out
                    .send(Event::Index {
                        occupied,
                        branches: if load {
                            save_files::branch_paths_in(&dir)
                        } else {
                            Ok(Vec::new())
                        },
                        quick: dir.join("quick.json").is_file(),
                        resume: dir.join("resume.json").is_file(),
                    })
                    .is_err()
                {
                    return;
                }
                // Only the UI has the story catalog needed to validate a candidate.
                for (_, id) in newest {
                    if cancelled() {
                        return;
                    }
                    if let Some(data) = Preview::read(&dir.join(format!("slot-{id}.json")))
                        && out.send(Event::Latest(id, Box::new(data))).is_err()
                    {
                        return;
                    }
                }
            }
            Self::Page(rows) => {
                for (id, path) in rows {
                    if cancelled() {
                        return;
                    }
                    let data = Preview::read(&path).map(Box::new);
                    if out.send(Event::Row(id, data)).is_err() {
                        return;
                    }
                }
            }
        }
    }
}

type Work = (Request, Weak<()>, mpsc::SyncSender<Event>);

#[derive(Default)]
pub(super) struct Reader(Option<mpsc::Sender<Work>>);

pub(super) struct Pending {
    token: Arc<()>,
    pub events: mpsc::Receiver<Event>,
}

impl Reader {
    pub(super) fn start(&mut self, request: Request) -> Pending {
        let (out, events) = mpsc::sync_channel(2);
        let pending = Pending {
            token: Arc::new(()),
            events,
        };
        let tx = self.0.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<Work>();
            if let Err(error) = std::thread::Builder::new()
                .name("archive-reader".into())
                .spawn(move || {
                    for (request, token, out) in rx {
                        request.run(token, out);
                    }
                })
            {
                eprintln!("无法启动存档预览线程：{error}");
            }
            tx
        });
        if tx
            .send((request, Arc::downgrade(&pending.token), out))
            .is_err()
        {
            self.0 = None;
        }
        pending
    }
}
