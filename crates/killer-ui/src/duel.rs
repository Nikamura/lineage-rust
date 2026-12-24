//! The opponents of a duel, at the right edge of the screen: `DuelManager` of the Interlude interface. A row is a row of the
//! party window, without a leader or buffs.

use crate::draw::DrawList;
use crate::font::BitmapFont;
use crate::frame::{FrameCtrl, FrameMode};
use crate::party::{CELL_HEIGHT, CELL_STEP, CELL_X, CLICK_RIGHT_INSET, PartyMemberView, paint_member};
use crate::window::{Rect, WindowId};

pub const WINDOW_ID: WindowId = WindowId(0x10000 + 90);
pub const WIDTH: i32 = 176;
/// Room for the shortcut bar at the right edge.
const SHORTCUT_BAR: i32 = 50;
pub const MAX_ROWS: usize = 9;
pub const INITIAL_POSITION: crate::initial_position::InitialPosition =
    crate::initial_position::InitialPosition { enabled: true, horizontal_mode: 1, vertical_mode: 2, x: WIDTH + SHORTCUT_BAR, y: 368 };

pub fn default_position(viewport: (i32, i32)) -> (i32, i32) {
    ((viewport.0 - WIDTH - SHORTCUT_BAR).max(0), (viewport.1 / 2 - 184).max(0))
}

pub fn height(rows: usize) -> i32 {
    rows.clamp(1, MAX_ROWS) as i32 * CELL_STEP
}

pub fn grip(height: i32) -> Rect {
    FrameCtrl::new(FrameMode::VerticalGrip).grip(WIDTH, height)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DuelView {
    pub opponents: Vec<PartyMemberView>,
}

impl DuelView {
    pub fn row_at(&self, x: i32, y: i32) -> Option<&PartyMemberView> {
        ((CELL_X..WIDTH - CLICK_RIGHT_INSET).contains(&x) && y >= 0)
            .then(|| self.opponents.iter().take(MAX_ROWS).nth((y / CELL_STEP) as usize))
            .flatten()
    }

    pub fn paint(&self, list: &mut DrawList, x: i32, y: i32, font: &BitmapFont, alpha: f32) {
        FrameCtrl::new(FrameMode::VerticalGrip).paint(list, x, y, WIDTH, height(self.opponents.len()), font, alpha);
        for (index, member) in self.opponents.iter().take(MAX_ROWS).enumerate() {
            paint_member(list, x + CELL_X, y + index as i32 * CELL_STEP, WIDTH - CELL_X, member, false, font, alpha);
        }
    }
}

const _: () = assert!(CELL_HEIGHT == CELL_STEP);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::{Glyphs, gly};

    fn view(count: i32) -> DuelView {
        let member = |object_id| PartyMemberView {
            object_id, name: format!("P{object_id}"), class_id: 88, cp: (0, 100), hp: (50, 100), mp: (100, 100), leader: false, buffs: Vec::new(),
        };
        DuelView { opponents: (1..=count).map(member).collect() }
    }

    #[test]
    fn every_opponent_of_a_full_party_gets_a_row_with_three_bars() {
        let glyphs: Vec<[i32; 4]> = (0..95).map(|i| [i * 7, 6, 0, 13]).collect();
        let font = BitmapFont::new("f".into(), Glyphs::parse(&gly(&[(0x20, &glyphs)], (1024, 128))).unwrap());
        let mut list = DrawList::default();
        view(9).paint(&mut list, 100, 10, &font, 1.0);
        let rows = |texture: &str| list.quads.iter().filter(|quad| quad.texture == texture).map(|quad| (quad.y as i32, quad.w as i32)).collect::<Vec<_>>();
        let full = WIDTH - CELL_X - crate::party::BAR_RIGHT_INSET;
        assert_eq!(rows(crate::party::HP_BAR), (0..9).map(|row| (10 + row * 46 + 28, full / 2)).collect::<Vec<_>>());
        assert_eq!(rows(crate::party::MP_BAR).len(), 9);
        assert_eq!(rows(crate::party::CP_BAR), [], "an empty bar has no filling");
        assert_eq!(height(9), 414);
    }

    #[test]
    fn a_click_finds_its_row_but_not_the_grip_or_the_edge() {
        let view = view(2);
        let id = |x, y| view.row_at(x, y).map(|member| member.object_id);
        assert_eq!((id(20, 5), id(20, 46), id(20, 92), id(5, 5), id(170, 5), id(20, -1)), (Some(1), Some(2), None, None, None, None));
    }
}
