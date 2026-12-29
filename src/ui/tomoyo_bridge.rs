//! Between the two stories. Keep this out of saves and scene history.
use super::*;
use winit::{
    event::MouseButton,
    keyboard::{Key, NamedKey},
};

const ROLL_LEAD: u64 = 21000;
const ROLL_END: u64 = 150000;
const ANSWERS: [Rect; 2] = [[314., 445., 300., 82.], [666., 445., 300., 82.]];

pub(super) enum Bridge {
    Intro(u64),
    Install { focus: usize },
    Import { error: Option<String>, focus: usize },
    Resume { focus: usize },
    Staff(u64),
}

impl Bridge {
    fn focus(&mut self) -> Option<&mut usize> {
        match self {
            Self::Install { focus } | Self::Import { focus, .. } | Self::Resume { focus } => {
                Some(focus)
            }
            _ => None,
        }
    }
}

impl Ui {
    pub(super) fn at_tomoyo_ending(&self) -> bool {
        !self.review_mode
            && self.tomoyo_unlocked()
            && self.director.is_story_ending()
            && self.director.state.message.as_deref() == Some(Director::TOMOYO_END)
    }

    // Only called on a live End cue, never while reopening a finished autosave.
    pub(super) fn bridge_after_ending(&mut self) {
        if self.at_tomoyo_ending() {
            self.book.presentation.bridge = crate::tomoyo_after::bridge_style();
            self.book.unlock_notice = false;
            self.bridge = Some(Bridge::Intro(0));
        } else if self.book.linked
            && !self.review_mode
            && self.director.state.message.as_deref() == Some("ta5007.e003822")
            && self.director.state.music.resource.as_deref() == Some("BGM14")
            && crate::audio::sources::current().original_path.is_some()
        {
            // SEEN6000 has completed. The school sheets have a 21s lead-in
            // originally used for the fade from the classroom. We are already on white.
            self.audio.start_score("BGM33", ROLL_LEAD, false, 0.);
            self.bridge = Some(Bridge::Staff(ROLL_LEAD));
        } else {
            return;
        }
        self.stop_skipping();
        self.automatic = false;
        self.buttons.clear();
        self.clear_held_inputs();
        self.reset_frame_clock();
    }

    pub(super) fn tick_bridge(&mut self) {
        let now = Instant::now();
        let delta = now.duration_since(self.last_tick).as_millis() as u64;
        self.last_tick = now;
        match &mut self.bridge {
            Some(Bridge::Intro(ms)) => {
                *ms = (*ms + delta).min(self.book.presentation.bridge.page_ms * 2)
            }
            Some(Bridge::Staff(ms)) => {
                *ms += delta;
                self.audio.update_mix(delta, MusicContext::Scene);
                let fade_in = ms.saturating_sub(ROLL_LEAD) as f32 / 1500.;
                let fade_out = ROLL_END.saturating_sub(*ms) as f32 / 4000.;
                self.audio.set_music_gain(fade_in.min(fade_out).min(1.));
                if *ms >= ROLL_END {
                    self.exit_bridge();
                    self.book.school_roll_viewed = true;
                }
            }
            _ => {}
        }
    }

    pub(crate) fn take_school_roll_viewed(&mut self) -> bool {
        std::mem::take(&mut self.book.school_roll_viewed)
    }

    pub(crate) fn bridge_due(&self) -> bool {
        matches!(self.bridge, Some(Bridge::Intro(ms)) if ms >= self.book.presentation.bridge.page_ms * 2)
    }

    pub(crate) fn at_after_prompt(&self) -> bool {
        self.bridge_due() || matches!(self.bridge, Some(Bridge::Import { .. }))
    }

    pub(crate) fn prompt_after_install(&mut self) {
        self.bridge = Some(Bridge::Install { focus: 0 });
        self.reset_frame_clock();
    }

    pub(crate) fn prompt_after_import(&mut self, error: Option<String>) {
        self.book.presentation.bridge = crate::tomoyo_after::bridge_style();
        self.bridge = Some(Bridge::Import { error, focus: 0 });
        self.reset_frame_clock();
    }

    pub(crate) fn after_import_failed(&mut self, message: String) {
        if self.at_after_prompt() {
            let message = if message.chars().count() > 48 || message.contains('\n') {
                "未能导入《智代 After》，请检查原版游戏目录后重试。".to_owned()
            } else {
                message
            };
            self.prompt_after_import(Some(message));
        } else {
            self.notify(message);
        }
    }

    pub(crate) fn exit_bridge(&mut self) {
        if matches!(self.bridge, Some(Bridge::Staff(_))) {
            self.audio.stop_score();
        }
        self.bridge = None;
        self.reset_frame_clock();
    }

    pub(crate) fn start_linked_book(&mut self) {
        if self.book_can_resume() {
            self.bridge = Some(Bridge::Resume { focus: 0 });
        } else {
            self.perform(Action::Start(false));
        }
    }

    fn bridge_accept(&mut self, back: bool) -> Signal {
        match &self.bridge {
            Some(Bridge::Intro(_)) if !back => {
                self.bridge = Some(Bridge::Intro(self.book.presentation.bridge.page_ms * 2));
                return Signal::None;
            }
            Some(Bridge::Install { focus: 0 }) if !back => {
                self.exit_bridge();
                self.open_tomoyo_updates();
                return Signal::None;
            }
            Some(Bridge::Import { focus: 0, .. }) if !back => return Signal::TomoyoAfter,
            Some(Bridge::Resume { focus }) if !back => {
                let action = if *focus == 0 {
                    Action::Continue
                } else {
                    Action::Start(false)
                };
                self.exit_bridge();
                return self.perform(action);
            }
            _ => {}
        }
        self.exit_bridge();
        Signal::None
    }

    pub(super) fn bridge_pointer(&mut self, pointer: (f32, f32)) {
        self.cursor = pointer;
        if let Some(focus) = self.bridge.as_mut().and_then(Bridge::focus)
            && let Some(i) = ANSWERS.iter().position(|&r| contains(r, pointer))
        {
            *focus = i;
        }
    }

    pub(super) fn bridge_click(&mut self, button: MouseButton) -> Signal {
        match button {
            MouseButton::Right => self.bridge_accept(true),
            MouseButton::Left => {
                if self.bridge.as_mut().and_then(Bridge::focus).is_some() {
                    if !ANSWERS.iter().any(|&r| contains(r, self.cursor)) {
                        return Signal::None;
                    }
                    self.bridge_pointer(self.cursor);
                }
                self.bridge_accept(false)
            }
            _ => Signal::None,
        }
    }

    pub(super) fn bridge_key(&mut self, key: &Key) -> Signal {
        match key {
            Key::Named(NamedKey::Enter | NamedKey::Space) => self.bridge_accept(false),
            Key::Named(NamedKey::Escape) => self.bridge_accept(true),
            Key::Named(
                NamedKey::ArrowLeft
                | NamedKey::ArrowRight
                | NamedKey::ArrowUp
                | NamedKey::ArrowDown
                | NamedKey::Tab,
            ) => {
                if let Some(focus) = self.bridge.as_mut().and_then(Bridge::focus) {
                    *focus = 1 - *focus;
                }
                Signal::None
            }
            _ => Signal::None,
        }
    }

    pub(super) fn bridge_frame(&self, loading: Option<&str>) -> Frame {
        let mut f = Frame::with_fonts(self.font_preferences.clone());
        f.text_mode = self.settings.text_mode;
        f.rect([0., 0., 1280., 720.], [1.; 4]);
        if let Some(message) = loading {
            line(&mut f, "progress", message, 360., 1.);
            return f;
        }
        let config = &self.book.presentation.bridge;
        match &self.bridge {
            Some(Bridge::Intro(ms)) => {
                let t = ms % config.page_ms;
                let opacity =
                    extras::smooth(t.min(config.page_ms - t) as f32 / config.fade_ms as f32);
                if *ms < config.page_ms {
                    line(&mut f, "timeline", &config.intro[0], 320., opacity);
                    line(&mut f, "story", &config.intro[1], 400., opacity);
                } else {
                    line(&mut f, "work", &config.title[0], 320., opacity);
                    line(&mut f, "subtitle", &config.title[1], 400., opacity);
                }
            }
            Some(Bridge::Install { focus }) => {
                line(&mut f, "work", &config.title[0], 235., 1.);
                line(
                    &mut f,
                    "install",
                    "请先安装追加篇章，再选择《智代 After》原版游戏目录。",
                    330.,
                    1.,
                );
                answers(&mut f, *focus, ["安装篇章", "稍后再说"]);
            }
            Some(Bridge::Import { error, focus }) => {
                line(&mut f, "work", &config.title[0], 235., 1.);
                line(
                    &mut f,
                    "import",
                    error
                        .as_deref()
                        .unwrap_or("继续故事需要导入《智代 After》原版游戏资源。"),
                    330.,
                    1.,
                );
                answers(&mut f, *focus, ["选择文件夹", "稍后再说"]);
            }
            Some(Bridge::Resume { focus }) => {
                line(&mut f, "work", &config.title[0], 235., 1.);
                line(&mut f, "resume", &config.resume, 330., 1.);
                answers(&mut f, *focus, ["继续故事", "从头开始"]);
            }
            Some(Bridge::Staff(ms)) => {
                stage::draw_school_roll(&mut f, &clannad_remake::credits::SCHOOL_ROLLS[0], *ms);
            }
            None => {}
        }
        f
    }
}

fn line(f: &mut Frame, id: &str, text: &str, center: f32, opacity: f32) {
    let size = f.fonts.size(f.text_mode.primary());
    let width = 1160.;
    let lines = (text.chars().count() as f32 * size / width)
        .ceil()
        .clamp(1., 3.);
    let height = 1.5 * lines * size;
    label(
        f,
        id,
        text,
        [60., center - height / 2., width, height + 2.],
        opacity,
    );
}

fn label(f: &mut Frame, id: &str, text: &str, rect: Rect, opacity: f32) {
    let font = f.text_mode.primary();
    f.game_text(
        format!("tomoyo.bridge.{id}"),
        text,
        rect,
        font.default_size(),
        [47, 60, 67, (255. * opacity) as u8],
    );
    let ink = f.text.last_mut().unwrap();
    ink.style.centered = true;
    // Give light ink contrast without covering the white screen with a panel.
    if let Some([r, g, b]) = f.fonts.text_color(font)
        && 3 * r as u32 + 6 * g as u32 + b as u32 > 1450
        && !f.fonts.outline(font)
    {
        ink.style.outline = Some(([43, 56, 66, ink.color[3]], 1.));
    }
}

fn answers(f: &mut Frame, focus: usize, labels: [&str; 2]) {
    let h = f.fonts.size(f.text_mode.primary()) * 1.5;
    for (i, [x, y, w, height]) in ANSWERS.into_iter().enumerate() {
        let active = i == focus;
        label(
            f,
            if i == 0 { "primary" } else { "secondary" },
            labels[i],
            [x, y + (height - h) / 2., w, h + 2.],
            if active { 1. } else { 0.78 },
        );
        if active {
            f.rect(
                [x + 65., y + height - 2., w - 130., 2.],
                [0.22, 0.42, 0.47, 0.9],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clannad_remake::direction::Gate;

    #[test]
    fn missing_edition_opens_install_before_original_import() {
        let (mut ui, root) = super::super::tests::temporary_ui("tomoyo-install");
        ui.prompt_after_install();
        let frame = ui.frame();
        assert!(frame.text.iter().any(|t| t.value == "安装篇章"));
        assert!(!frame.text.iter().any(|t| t.value == "选择文件夹"));
        ui.bridge_key(&Key::Named(NamedKey::Escape));
        assert!(ui.bridge.is_none());
        assert!(!root.join("tomoyo-after.json").exists());
        if root.exists() {
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn tomoyo_end_keeps_one_reward_and_uses_story_type_for_every_prompt() {
        let (mut ui, root) = super::super::tests::temporary_ui("tomoyo-bridge");
        ui.font_preferences.set_size(FontTarget::Game, 42.);
        for first in [true, false] {
            ui.perform(Action::Jump(Director::TOMOYO_END.into()));
            ui.review_mode = false;
            for key in ui.director.persistent_flags().to_vec() {
                ui.director.state.flags.remove(&key);
            }
            ui.install_story_globals();
            let mut light = false;
            for _ in 0..40 {
                let cues = match ui.director.gate {
                    Gate::Message => ui.director.advance(),
                    Gate::Time { until_ms, .. } => ui
                        .director
                        .tick(until_ms.saturating_sub(ui.director.now_ms)),
                    Gate::Ready => ui.director.tick(0),
                    Gate::Finished => break,
                    Gate::Choice => panic!("unexpected choice"),
                };
                ui.apply_cues(cues);
                light |= ui.director.state.effects.light_gain.is_some();
                assert!(ui.director.state.effects.route_credits.is_none());
            }
            assert_eq!(light, first);
            assert_eq!(ui.story_progress.flags["@光"], 1);
            assert!(!ui.story_progress.flags.contains_key("@スタッフロール見た"));
            assert!(ui.tomoyo_unlocked());
            assert!(matches!(ui.bridge, Some(Bridge::Intro(_))));
            let first_page = ui.frame();
            assert_eq!(first_page.text[0].value, "另一条时间线");
            ui.bridge = Some(Bridge::Intro(6500));
            let second_page = ui.frame();
            ui.prompt_after_import(None);
            for f in [
                first_page,
                second_page,
                ui.frame(),
                ui.tomoyo_loading_frame("正在导入…"),
            ] {
                assert!(!f.text.is_empty());
                assert!(
                    f.text
                        .iter()
                        .all(|t| t.font == FontTarget::Game && t.effective_size(&f.fonts) == 42.)
                );
            }
            ui.bridge_key(&Key::Named(NamedKey::ArrowRight));
            ui.bridge_key(&Key::Named(NamedKey::Enter));
            assert!(ui.bridge.is_none() && ui.view == View::Title);
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
