//! The debuffs of the target in a row under its window. No client of the game had them; ours draws them with the pictures of the
//! bar of the own effects.

use crate::abnormal::{ABNORMAL_BACK, BuffIcon, CELL, DEBUFF_OVERLAY, ICON, ICON_INSET, ROW_STEP, TIMER_LIMIT, TIMER_X_ONE_DIGIT, TIMER_X_TWO_DIGITS, TIMER_Y, paint_icon};
use crate::color::Argb;
use crate::draw::{DrawList, XLARGE_NUMBER_STRIP};
use crate::font::BitmapFont;
use crate::window::{Rect, WindowId};

pub const WINDOW_ID: WindowId = WindowId(0x10000 + 92);
pub const PER_ROW: usize = 6;
pub const MAX_ROWS: usize = 3;
/// The row begins where the body of the target window does, right of its grip.
pub const OFFSET: (i32, i32) = (12, 2);
/// The red frame makes the picture dark, so these are brighter than the numbers of the own effects.
pub const TIMER_COLOR: Argb = Argb(0xFFFFFFFF);

/// Minutes, for what lasts longer than the numbers of the game can say.
fn long_time(seconds: i32) -> String {
    if seconds >= 3600 { format!("{}h", seconds / 3600) } else { format!("{}m", seconds / 60) }
}

pub fn size(count: usize) -> (i32, i32) {
    let count = count.min(PER_ROW * MAX_ROWS);
    if count == 0 {
        return (0, 0);
    }
    (count.min(PER_ROW) as i32 * CELL, count.div_ceil(PER_ROW) as i32 * ROW_STEP + 1)
}

fn cell(index: usize) -> (i32, i32) {
    ((index % PER_ROW) as i32 * CELL, (index / PER_ROW) as i32 * ROW_STEP)
}

/// Under the target window, or over it if that one is at the lower edge.
pub fn position(target: Rect, size: (i32, i32), viewport: (i32, i32)) -> (i32, i32) {
    let under = target.y + target.h + OFFSET.1;
    let y = if under + size.1 > viewport.1 { target.y - OFFSET.1 - size.1 } else { under };
    ((target.x + OFFSET.0).min(viewport.0 - size.0).max(0), y.max(0))
}

pub fn hit(count: usize, x: i32, y: i32) -> Option<usize> {
    (0..count.min(PER_ROW * MAX_ROWS)).find(|index| {
        let (cx, cy) = cell(*index);
        (cx..cx + CELL).contains(&x) && (cy..cy + ROW_STEP).contains(&y)
    })
}

pub fn paint(list: &mut DrawList, x: i32, y: i32, effects: &[BuffIcon], font: &BitmapFont, alpha: f32) {
    for (index, effect) in effects.iter().take(PER_ROW * MAX_ROWS).enumerate() {
        let (cx, cy) = cell(index);
        let (cx, cy) = (x + cx, y + cy);
        list.draw_texture(cx, cy, CELL, CELL, 0, 0, CELL, CELL, ABNORMAL_BACK, alpha);
        let (ix, iy) = (cx + ICON_INSET, cy + ICON_INSET);
        if let Some(icon) = &effect.icon {
            paint_icon(list, ix, iy, icon);
        }
        list.draw_texture(ix, iy, ICON, ICON, 0, 0, CELL, CELL, DEBUFF_OVERLAY, 1.0);
        match effect.remaining {
            Some(seconds @ 0..TIMER_LIMIT) => {
                let dx = if seconds < 10 { TIMER_X_ONE_DIGIT } else { TIMER_X_TWO_DIGITS };
                list.draw_digits_with(XLARGE_NUMBER_STRIP, ix + dx, iy + TIMER_Y, &seconds.to_string(), TIMER_COLOR);
            }
            Some(seconds) if seconds >= TIMER_LIMIT => {
                let text = long_time(seconds);
                list.draw_text(ix + (ICON - font.measure(&text) as i32) / 2, iy + TIMER_Y, TIMER_COLOR, &text, font);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::{Quad, XLARGE_DIGIT_TEXTURE};
    use crate::font::{Glyphs, gly};

    fn font() -> BitmapFont {
        let glyphs: Vec<[i32; 4]> = (0..95).map(|i| [i * 7, 6, 0, 13]).collect();
        BitmapFont::new("L2Font-e.SmallFont-e".into(), Glyphs::parse(&gly(&[(0x20, &glyphs)], (1024, 128))).unwrap())
    }

    fn painted(effects: &[BuffIcon]) -> Vec<Quad> {
        let mut list = DrawList::default();
        paint(&mut list, 100, 50, effects, &font(), 0.5);
        list.quads
    }

    fn effect(remaining: Option<i32>) -> BuffIcon {
        BuffIcon { icon: Some("Icon.skill1263".into()), remaining, debuff: true, ..Default::default() }
    }

    #[test]
    fn each_debuff_is_a_cell_of_the_effect_bar_with_the_seconds_left() {
        let quads = painted(&[effect(Some(15)), effect(Some(7)), effect(Some(125)), effect(None)]);
        let with = |texture: &str| quads.iter().filter(|q| q.texture == texture).map(|q| (q.x, q.y)).collect::<Vec<_>>();
        assert_eq!(with(ABNORMAL_BACK), [(100.0, 50.0), (126.0, 50.0), (152.0, 50.0), (178.0, 50.0)]);
        assert_eq!(with("Icon.skill1263").len(), 4);
        assert_eq!(with(DEBUFF_OVERLAY).len(), 4);
        assert_eq!(with(XLARGE_DIGIT_TEXTURE), [(103.0, 61.0), (114.0, 61.0), (134.0, 61.0)]);
        assert_eq!(quads.iter().filter(|q| q.texture == "L2Font-e.SmallFont-e").count(), 2, "2m");
        assert_eq!((long_time(60), long_time(3599), long_time(7200)), ("1m".into(), "59m".into(), "2h".into()));
    }

    #[test]
    fn a_seventh_debuff_begins_a_row_and_each_is_found_under_the_mouse() {
        assert_eq!((size(0), size(1), size(6), size(7), size(99)), ((0, 0), (26, 26), (156, 26), (156, 51), (156, 76)));
        assert_eq!(painted(&vec![effect(None); 30]).iter().filter(|q| q.texture == ABNORMAL_BACK).count(), 18);
        for index in 0..18 {
            let (x, y) = cell(index);
            assert_eq!(hit(18, x + 13, y + 13), Some(index));
        }
        assert_eq!((hit(2, 60, 5), hit(30, 5, 80), hit(3, -1, 5)), (None, None, None));
    }

    #[test]
    fn the_row_stays_on_the_screen_with_the_target_window() {
        let target = |x, y| Rect::new(x, y, 172, 46);
        assert_eq!(position(target(400, 0), (52, 26), (1024, 768)), (412, 48));
        assert_eq!(position(target(400, 720), (52, 26), (1024, 768)), (412, 692));
        assert_eq!(position(target(980, 0), (156, 26), (1024, 768)), (868, 48));
    }
}
