use super::Rect;

pub(super) const EXTRAS_EDGE: f32 = 716.8;
pub(super) const SETTINGS: Rect = [70., 0., 1210., 720.];
pub(super) const ARCHIVE: Rect = [24., 0., 1256., 720.];
pub(super) const PAUSE: Rect = [588., 0., 692., 720.];
pub(super) const PAUSE_ACTIONS: usize = 8;

pub(super) fn pause_panel(grid: bool) -> Rect {
    if grid {
        PAUSE
    } else {
        [EXTRAS_EDGE, 0., 1280. - EXTRAS_EDGE, 720.]
    }
}

#[derive(Clone, Copy)]
pub(super) enum GridDir {
    Up,
    Down,
    Left,
    Right,
}

pub(super) struct PauseSlot {
    pub rect: Rect,
    pub action: usize,
    neighbors: [usize; 4],
}

impl PauseSlot {
    pub fn step(&self, direction: GridDir) -> usize {
        self.neighbors[direction as usize]
    }
}

pub(super) fn pause_count(grid: bool) -> usize {
    if grid { PAUSE_ACTIONS } else { 6 }
}

pub(super) fn pause_slot(grid: bool, index: usize) -> PauseSlot {
    let count = pause_count(grid);
    let index = index % count;
    let panel = pause_panel(grid);
    let left = panel[0] + 48.;
    let width = panel[2] - 96.;
    if !grid {
        return PauseSlot {
            rect: [left, 162. + index as f32 * 86., width, 76.],
            action: if index == 5 { 7 } else { index },
            neighbors: [
                (index + count - 1) % count,
                (index + 1) % count,
                index,
                index,
            ],
        };
    }
    let (row, column, neighbors) = match index {
        0 => (0, None, [7, 1, 0, 0]),
        1 => (1, Some(0), [0, 3, 2, 2]),
        2 => (1, Some(1), [0, 4, 1, 1]),
        3 => (2, Some(0), [1, 5, 4, 4]),
        4 => (2, Some(1), [2, 6, 3, 3]),
        5 => (3, Some(0), [3, 7, 6, 6]),
        6 => (3, Some(1), [4, 7, 5, 5]),
        _ => (4, None, [5, 0, 7, 7]),
    };
    let (left, width) = match column {
        Some(side) => {
            let cell = (width - 18.) * 0.5;
            (left + side as f32 * (cell + 18.), cell)
        }
        None => (left, width),
    };
    PauseSlot {
        rect: [left, 148. + row as f32 * 108., width, 96.],
        action: index,
        neighbors,
    }
}

pub(super) const SETTINGS_TABS: [(usize, &str); 6] = [
    (0, "显示与画面"),
    (5, "文本与字体"),
    (1, "阅读与操作"),
    (2, "声音"),
    (3, "角色语音"),
    (4, "系统"),
];

pub(super) const DUCK_ROW: f32 = 560.;

pub(super) fn audio_row_y(switch: bool, bus: usize) -> f32 {
    if switch {
        232. + bus as f32 * 64.
    } else if bus == 0 {
        236.
    } else {
        290. + (bus - 1) as f32 * 46.
    }
}

pub(super) const FOOTER_RULE: f32 = 628.;
pub(super) const SETTINGS_RETURN: Rect = [968., FOOTER_RULE + 9., 232., 52.];

pub(super) fn reset_button(all: bool) -> Rect {
    [if all { 512. } else { 332. }, FOOTER_RULE + 11., 168., 48.]
}

pub(super) const fn settings_rail(switch: bool) -> Rect {
    if switch {
        [96., 158., 1088., 60.]
    } else {
        [110., 174., 1060., 46.]
    }
}

pub(super) fn settings_hit(switch: bool, rect: Rect, left: f32, right: f32) -> Rect {
    let [x, y, w, h] = rect;
    if switch {
        [x - left, y - 5., w + left + right, h + 10.]
    } else {
        rect
    }
}

pub(super) fn tab_position(tab: usize) -> usize {
    SETTINGS_TABS
        .iter()
        .position(|&(id, _)| id == tab)
        .unwrap_or(0)
}

pub(super) fn settings_tab(switch: bool, tab: usize) -> (Rect, Rect) {
    let pos = tab_position(tab);
    let [x, y, width, height] = rail_cell(settings_rail(switch), SETTINGS_TABS.len(), pos);
    let rect = [x, y + 2., width, height - 4.];
    let left = if pos == 0 { 20. } else { 0. };
    let right = if pos + 1 == SETTINGS_TABS.len() {
        20.
    } else {
        0.
    };
    (rect, settings_hit(switch, rect, left, right))
}

fn rail_cell([left, top, width, height]: Rect, count: usize, index: usize) -> Rect {
    let cell = width / count as f32;
    [left + index as f32 * cell, top, cell, height]
}

/// The quick-load control. Full-screen and the compact page use different controls.
/// Quick save (slot 0) writes in place and does not zoom, so it has no origin.
pub(super) fn quick_load_control(full: bool) -> Rect {
    if full {
        [1000., 664., 240., 48.]
    } else {
        [795., 601., 202., 41.]
    }
}

pub(super) const PAGES: usize = 10;
pub(super) const SLOTS_PER_PAGE: usize = 8;
pub(super) const COLUMNS: usize = 4;

pub(super) fn rail(full: bool) -> Rect {
    if full {
        [680., 43., 560., 52.]
    } else {
        [748., 107., 432., 44.]
    }
}

pub(super) fn page_button(full: bool, page: usize) -> Rect {
    rail_cell(rail(full), PAGES, page)
}

pub(super) fn card_rect(full: bool, index: usize) -> Rect {
    let column = (index % COLUMNS) as f32;
    let row = (index / COLUMNS) as f32;
    if full {
        [40. + column * 305., 110. + row * 284., 285., 264.]
    } else {
        [100. + column * 274., 162. + row * 224., 258., 209.]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlaps(first: Rect, second: Rect) -> bool {
        first[0] < second[0] + second[2]
            && second[0] < first[0] + first[2]
            && first[1] < second[1] + second[3]
            && second[1] < first[1] + first[3]
    }

    #[test]
    fn pause_buttons_are_disjoint_and_navigation_stays_on_the_panel() {
        for grid in [false, true] {
            let count = pause_count(grid);
            let panel = pause_panel(grid);
            for index in 0..count {
                let slot = pause_slot(grid, index);
                let rect = slot.rect;
                assert!(rect[0] >= panel[0] && rect[0] + rect[2] <= 1280.);
                assert!(rect[1] >= 140. && rect[1] + rect[3] <= 720. && rect[3] >= 48.);
                assert!(slot.neighbors.iter().all(|&next| next < count));
                for previous in 0..index {
                    let other = pause_slot(grid, previous);
                    assert!(!overlaps(rect, other.rect));
                    assert_ne!(slot.action, other.action);
                }
            }
            assert_eq!(pause_slot(grid, count - 1).action, 7);
            assert_eq!(pause_slot(grid, 0).step(GridDir::Up), count - 1);
        }
        assert_eq!(pause_slot(true, 1).step(GridDir::Right), 2);
        assert_eq!(pause_slot(true, 2).step(GridDir::Left), 1);
        assert_eq!(pause_slot(true, 2).step(GridDir::Down), 4);
    }

    #[test]
    fn settings_tabs_match_visual_order_and_leave_room_for_controls() {
        for switch in [false, true] {
            let mut edge = 0.;
            for (pos, (tab, title)) in SETTINGS_TABS.into_iter().enumerate() {
                assert_eq!(tab_position(tab), pos);
                let (rect, hit) = settings_tab(switch, tab);
                assert!(hit[0] >= edge - 0.001);
                edge = hit[0] + hit[2];
                assert!(hit[0] <= rect[0] && edge >= rect[0] + rect[2] - 0.001);
                assert!(rect[2] >= 28. + title.chars().count() as f32 * 20.);
                assert!(hit[1] + hit[3] < if switch { 223. } else { 236. });
                assert!(!switch || hit[3] >= 48.);
            }
        }
    }

    #[test]
    fn settings_audio_controls_and_footer_have_disjoint_touch_targets() {
        for switch in [false, true] {
            let h = if switch { 52. } else { 40. };
            let mut previous = 0.;
            for bus in 0..6 {
                let hit = settings_hit(switch, [310., audio_row_y(switch, bus), 370., h], 0., 0.);
                assert!(hit[1] > previous);
                previous = hit[1] + hit[3];
                assert!(previous < FOOTER_RULE);
            }
            let buttons = [reset_button(false), reset_button(true), SETTINGS_RETURN];
            for (i, rect) in buttons.into_iter().enumerate() {
                assert!(rect[1] > FOOTER_RULE && rect[1] + rect[3] <= 720.);
                assert!(rect[3] >= 48.);
                for other in &buttons[..i] {
                    assert!(!overlaps(rect, *other));
                }
            }
        }
        let duck = settings_hit(true, [968., DUCK_ROW, 150., 52.], 0., 0.);
        assert!(duck[1] + duck[3] < FOOTER_RULE);
    }

    #[test]
    fn archive_cards_clear_the_rail_and_quick_slot() {
        for full in [false, true] {
            for index in 0..SLOTS_PER_PAGE {
                let card = card_rect(full, index);
                assert!(card[0] >= ARCHIVE[0] && card[0] + card[2] <= 1280.);
                assert!(card[1] + card[3] <= quick_load_control(full)[1]);
                for page in 0..PAGES {
                    assert!(!overlaps(card, page_button(full, page)));
                }
                for previous in 0..index {
                    assert!(!overlaps(card, card_rect(full, previous)));
                }
            }
        }
    }
}
