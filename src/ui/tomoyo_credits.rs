//! SEEN6000. The score's BGM14 clock also survives a paused window or a reload.
use super::Frame;

fn layer(frame: &mut Frame, id: &str, opacity: f32) {
    if opacity > 0.
        && let Some(art) = clannad_remake::assets::art(id)
    {
        frame.image(art.sprite_rect, art.texture, opacity);
    }
}

fn fade(t: u64, start: u64, duration: u64) -> f32 {
    (t.saturating_sub(start) as f32 / duration as f32).min(1.)
}

pub(super) fn draw(frame: &mut Frame, t: u64, cues: &[crate::expansion_ui::Cue]) {
    frame.rect([0., 0., 1280., 720.], [1.; 4]);
    for cue in cues {
        if t >= cue.start_ms && t < cue.end_ms + cue.fade_out_ms {
            let index = ((t - cue.start_ms) / cue.frame_ms.unwrap_or(1)) % cue.frames.len() as u64;
            let alpha =
                fade(t, cue.start_ms, cue.fade_in_ms) * (1. - fade(t, cue.end_ms, cue.fade_out_ms));
            layer(frame, &cue.frames[index as usize], alpha);
        }
    }
}
