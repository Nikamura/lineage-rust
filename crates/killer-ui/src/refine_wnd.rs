//! Augmenting a weapon and removing the augmentation: `RefineryWnd` and `UnrefineryWnd` of the Interlude interface, in one
//! window. The original takes the items by drag and drop from the inventory. Here the items that fit the current step stand
//! below, and a click picks one, which also works on a touch screen.

use crate::button::TextButton;
use crate::color::Argb;
use crate::draw::DrawList;
use crate::font::BitmapFont;
use crate::frame::{BUTTON_SIZE, BUTTON_Y, CLOSE_INSET, FrameCtrl, FrameMode};
use crate::inventory::{SLOT, thousands};
use crate::item_grid::{GridEntry, GridHit, ItemGrid};
use crate::progress::ProgressCtrl;
use crate::scroll::ScrollHit;
use crate::window::{Rect, WindowId};
use crate::xdat_paint_html::wrap_text;

pub const WINDOW_ID: WindowId = WindowId(0x10000 + 91);

/// The original window, and the height of the choice below it.
const PLATE: (i32, i32) = (266, 244);
const CHOICE_HEIGHT: i32 = 86;
pub const SIZE: (i32, i32) = (PLATE.0, PLATE.1 + CHOICE_HEIGHT);

pub const BACK: &str = "L2UI_CH3.RefineryWnd.RefineWnd_back";
pub const BACK_DONE: &str = "L2UI_CH3.RefineryWnd.RefineWnd_back_pattern";
pub const SLOT_BACKS: [&str; 3] =
    ["L2UI_CH3.RefineryWnd.RefineSlot_Item", "L2UI_CH3.RefineryWnd.RefineSlot_Mineral", "L2UI_CH3.RefineryWnd.RefineSlot_Jemstone"];
/// Around a slot that waits for an item, and one that has it.
pub const SLOT_WANTED: &str = "L2UI_CH3.RefineryWnd.refineslot1";
pub const SLOT_FILLED: &str = "L2UI_CH3.RefineryWnd.refineslot2";
const GAUGE: ProgressCtrl =
    ProgressCtrl { back: "L2UI_CH3.RefineryWnd.refinegage_back", fill: "L2UI_CH3.RefineryWnd.refinegage", inset: 0 };
const BUTTON: &str = "L2UI_CH3.Button.smallbutton2";
const BUTTON_DOWN: &str = "L2UI_CH3.Button.smallbutton2_down";

const SLOT_SIZE: i32 = 34;
/// Weapon, Life Stone, gemstones.
pub const SLOTS: [(i32, i32); 3] = [(77, 51), (157, 51), (117, 91)];
/// The only slot when an augmentation is removed, and the finished weapon.
pub const MIDDLE_SLOT: (i32, i32) = (116, 80);
const GLOW: (i32, i32) = (40, 45);
const GLOW_RISE: i32 = 9;
const TEXT_RECT: Rect = Rect::new(14, 132, 238, 50);
const DONE_TEXT_Y: i32 = 122;
const TEXT_COLOR: Argb = Argb(0xffbbbbbb);
const LOW_COLOR: Argb = Argb(0xffff6050);
const LABEL_POS: (i32, i32) = (38, 183);
const VALUE_RIGHT: i32 = 113 + 114;
const GAUGE_RECT: Rect = Rect::new(8, 200, 250, 5);
pub const GO_RECT: Rect = Rect::new(56, 215, 65, 20);
pub const CLOSE_RECT: Rect = Rect::new(136, 215, 65, 20);
pub const GRID_RECT: Rect = Rect::new(13, PLATE.1 + 4, 240, CHOICE_HEIGHT - 10);
pub const GRID_COLS: usize = 6;
pub const GRID_ROWS: usize = 2;
/// The distance between the squares drawn on the plate.
const GRID_CELL: i32 = 37;

pub const AUGMENT_SYSSTRING: u32 = 1477;
pub const REMOVE_TITLE_SYSSTRING: u32 = 1478;
pub const REMOVE_SYSSTRING: u32 = 1479;
pub const FEE_SYSSTRING: u32 = 1482;
pub const GEMS_SYSSTRING: u32 = 1483;
pub const CLOSE_SYSSTRING: u32 = 908;

pub const INITIAL_POSITION: crate::initial_position::InitialPosition =
    crate::initial_position::InitialPosition { enabled: true, horizontal_mode: 2, vertical_mode: 2, x: SIZE.0, y: SIZE.1 };

pub fn default_position(viewport: (i32, i32)) -> (i32, i32) {
    (((viewport.0 - SIZE.0) / 2).max(0), ((viewport.1 - SIZE.1) / 2).max(0))
}

pub fn grip() -> Rect {
    FrameCtrl::new(FrameMode::Title).grip(SIZE.0, SIZE.1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Make,
    Remove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefineHit {
    Close,
    /// One of the slots above.
    Slot(usize),
    /// One of the items to choose from.
    Choice(usize),
    Scroll(ScrollHit),
    Go,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefineView {
    pub mode: Mode,
    pub slots: [Option<GridEntry>; 3],
    /// The slot the choice below is for.
    pub wanted: Option<usize>,
    /// The weapon alone in the middle, on the plate for a success.
    pub done: bool,
    pub text: String,
    /// The gemstones or the adena it takes.
    pub cost: Option<i64>,
    pub too_dear: bool,
    /// Elapsed and total milliseconds.
    pub progress: Option<(i32, i32)>,
    pub choice: Vec<GridEntry>,
    pub grid: ItemGrid,
    pub go: TextButton,
    pub cancel: TextButton,
    pub pressed: Option<RefineHit>,
    labels: [String; 5],
    frame: FrameCtrl,
}

impl RefineView {
    pub fn new(lookup: impl Fn(u32) -> Option<String>) -> RefineView {
        let text = |id, english: &str| lookup(id).unwrap_or_else(|| english.into());
        let mut view = RefineView {
            mode: Mode::Make,
            slots: Default::default(),
            wanted: Some(0),
            done: false,
            text: String::new(),
            cost: None,
            too_dear: false,
            progress: None,
            choice: Vec::new(),
            grid: ItemGrid { show_count: true, ..ItemGrid::new(GRID_RECT, GRID_COLS, GRID_ROWS) },
            go: TextButton::new(GO_RECT, BUTTON, BUTTON_DOWN, ""),
            cancel: TextButton::new(CLOSE_RECT, BUTTON, BUTTON_DOWN, &text(CLOSE_SYSSTRING, "Close")),
            pressed: None,
            labels: [
                text(AUGMENT_SYSSTRING, "Augment"),
                text(REMOVE_TITLE_SYSSTRING, "Remove Augmentation"),
                text(REMOVE_SYSSTRING, "Remove"),
                text(GEMS_SYSSTRING, "Gemstones Needed"),
                text(FEE_SYSSTRING, "Removal Fee"),
            ],
            frame: FrameCtrl::titled("", true),
        };
        view.open(Mode::Make);
        view
    }

    /// An empty window for the one or the other.
    pub fn open(&mut self, mode: Mode) {
        let [augment, remove_title, remove, ..] = &self.labels;
        let (title, button) = match mode {
            Mode::Make => (augment, augment),
            Mode::Remove => (remove_title, remove),
        };
        self.frame = FrameCtrl::titled(title, true);
        self.go.label.clone_from(button);
        self.go.enabled = false;
        self.mode = mode;
        self.slots = Default::default();
        self.wanted = Some(0);
        self.done = false;
        self.text.clear();
        self.cost = None;
        self.too_dear = false;
        self.progress = None;
        self.pressed = None;
        self.choice.clear();
        self.grid.clear();
    }

    pub fn set_choice(&mut self, choice: Vec<GridEntry>) {
        if self.choice != choice {
            self.grid.update_rows(choice.len());
            self.choice = choice;
        }
    }

    /// Where each slot stands now.
    pub fn slot_places(&self) -> &'static [(i32, i32)] {
        if self.done || self.mode == Mode::Remove { &[MIDDLE_SLOT] } else { &SLOTS }
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<RefineHit> {
        if Rect::new(SIZE.0 - CLOSE_INSET, BUTTON_Y, BUTTON_SIZE, BUTTON_SIZE).contains(x, y) {
            return Some(RefineHit::Close);
        }
        if self.go.enabled && self.go.contains(x, y) {
            return Some(RefineHit::Go);
        }
        if self.cancel.contains(x, y) {
            return Some(RefineHit::Cancel);
        }
        if let Some(index) = self.slot_places().iter().position(|(sx, sy)| Rect::new(*sx, *sy, SLOT_SIZE, SLOT_SIZE).contains(x, y)) {
            return Some(RefineHit::Slot(index));
        }
        match self.grid.hit(x, y)? {
            GridHit::Slot(index) => (index < self.choice.len()).then_some(RefineHit::Choice(index)),
            GridHit::Scroll(hit) => Some(RefineHit::Scroll(hit)),
        }
    }

    pub fn paint(&self, list: &mut DrawList, x: i32, y: i32, font: &BitmapFont, alpha: f32) {
        let (w, h) = PLATE;
        self.frame.paint(list, x, y, w, h, font, alpha);
        list.draw_texture(x, y + 20, w, h - 20, 0, 0, w, h - 20, BACK, alpha);
        if self.done {
            list.draw_texture(x + 7, y + 32, 254, 140, 0, 0, 254, 140, BACK_DONE, alpha);
        }
        for (index, &(sx, sy)) in self.slot_places().iter().enumerate() {
            let entry = self.slots[index].as_ref();
            let (sx, sy) = (x + sx, y + sy);
            let wanted = self.wanted == Some(index) && !self.done;
            if entry.is_some() || wanted {
                let glow = if entry.is_some() { SLOT_FILLED } else { SLOT_WANTED };
                list.draw_texture(sx - (GLOW.0 - SLOT_SIZE) / 2, sy - GLOW_RISE, GLOW.0, GLOW.1, 0, 0, GLOW.0, GLOW.1, glow, 1.0);
            }
            match entry {
                Some(entry) => {
                    list.draw_texture(sx + 1, sy + 1, SLOT, SLOT, 0, 0, SLOT, SLOT, entry.icon(), 1.0);
                }
                None => list.draw_texture(sx, sy, SLOT_SIZE, SLOT_SIZE, 0, 0, SLOT_SIZE, SLOT_SIZE, SLOT_BACKS[index], 1.0),
            }
        }
        // The finished window has no price below the text, so a long bonus gets that room as well.
        let (top, room) = if self.done { (DONE_TEXT_Y, GO_RECT.y - 4 - DONE_TEXT_Y) } else { (TEXT_RECT.y, TEXT_RECT.h) };
        let line_height = font.line_height as i32 + 1;
        for (index, line) in wrap_text(&self.text, TEXT_RECT.w, font).iter().take((room / line_height).max(1) as usize).enumerate() {
            let left = TEXT_RECT.x + (TEXT_RECT.w - font.measure(line) as i32) / 2;
            list.draw_text(x + left, y + top + index as i32 * line_height, TEXT_COLOR, line, font);
        }
        if let Some(cost) = self.cost.filter(|_| !self.done) {
            let label = if self.mode == Mode::Make { &self.labels[3] } else { &self.labels[4] };
            list.draw_text(x + LABEL_POS.0, y + LABEL_POS.1, TEXT_COLOR, label, font);
            let value = thousands(cost);
            let color = if self.too_dear { LOW_COLOR } else { TEXT_COLOR };
            list.draw_text(x + VALUE_RIGHT - font.measure(&value) as i32, y + LABEL_POS.1, color, &value, font);
        }
        if let Some((elapsed, total)) = self.progress {
            let Rect { x: gx, y: gy, w, h } = GAUGE_RECT;
            // The control shows what is left. Here the bar grows.
            GAUGE.paint(list, x + gx, y + gy, w, h, total - elapsed.clamp(0, total), total);
        }
        self.go.paint(list, x, y, self.pressed == Some(RefineHit::Go), font);
        self.cancel.paint(list, x, y, self.pressed == Some(RefineHit::Cancel), font);
        self.paint_choice(list, x, y, font, alpha);
    }

    fn paint_choice(&self, list: &mut DrawList, x: i32, y: i32, font: &BitmapFont, alpha: f32) {
        // The rows of the enchant window's plate, which has the same grid.
        const PLATE_BACK: &str = crate::enchant_wnd::BACK;
        // A little under the plate above, which ends in transparent pixels.
        let top = PLATE.1 - 4;
        let rows = GRID_RECT.y - top + GRID_ROWS as i32 * GRID_CELL - 1;
        let grid_top = crate::enchant_wnd::GRID_RECT.y - crate::enchant_wnd::BACK_RECT.y;
        let above = GRID_RECT.y - top;
        list.draw_texture(x, y + top, SIZE.0, rows, 0, grid_top - above, 256, rows, PLATE_BACK, alpha);
        let end = SIZE.1 - top - rows;
        list.draw_texture(x, y + top + rows, SIZE.0, end, 0, crate::enchant_wnd::BACK_RECT.h - end, 256, end, PLATE_BACK, alpha);
        self.grid.paint(list, x, y, &self.choice, font);
    }
}

const _: () = assert!(GRID_COLS == crate::enchant_wnd::GRID_COLS);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::{Glyphs, gly};

    fn font() -> BitmapFont {
        let glyphs: Vec<[i32; 4]> = (0..95).map(|i| [i * 7, 6, 0, 13]).collect();
        BitmapFont::new("f".into(), Glyphs::parse(&gly(&[(0x20, &glyphs)], (1024, 128))).unwrap())
    }

    fn entry(object_id: i32) -> GridEntry {
        GridEntry { object_id, icon: format!("icon.{object_id}"), count: 1, ..Default::default() }
    }

    fn painted(view: &RefineView) -> Vec<String> {
        let mut list = DrawList::default();
        view.paint(&mut list, 0, 0, &font(), 1.0);
        list.quads.iter().map(|quad| quad.texture.to_string()).collect()
    }

    #[test]
    fn three_slots_to_augment_and_one_to_remove() {
        let mut view = RefineView::new(|_| None);
        assert_eq!(view.hit(80, 55), Some(RefineHit::Slot(0)));
        assert_eq!(view.hit(160, 55), Some(RefineHit::Slot(1)));
        assert_eq!(view.hit(120, 95), Some(RefineHit::Slot(2)));
        assert_eq!(view.go.label, "Augment");
        let textures = painted(&view);
        assert!(SLOT_BACKS.iter().chain([&SLOT_WANTED]).all(|name| textures.iter().any(|texture| texture == name)));
        view.open(Mode::Remove);
        assert_eq!((view.hit(80, 55), view.hit(120, 95)), (None, Some(RefineHit::Slot(0))));
        assert_eq!(view.go.label, "Remove");
        view.slots[0] = Some(entry(7));
        let textures = painted(&view);
        assert!(textures.iter().any(|texture| texture == "icon.7") && textures.iter().any(|texture| texture == SLOT_FILLED));
    }

    #[test]
    fn a_click_picks_from_the_choice_and_the_button_works_only_when_ready() {
        let mut view = RefineView::new(|_| None);
        view.set_choice(vec![entry(1), entry(2)]);
        assert_eq!(view.hit(GRID_RECT.x + 1, GRID_RECT.y + 1), Some(RefineHit::Choice(0)));
        assert_eq!(view.hit(GRID_RECT.x + 38, GRID_RECT.y + 1), Some(RefineHit::Choice(1)));
        assert_eq!(view.hit(GRID_RECT.x + 75, GRID_RECT.y + 1), None);
        assert_eq!(view.hit(GO_RECT.x + 2, GO_RECT.y + 2), None);
        view.go.enabled = true;
        assert_eq!(view.hit(GO_RECT.x + 2, GO_RECT.y + 2), Some(RefineHit::Go));
        assert_eq!(view.hit(CLOSE_RECT.x + 2, CLOSE_RECT.y + 2), Some(RefineHit::Cancel));
        assert_eq!(view.hit(SIZE.0 - CLOSE_INSET, BUTTON_Y), Some(RefineHit::Close));
    }

    #[test]
    fn everything_stays_inside_the_window_and_the_bar_grows() {
        let mut view = RefineView::new(|_| None);
        view.text = "Active: Teleports the caster to a village. ".repeat(6);
        view.cost = Some(1234);
        view.set_choice((0..40).map(entry).collect());
        let bar = |view: &RefineView| {
            let mut list = DrawList::default();
            view.paint(&mut list, 0, 0, &font(), 1.0);
            assert!(list.quads.iter().all(|q| q.x >= 0.0 && q.y >= 0.0 && q.x + q.w <= SIZE.0 as f32 && q.y + q.h <= SIZE.1 as f32));
            list.quads.iter().find(|quad| quad.texture == GAUGE.fill).map(|quad| quad.w)
        };
        assert_eq!(bar(&view), None);
        view.progress = Some((500, 2000));
        assert_eq!(bar(&view), Some(63.0));
        view.progress = Some((9000, 2000));
        assert_eq!(bar(&view), Some(250.0));
        view.progress = None;
        view.done = true;
        assert_eq!(bar(&view), None);
        assert!(painted(&view).iter().any(|texture| texture == BACK_DONE));
    }
}
