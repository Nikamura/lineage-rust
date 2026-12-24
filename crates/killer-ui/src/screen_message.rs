//! The messages in the middle of the screen (`OnScreenMessageWnd` of the Interlude client): event countdowns,
//! boss announcements, scores. One shows at a time, and a new one takes its place.

use crate::color::Argb;
use crate::draw::DrawList;
use crate::true_font::LineFont;
use killer_platform::time::Instant;

pub const ORNAMENT: &str = "L2UI_CH3.Etc.onscrmsg_pattern01_1";
const ORNAMENT_SIZE: (i32, i32) = (290, 30);
const ORNAMENT_Y: i32 = -40;
const TOP_CENTER: i32 = 2;
const SMALL_TEXT: i32 = 1;
const LARGE_LINE: i32 = 30;
const SMALL_LINE: i32 = 18;
const BOX_HEIGHT: i32 = 60;
const TEXT_Y: i32 = 7;
const EDGE_X: i32 = 50;
const EDGE_Y: i32 = 150;
const SHADOW: i32 = 2;
/// How much of the screen stays free on either side of a line that has to be broken.
const MARGIN: i32 = 12;
const FADE_MS: u128 = 350;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScreenMessageView {
    pub text: String,
    pub position: i32,
    pub size: i32,
    pub ornament: bool,
    pub time_ms: i32,
    pub fade: bool,
    pub alpha: u8,
    started: Option<Instant>,
}

impl ScreenMessageView {
    pub fn new(text: &str, position: i32, size: i32, ornament: bool, time_ms: i32, fade: bool) -> ScreenMessageView {
        // The client's own script drops this mark.
        let text = text.replace('`', "");
        ScreenMessageView { text, position, size, ornament: ornament && position == TOP_CENTER, time_ms, fade, alpha: 0, started: None }
    }

    pub fn is_small(&self) -> bool {
        self.size == SMALL_TEXT
    }

    /// False when the message is over. Its time runs from the first tick, so one that arrives while the browser's tab
    /// sleeps is still seen.
    pub fn tick(&mut self, now: Instant) -> bool {
        let started = *self.started.get_or_insert(now);
        let elapsed = now.saturating_duration_since(started).as_millis();
        let fade = if self.fade { FADE_MS } else { 0 };
        let shown = fade + self.time_ms.max(0) as u128;
        let share = |part: u128| (part * 255 / FADE_MS) as u8;
        self.alpha = if elapsed < fade {
            share(elapsed)
        } else if elapsed < shown {
            255
        } else if elapsed < shown + fade {
            share(shown + fade - elapsed)
        } else {
            0
        };
        elapsed < shown + fade
    }

    /// `#` starts a new line, and so does a word that no longer fits on the screen.
    fn lines(&self, font: &dyn LineFont, width: i32) -> Vec<String> {
        let mut lines = Vec::new();
        for part in self.text.split(['#', '\n']) {
            let mut line = String::new();
            for word in part.split_whitespace() {
                let longer = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
                if !line.is_empty() && font.measure_text(&longer) > width {
                    lines.push(std::mem::replace(&mut line, word.to_string()));
                } else {
                    line = longer;
                }
            }
            lines.push(line);
        }
        lines
    }

    pub fn paint(&self, list: &mut DrawList, screen: (i32, i32), font: &dyn LineFont) {
        if self.alpha == 0 {
            return;
        }
        let lines = self.lines(font, screen.0 - 2 * MARGIN);
        let step = if self.is_small() { SMALL_LINE } else { LARGE_LINE };
        // The client's distances are for its smallest screen, 600 high; a phone lying down has less.
        let edge_y = EDGE_Y.min(screen.1 / 4);
        let extra = (lines.len() as i32 * step - BOX_HEIGHT).max(0);
        let top = match self.position {
            4..=6 => (screen.1 - BOX_HEIGHT - extra) / 2,
            7 | 8 => screen.1 - edge_y - BOX_HEIGHT - extra,
            _ => edge_y,
        };
        if self.ornament {
            let (w, h) = ORNAMENT_SIZE;
            list.draw_texture((screen.0 - w) / 2, top + ORNAMENT_Y, w, h, 0, 0, w, h, ORNAMENT, f32::from(self.alpha) / 255.0);
        }
        let alpha = u32::from(self.alpha) << 24;
        for (index, line) in lines.iter().enumerate() {
            let width = font.measure_text(line);
            let free = (screen.0 - width).max(0);
            let x = match self.position {
                1 | 4 => EDGE_X.min(free),
                3 | 6 | 8 => (free - EDGE_X).max(0),
                _ => free / 2,
            };
            let y = top + TEXT_Y + index as i32 * step;
            if !self.is_small() {
                font.draw(list, x + SHADOW, y + SHADOW, Argb(alpha), line);
            }
            font.draw(list, x, y, Argb(alpha | 0xFF_FFFF), line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::{BitmapFont, Glyphs, gly};
    use std::time::Duration;

    /// Every letter is 8 wide.
    fn font() -> BitmapFont {
        let glyphs: Vec<[i32; 4]> = (0..95).map(|i| [i * 8, 8, 0, 14]).collect();
        BitmapFont::new("Large".into(), Glyphs::parse(&gly(&[(0x20, &glyphs)], (1024, 128))).unwrap())
    }

    fn shown(text: &str, position: i32) -> ScreenMessageView {
        let mut view = ScreenMessageView::new(text, position, 0, false, 1000, false);
        assert!(view.tick(Instant::now()));
        view
    }

    fn painted(view: &ScreenMessageView, screen: (i32, i32)) -> (f32, f32, f32, f32) {
        let mut list = DrawList::default();
        view.paint(&mut list, screen, &font());
        let edge = |of: fn(&crate::draw::Quad) -> f32, pick: fn(f32, f32) -> f32| list.quads.iter().map(of).reduce(pick).unwrap();
        (edge(|q| q.x, f32::min), edge(|q| q.y, f32::min), edge(|q| q.x + q.w, f32::max), edge(|q| q.y + q.h, f32::max))
    }

    #[test]
    fn it_fades_in_stays_for_its_time_and_fades_out() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut view = ScreenMessageView::new("Go", 2, 0, false, 5000, true);
        assert!(view.tick(start));
        assert_eq!(view.alpha, 0);
        view.tick(at(175));
        assert_eq!(view.alpha, 127);
        view.tick(at(350));
        assert_eq!(view.alpha, 255);
        view.tick(at(5349));
        assert_eq!(view.alpha, 255);
        view.tick(at(5525));
        assert_eq!(view.alpha, 127);
        assert!(!view.tick(at(5700)));
        let mut plain = ScreenMessageView::new("Go", 2, 0, false, 5000, false);
        plain.tick(start);
        assert_eq!(plain.alpha, 255);
        assert!(plain.tick(at(4999)));
        assert!(!plain.tick(at(5000)));
    }

    #[test]
    fn the_position_picks_the_corner() {
        let screen = (1000, 800);
        // Four letters are 32 wide, and the shadow adds 2.
        assert_eq!(painted(&shown("Text", 1), screen).0, 50.0);
        assert_eq!(painted(&shown("Text", 2), screen).0, 484.0);
        assert_eq!(painted(&shown("Text", 3), screen).2, 952.0);
        assert_eq!(painted(&shown("Text", 2), screen).1, 157.0);
        assert_eq!(painted(&shown("Text", 5), screen).1, 377.0);
        assert_eq!(painted(&shown("Text", 8), screen).1, 597.0);
    }

    #[test]
    fn a_long_message_is_broken_to_fit_a_phone() {
        let view = shown("The Dragon Valakas has awakened in the Hall of Flames and the door is open", 2);
        let (left, top, right, bottom) = painted(&view, (360, 400));
        assert!(left >= 12.0 && right <= 350.0, "{left} {right}");
        assert!(top >= 100.0 && bottom < 200.0, "{top} {bottom}");
        assert_eq!(shown("One#Two `three`", 2).lines(&font(), 900), ["One", "Two three"]);
    }

    #[test]
    fn the_ornament_belongs_to_the_top_of_the_screen() {
        let ornament = |position| ScreenMessageView::new("a", position, 0, true, 1, false).ornament;
        assert!(ornament(2) && !ornament(5));
    }
}
