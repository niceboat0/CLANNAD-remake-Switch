//! Resumable state for the additional April 16–18 stage actions.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StageEffects {
    #[serde(default)]
    pub composition: Composition,
    #[serde(default)]
    pub background_name: Option<String>,
    #[serde(default)]
    pub background_filter: String,
    #[serde(default)]
    pub background_changed: bool,
    #[serde(default)]
    pub background_close_window: bool,
    #[serde(default)]
    pub combo: Combo,
    #[serde(default)]
    pub flash: Option<Flash>,
    #[serde(default)]
    pub additive_white: Option<(u64, u64, bool)>,
    #[serde(default)]
    pub fantasy_title: Option<FantasyTitle>,
    #[serde(default)]
    pub message_clear: bool,
    #[serde(default)]
    pub message_instant: bool,
    #[serde(default)]
    pub voice_started_ms: u64,
    #[serde(default)]
    pub caption_voice: Option<(String, u64)>,
    #[serde(default)]
    pub pending_voice: Option<String>,
    #[serde(default)]
    pub message_voice: Option<String>,
    #[serde(default)]
    pub message_voice_bound: bool,
    #[serde(default)]
    pub ambient: HashMap<usize, super::MusicState>,
    #[serde(default)]
    pub pcm_volumes: HashMap<usize, u8>,
    #[serde(default)]
    pub botan: Option<Botan>,
    #[serde(default)]
    pub horizontal_beam: Option<(u64, u64)>,
    #[serde(default)]
    pub skill_master: Option<SkillMaster>,
    #[serde(default)]
    pub diagonal_beam: Option<(u64, u64, i32)>,
    #[serde(default)]
    pub transfer_student: Option<TransferStudent>,
    #[serde(default)]
    pub death_title: Option<u64>,
    #[serde(default)]
    pub fuko_teaser: Option<TransferStudent>,
    #[serde(default)]
    pub continuous_shake: Option<(u64, u32, u64)>,
    #[serde(default)]
    pub continuous_shake_y: i32,
    #[serde(default)]
    pub continuous_shake_stop: Option<(u64, u64)>,
    #[serde(default)]
    pub preserve_scene_voice: bool,
    #[serde(default)]
    pub voice_scene_policy_stack: Vec<bool>,
    #[serde(default)]
    pub baseball_credits: Option<u64>,
    #[serde(default)]
    pub light_release: Option<u64>,
    #[serde(default)]
    pub movie: Option<Movie>,
    #[serde(default)]
    pub movie_fade_to_white: Option<(u64, u64)>,
    #[serde(default)]
    pub route_credits: Option<u64>,
    #[serde(default)]
    pub true_credits: Option<u64>,
    #[serde(default)]
    pub true_credits_skip_fade: Option<(u64, u64)>,
    #[serde(default)]
    pub real_clocks: HashMap<usize, u64>,
    #[serde(default)]
    pub graphic_captions: Vec<GraphicCaption>,
    #[serde(default)]
    pub light_gain: Option<u64>,
    #[serde(default)]
    pub light_gain_resource: Option<String>,
    #[serde(default)]
    pub cursor_hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Movie {
    #[serde(default)]
    pub resource: String,
    #[serde(default)]
    pub started_ms: u64,
    #[serde(default)]
    pub duration_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TransferStudent {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub japanese: String,
    #[serde(default)]
    pub started_ms: u64,
    #[serde(default)]
    pub duration_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkillMaster {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub japanese: String,
    #[serde(default)]
    pub started_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Botan {
    #[serde(default)]
    pub resource: String,
    #[serde(default)]
    pub gan_set: usize,
    #[serde(default)]
    pub looping: bool,
    #[serde(default)]
    pub started_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Combo {
    #[serde(default)]
    pub visible: bool,
    #[serde(default)]
    pub counter_visible: bool,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub started_ms: u64,
    #[serde(default)]
    pub hits: i32,
    #[serde(default)]
    pub height: i32,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub slide: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Flash {
    #[serde(default)]
    pub color: [u8; 3],
    #[serde(default)]
    pub started_ms: u64,
    #[serde(default)]
    pub duration_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FantasyTitle {
    #[serde(default)]
    pub number: u32,
    #[serde(default)]
    pub started_ms: u64,
    #[serde(default)]
    pub white_out: bool,
    #[serde(default)]
    pub background_started_ms: Option<u64>,
    #[serde(default)]
    pub text_started_ms: Option<u64>,
    #[serde(default)]
    pub white_started_ms: Option<u64>,
}

impl Combo {
    pub fn apply(
        &mut self,
        action: &str,
        text: String,
        resource: Option<String>,
        now: u64,
        flags: &mut HashMap<String, i32>,
    ) {
        let hits = "@智代コンボヒット数";
        let height = "@智代コンボ高さ現在";
        let limit = "@智代コンボ高さ限界";
        self.action = action.into();
        self.started_ms = now;
        self.text = text;
        match action {
            "start" | "start_solo" => {
                *self = Self {
                    visible: false,
                    counter_visible: action == "start",
                    action: action.into(),
                    started_ms: now,
                    ..Self::default()
                };
                for (key, value) in [
                    (hits, 0),
                    (height, 0),
                    (limit, -140),
                    ("@智代コンボチェーン数", 0),
                ] {
                    flags.insert(key.into(), value);
                }
            }
            "weak" | "medium" | "special_a" | "special_b" | "special_b_silent" => {
                *flags.entry(hits.into()).or_default() += 1;
                let next = (flags.get(height).copied().unwrap_or(0) - 20)
                    .max(flags.get(limit).copied().unwrap_or(-140));
                flags.insert(height.into(), next);
                self.visible = true;
            }
            "raise_limit" => {
                *flags.entry(limit.into()).or_insert(-140) -= 140;
            }
            "chain" => {
                *flags.entry("@智代コンボチェーン数".into()).or_default() += 1;
            }
            "close_counter" => {
                let count = flags.get(hits).copied().unwrap_or(0);
                let best = flags.entry("@智代コンボ最高ヒット数".into()).or_default();
                *best = (*best).max(count);
                self.counter_visible = false;
            }
            "open_counter" => self.counter_visible = true,
            "end" | "hide" => {
                self.visible = false;
                self.counter_visible = false;
                self.slide = None;
            }
            "slide_start" => self.slide = resource,
            "slide_end" => self.slide = None,
            "vanish" => self.visible = false,
            _ => {}
        }
        self.hits = flags.get(hits).copied().unwrap_or(0);
        self.height = flags.get(height).copied().unwrap_or(0);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraphicCaption {
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    pub resource: String,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default)]
    pub started_ms: u64,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub clearing_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Composition {
    #[serde(default)]
    pub portraits: Vec<PortraitPlacement>,
    #[serde(default)]
    pub background_overlay: Option<BackgroundOverlay>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PortraitPlacement {
    #[serde(default)]
    pub resource: String,
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub alpha: u8,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BackgroundOverlay {
    #[serde(default)]
    pub resource: String,
    #[serde(default)]
    pub alpha: u8,
}
