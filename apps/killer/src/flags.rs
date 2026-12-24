//! The country of a character as a small flag before the name over the head. `flag_list` says who has which.
use crate::characters::Label;
use killer_ui::draw::DrawList;
use killer_ui::font::BitmapFont;
use killer_ui::window::Rect;

/// The picture with all flags, made by `scripts/flags.sh`.
pub const SHEET: &str = "client.flags";
/// A cell of the sheet, and how large it is drawn.
pub const CELL: (i32, i32) = (32, 24);
pub const COLUMNS: i32 = 16;
pub const SIZE: (i32, i32) = (16, 12);
/// The room a flag takes before a name.
pub const WIDTH: i32 = SIZE.0 + 2;

/// All flags one after another, so that they are a single draw. None where one of `covers` hides the name.
pub fn paint(list: &mut DrawList, labels: &[Label], font: &BitmapFont, covers: &[Rect]) {
    for label in labels.iter().filter(|label| label.name_visible) {
        let Some(cell) = label.flag.map(i32::from) else { continue };
        let (left, name_y, _, name_h) = crate::characters::label_rects(label, font)[0];
        let top = name_y + (name_h - SIZE.1) / 2;
        if covers.iter().any(|cover| left < cover.x + cover.w && cover.x < left + SIZE.0 && top < cover.y + cover.h && cover.y < top + SIZE.1) { continue; }
        let first = list.quads.len();
        list.draw_texture(left, top, SIZE.0, SIZE.1, cell % COLUMNS * CELL.0, cell / COLUMNS * CELL.1, CELL.0, CELL.1, SHEET, 1.0);
        for quad in &mut list.quads[first..] { quad.depth = label.depth; }
    }
}
