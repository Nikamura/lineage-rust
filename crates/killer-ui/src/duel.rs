//! The opponents of a duel, at the right edge of the screen: `DuelManager` of the Interlude interface. A row is a row of the
//! party window, without a leader or buffs.

use crate::draw::DrawList;
use crate::font::BitmapFont;
use crate::frame::{FrameCtrl, FrameMode};
use crate::party::{CELL_HEIGHT, CELL_STEP, CELL_X, CLICK_RIGHT_INSET, ClassLabel, PartyMemberView, paint_member};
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

/// How the rows stand: one below the other, or in several narrower columns where the screen is too low for that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Columns {
    pub rows: usize,
    pub width: i32,
}

const NARROW: i32 = 100;

impl Default for Columns {
    fn default() -> Self {
        Columns { rows: MAX_ROWS, width: WIDTH - CELL_X }
    }
}

impl Columns {
    /// As few columns as hold everybody in this room.
    pub fn fit(count: usize, (width, height): (i32, i32)) -> Columns {
        let rows = (height / CELL_STEP).clamp(1, MAX_ROWS as i32) as usize;
        let columns = count.clamp(1, MAX_ROWS).div_ceil(rows) as i32;
        let most = if columns == 1 { WIDTH - CELL_X } else { NARROW };
        Columns { rows, width: ((width - CELL_X) / columns).clamp(1, most) }
    }

    pub fn size(&self, count: usize) -> (i32, i32) {
        (CELL_X + count.div_ceil(self.rows) as i32 * self.width, count.min(self.rows) as i32 * CELL_STEP)
    }

    pub fn cell(&self, index: usize) -> Rect {
        let (column, row) = ((index / self.rows) as i32, (index % self.rows) as i32);
        Rect::new(CELL_X + column * self.width, row * CELL_STEP, self.width, CELL_HEIGHT)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DuelView {
    pub opponents: Vec<PartyMemberView>,
    pub columns: Columns,
}

impl DuelView {
    pub fn size(&self) -> (i32, i32) {
        self.columns.size(self.opponents.len().clamp(1, MAX_ROWS))
    }

    pub fn row_at(&self, x: i32, y: i32) -> Option<&PartyMemberView> {
        let hit = |cell: Rect| cell.contains(x, y) && x < cell.x + cell.w - CLICK_RIGHT_INSET;
        self.opponents.iter().take(MAX_ROWS).enumerate().find(|(index, _)| hit(self.columns.cell(*index))).map(|(_, member)| member)
    }

    pub fn paint(&self, list: &mut DrawList, x: i32, y: i32, font: &BitmapFont, alpha: f32) {
        let (w, h) = self.size();
        FrameCtrl::new(FrameMode::VerticalGrip).paint(list, x, y, w, h, font, alpha);
        for (index, member) in self.opponents.iter().take(MAX_ROWS).enumerate() {
            let cell = self.columns.cell(index);
            paint_member(list, x + cell.x, y + cell.y, cell.w, member, ClassLabel::Always, false, font, alpha);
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
        DuelView { opponents: (1..=count).map(member).collect(), ..Default::default() }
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
    fn a_low_screen_gets_several_columns_and_a_click_still_finds_each_opponent() {
        assert_eq!(Columns::fit(2, (300, 200)), Columns { rows: 4, width: 164 });
        let mut view = view(9);
        view.columns = Columns::fit(9, (400, 200));
        assert_eq!((view.columns, view.size()), (Columns { rows: 4, width: 100 }, (312, 184)));
        let found: Vec<_> = (0..9).map(|i| view.row_at(12 + i / 4 * 100 + 40, i % 4 * 46 + 20).map(|member| member.object_id)).collect();
        assert_eq!(found, (1..=9).map(Some).collect::<Vec<_>>());
        assert_eq!((view.row_at(252, 66), view.row_at(52, 184)), (None, None), "nobody there");
    }

    #[test]
    fn a_click_finds_its_row_but_not_the_grip_or_the_edge() {
        let view = view(2);
        let id = |x, y| view.row_at(x, y).map(|member| member.object_id);
        assert_eq!((id(20, 5), id(20, 46), id(20, 92), id(5, 5), id(170, 5), id(20, -1)), (Some(1), Some(2), None, None, None, None));
    }
}
