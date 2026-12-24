//! Augmenting a weapon and removing the augmentation: which step comes next, and what each one sends. Every item goes to the
//! server when it is picked and gets into its slot when the server agrees. A refusal leaves all as it was, so that something
//! else can be picked.

use std::collections::HashMap;
use std::time::Duration;

use killer_assets::client::DatTables;
use killer_platform::time::Instant;
use killer_ui::inventory::{InventoryItemView, InventoryView, item_wnd_wheel};
use killer_ui::item_grid::GridEntry;
use killer_ui::refine_wnd::{GRID_RECT, GRID_ROWS, Mode, RefineHit, RefineView, WINDOW_ID};
use killer_ui::scroll::{BUTTON_SIZE, ScrollHit, line_down, line_up};
use killer_ui::window::Desktop;
use l2_dat::optiondata::OptionData;
use l2_net::game::SystemMessageArg;
use l2_net::game::interlude_refine::{RefineEvent, RefineRequest, options};

const LIFE_STONES: std::ops::RangeInclusive<i32> = 8723..=8762;
const TYPE2_WEAPON: i32 = 0;
/// The lowest grade that can be augmented, as in `ItemTipData::grade`.
const GRADE_C: usize = 2;

const NOT_ENOUGH_ADENA: u32 = 279;
const PICK_WEAPON: u32 = 1957;
const PICK_STONE: u32 = 1958;
const PICK_GEMS: u32 = 1959;
const MADE: u32 = 1962;
const PICK_AUGMENTED: u32 = 1963;
const REMOVED: u32 = 1965;
const READY: u32 = 1984;

const SOUND_PICK: &str = "ItemSound2.smelting.Smelting_dragin";
const SOUND_PUT_BACK: &str = "Itemsound2.smelting.smelting_dragout";
const SOUND_WORK: &str = "ItemSound2.smelting.smelting_loding";
const SOUND_REMOVED: &str = "ItemSound2.smelting.smelting_finalA";
const SOUND_MADE: [&str; 3] =
    ["ItemSound2.smelting.smelting_finalB", "ItemSound2.smelting.smelting_finalC", "ItemSound2.smelting.smelting_finalD"];

/// The bar runs this long before the request goes out, and closing the window until then stops it.
const WORK: Duration = Duration::from_secs(2);
/// The server says nothing at all when an item is gone.
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The slot with this number is next.
    Pick(usize),
    Ready,
    Working(Instant),
    Asked(Instant),
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefineAction {
    Send(RefineRequest),
    Sound(&'static str),
}

#[derive(Debug)]
pub struct RefineWindow {
    pub view: RefineView,
    options: HashMap<u32, OptionData>,
    texts: HashMap<u32, String>,
    gem_name: String,
    step: Step,
    /// The object ids of weapon, Life Stone and gemstones, as far as the server agreed to them.
    picked: [Option<i32>; 3],
    gems: (i32, i32),
    price: i64,
    bonus: [u32; 2],
}

impl RefineWindow {
    pub fn new(lookup: impl Fn(u32) -> Option<String>) -> RefineWindow {
        RefineWindow {
            view: RefineView::new(lookup),
            options: HashMap::new(),
            texts: HashMap::new(),
            gem_name: String::new(),
            step: Step::Pick(0),
            picked: [None; 3],
            gems: (0, 0),
            price: 0,
            bonus: [0; 2],
        }
    }

    pub fn set_tables(&mut self, tables: &DatTables) {
        self.view = RefineView::new(|id| tables.sysstring.get(&id).cloned());
        self.options.clone_from(&tables.optiondata);
        let text = |id| (id, crate::ui2d::system_text(Some(tables), id, &[]));
        self.texts = [NOT_ENOUGH_ADENA, PICK_WEAPON, PICK_STONE, MADE, PICK_AUGMENTED, READY].into_iter().map(text).collect();
    }

    fn text(&self, id: u32) -> String {
        self.texts.get(&id).cloned().unwrap_or_default()
    }

    /// What an augmentation does, a line for each bonus.
    pub fn bonus_lines(&self, augmentation: i32) -> Vec<String> {
        self.lines_of(options(augmentation))
    }

    fn lines_of(&self, ids: [u32; 2]) -> Vec<String> {
        ids.iter().filter_map(|id| self.options.get(id)).flat_map(|option| option.lines.iter().cloned()).collect()
    }

    fn open(&mut self, mode: Mode, desktop: &mut Desktop) {
        self.view.open(mode);
        self.step = Step::Pick(0);
        self.picked = [None; 3];
        crate::ui_keys::set_visible(desktop, WINDOW_ID, true);
    }

    pub fn close(&mut self, desktop: &mut Desktop) {
        self.view.open(self.view.mode);
        self.step = Step::Pick(0);
        self.picked = [None; 3];
        crate::ui_keys::set_visible(desktop, WINDOW_ID, false);
    }

    /// Back to the slot with this number, which gets empty along with the later ones.
    fn back_to(&mut self, slot: usize) {
        self.picked[slot..].fill(None);
        self.step = Step::Pick(slot);
        self.view.grid.clear();
        self.drop_press();
    }

    /// A button counts for what it showed when it was pressed, so a change of that takes the press back.
    fn drop_press(&mut self) {
        if matches!(self.view.pressed, Some(RefineHit::Go | RefineHit::Slot(_) | RefineHit::Choice(_))) {
            self.view.pressed = None;
        }
    }

    fn put(&mut self, slot: usize, object_id: i32) {
        self.back_to(slot);
        self.picked[slot] = Some(object_id);
        let last = if self.view.mode == Mode::Make { 2 } else { 0 };
        self.step = if slot == last { Step::Ready } else { Step::Pick(slot + 1) };
    }

    fn busy(&self) -> bool {
        matches!(self.step, Step::Working(_) | Step::Asked(_))
    }

    pub fn world_event(&mut self, event: &RefineEvent, desktop: &mut Desktop) -> Option<RefineAction> {
        match *event {
            RefineEvent::ShowMake => self.open(Mode::Make, desktop),
            RefineEvent::ShowCancel => self.open(Mode::Remove, desktop),
            // An answer that comes late, when the window is closed or at work, is of no use any more.
            _ if !desktop.window(WINDOW_ID).is_some_and(|window| window.visible) => {}
            RefineEvent::Made { options } if self.view.mode == Mode::Make && self.picked[0].is_some() => {
                let Some(bonus) = options else {
                    self.step = if self.picked[2].is_some() { Step::Ready } else { self.step };
                    return None;
                };
                self.bonus = bonus.map(|id| id as u32);
                self.step = Step::Done;
                let quality = self.bonus.iter().filter_map(|id| self.options.get(id)).map(|option| option.quality).max().unwrap_or(1);
                return Some(RefineAction::Sound(SOUND_MADE[(quality.max(1) as usize - 1).min(2)]));
            }
            RefineEvent::Cancelled { success } if self.view.mode == Mode::Remove && self.picked[0].is_some() => {
                self.step = if success { Step::Done } else { Step::Ready };
                return success.then_some(RefineAction::Sound(SOUND_REMOVED));
            }
            _ if self.busy() => {}
            RefineEvent::ItemFits { object_id } if self.view.mode == Mode::Make => {
                self.put(0, object_id);
                return Some(RefineAction::Sound(SOUND_PICK));
            }
            RefineEvent::StoneFits { object_id, gem_item_id, gem_count } if self.picked[0].is_some() && self.step != Step::Done => {
                self.gems = (gem_item_id, gem_count);
                self.put(1, object_id);
                return Some(RefineAction::Sound(SOUND_PICK));
            }
            RefineEvent::GemsFit { object_id, .. } if self.picked[1].is_some() && self.step != Step::Done => {
                self.put(2, object_id);
                return Some(RefineAction::Sound(SOUND_PICK));
            }
            RefineEvent::CancelItemFits { object_id, price } if self.view.mode == Mode::Remove => {
                self.price = price;
                self.put(0, object_id);
                return Some(RefineAction::Sound(SOUND_PICK));
            }
            _ => {}
        }
        None
    }

    fn fits(&self, slot: usize, item: &InventoryItemView) -> bool {
        match (self.view.mode, slot) {
            (Mode::Remove, _) => item.augmentation != 0,
            (Mode::Make, 0) => {
                item.augmentation == 0 && item.tip.as_ref().is_none_or(|tip| tip.type2 == TYPE2_WEAPON && tip.grade >= GRADE_C)
            }
            (Mode::Make, 1) => LIFE_STONES.contains(&item.item_id),
            (Mode::Make, _) => item.item_id == self.gems.0,
        }
    }

    /// Once a frame. Gives the request when the bar has run through.
    pub fn sync(&mut self, inventory: &InventoryView, tables: Option<&DatTables>, desktop: &Desktop, now: Instant) -> Option<RefineAction> {
        if !desktop.window(WINDOW_ID).is_some_and(|window| window.visible) {
            return None;
        }
        let find = |object_id: i32| inventory.items.iter().find(|item| item.object_id == object_id);
        // Something picked was sold, used or destroyed meanwhile, or too few gemstones are left. While the answer is on its way
        // that's the point of it.
        let needed = [1, 1, self.gems.1];
        let gone = |(picked, needed): (&Option<i32>, i32)| picked.is_some_and(|id| find(id).is_none_or(|item| item.count < needed));
        if !matches!(self.step, Step::Asked(_) | Step::Done)
            && let Some(slot) = self.picked.iter().zip(needed).position(gone)
        {
            self.back_to(slot);
        }
        let make = self.view.mode == Mode::Make;
        if !make && self.price > inventory.adena && matches!(self.step, Step::Working(_)) {
            self.step = Step::Ready;
        }
        let mut action = None;
        match self.step {
            Step::Working(since) if now.saturating_duration_since(since) >= WORK => {
                self.step = Step::Asked(now);
                action = self.final_request().map(RefineAction::Send);
            }
            Step::Asked(since) if now.saturating_duration_since(since) >= PATIENCE => self.step = Step::Ready,
            _ => {}
        }

        self.view.done = self.step == Step::Done;
        for (slot, picked) in self.picked.iter().enumerate() {
            match picked.map(find) {
                Some(Some(item)) => self.view.slots[slot] = Some(grid_entry(item)),
                Some(None) => {}
                None => self.view.slots[slot] = None,
            }
        }
        // After a success the next weapon can be picked right away.
        self.view.wanted = match self.step {
            Step::Pick(slot) => Some(slot),
            Step::Done => Some(0),
            _ => None,
        };
        let choice = self.view.wanted.map_or_else(Vec::new, |slot| {
            inventory.equipped().chain(inventory.listed()).filter(|item| self.fits(slot, item)).map(grid_entry).collect()
        });
        if let Some(RefineHit::Choice(index)) = self.view.pressed
            && self.view.choice.get(index).map(|entry| entry.object_id) != choice.get(index).map(|entry| entry.object_id)
        {
            self.drop_press();
        }
        self.view.set_choice(choice);
        self.view.progress = match self.step {
            Step::Working(since) => Some((now.saturating_duration_since(since).as_millis().min(i32::MAX as u128) as i32, WORK.as_millis() as i32)),
            Step::Asked(_) => Some((1, 1)),
            _ => None,
        };
        self.view.cost = match (make, self.picked) {
            (true, [_, Some(_), _]) => Some(i64::from(self.gems.1)),
            (false, [Some(_), ..]) => Some(self.price),
            _ => None,
        };
        self.view.too_dear = !make && self.view.cost.is_some_and(|price| price > inventory.adena);
        self.view.go.enabled = self.step == Step::Ready && !self.view.too_dear;
        let weapon = self.picked[0].and_then(find);
        if self.step == Step::Pick(2) {
            self.gem_name = tables
                .and_then(|tables| u32::try_from(self.gems.0).ok().and_then(|id| tables.itemname.get(&id)))
                .map(|item| item.name.clone())
                .unwrap_or_default();
        }
        self.view.text = match (self.step, make) {
            (Step::Pick(0), true) => self.text(PICK_WEAPON),
            (Step::Pick(1), true) => self.text(PICK_STONE),
            (Step::Pick(_), true) => {
                let arguments = [SystemMessageArg::Text(self.gem_name.clone()), SystemMessageArg::Number(self.gems.1)];
                crate::ui2d::system_text(tables, PICK_GEMS, &arguments)
            }
            (Step::Done, true) => match self.lines_of(self.bonus) {
                lines if lines.is_empty() => self.text(MADE),
                lines => lines.join("\n"),
            },
            (_, true) => self.text(READY),
            (Step::Pick(_), false) => self.text(PICK_AUGMENTED),
            (Step::Done, false) => {
                let name = weapon.map(|item| item.name.clone()).unwrap_or_default();
                crate::ui2d::system_text(tables, REMOVED, &[SystemMessageArg::Text(name)])
            }
            _ if self.view.too_dear => self.text(NOT_ENOUGH_ADENA),
            (_, false) => weapon.map(|item| self.bonus_lines(item.augmentation).join("\n")).unwrap_or_default(),
        };
        action
    }

    fn final_request(&self) -> Option<RefineRequest> {
        match (self.view.mode, self.picked) {
            (Mode::Make, [Some(target), Some(stone), Some(gems)]) => Some(RefineRequest::Make { target, stone, gems, count: self.gems.1 }),
            (Mode::Remove, [Some(target), ..]) => Some(RefineRequest::Cancel { target }),
            _ => None,
        }
    }

    pub fn mouse_down(&mut self, x: i32, y: i32) {
        self.view.pressed = self.view.hit(x, y);
        if let Some(RefineHit::Scroll(hit)) = self.view.pressed {
            let scroll = &mut self.view.grid.scroll;
            scroll.up_pressed = hit == ScrollHit::Up;
            scroll.down_pressed = hit == ScrollHit::Down;
            if let ScrollHit::Slider(at) = hit {
                scroll.slider.mouse_down(at);
            }
        }
    }

    pub fn mouse_move(&mut self, y: i32) -> bool {
        if !matches!(self.view.pressed, Some(RefineHit::Scroll(ScrollHit::Slider(_)))) {
            return false;
        }
        if let Some(first) = self.view.grid.scroll.slider.mouse_move(y - GRID_RECT.y - BUTTON_SIZE) {
            self.view.grid.scroll_row = first.max(0) as usize;
        }
        true
    }

    pub fn wheel(&mut self, x: i32, y: i32, delta: i32) -> bool {
        if !GRID_RECT.contains(x, y) {
            return false;
        }
        let grid = &self.view.grid;
        let first = item_wnd_wheel(grid.scroll_row as i32, grid.rows as i32, grid.total_rows(self.view.choice.len()), delta);
        self.view.grid.set_first_row(first);
        true
    }

    pub fn mouse_up(&mut self, over: Option<(i32, i32)>, desktop: &mut Desktop, now: Instant) -> Option<RefineAction> {
        let pressed = self.view.pressed.take()?;
        let released = over.and_then(|(x, y)| self.view.hit(x, y));
        if let RefineHit::Scroll(hit) = pressed {
            let grid = &mut self.view.grid;
            let (first, visible, total) = (grid.scroll_row as i32, GRID_ROWS as i32, grid.total_rows(self.view.choice.len()));
            grid.scroll.up_pressed = false;
            grid.scroll.down_pressed = false;
            grid.scroll.slider.mouse_up();
            match hit {
                _ if released != Some(pressed) => {}
                ScrollHit::Up => grid.set_first_row(line_up(first, visible, total)),
                ScrollHit::Down => grid.set_first_row(line_down(first, visible, total)),
                ScrollHit::Slider(_) => {}
            }
            return None;
        }
        if released != Some(pressed) {
            return None;
        }
        match pressed {
            RefineHit::Close | RefineHit::Cancel => {
                self.close(desktop);
                None
            }
            RefineHit::Slot(slot) if !self.busy() && self.picked[slot].is_some() => {
                self.back_to(slot);
                Some(RefineAction::Sound(SOUND_PUT_BACK))
            }
            RefineHit::Choice(index) => {
                let object_id = self.view.choice.get(index)?.object_id;
                let slot = self.view.wanted?;
                Some(RefineAction::Send(match (self.view.mode, slot, self.picked) {
                    (Mode::Remove, ..) => RefineRequest::ConfirmCancelItem { target: object_id },
                    (Mode::Make, 1, [Some(target), ..]) => RefineRequest::ConfirmStone { target, stone: object_id },
                    (Mode::Make, 2, [Some(target), Some(stone), _]) => {
                        RefineRequest::ConfirmGems { target, stone, gems: object_id, count: self.gems.1 }
                    }
                    _ => RefineRequest::ConfirmItem { target: object_id },
                }))
            }
            RefineHit::Go if self.step == Step::Ready => {
                self.step = Step::Working(now);
                Some(RefineAction::Sound(SOUND_WORK))
            }
            _ => None,
        }
    }

    /// The item under the mouse, for the tooltip.
    pub fn item_at(&self, x: i32, y: i32) -> Option<i32> {
        match self.view.hit(x, y)? {
            RefineHit::Choice(index) => self.view.choice.get(index).map(|entry| entry.object_id),
            RefineHit::Slot(slot) => self.view.slots[slot].as_ref().map(|entry| entry.object_id),
            _ => None,
        }
    }
}

fn grid_entry(item: &InventoryItemView) -> GridEntry {
    GridEntry {
        object_id: item.object_id,
        item_id: item.item_id,
        count: if item.count > 1 { item.count } else { 0 },
        enchant: item.enchant,
        icon: item.icons.first().cloned().unwrap_or_default(),
        name: item.name.clone(),
        add_name: item.add_name.clone(),
        description: item.description.clone(),
        weight: item.weight,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use killer_ui::item_tip::ItemTipData;
    use killer_ui::refine_wnd::{CLOSE_RECT, GO_RECT, MIDDLE_SLOT, SLOTS};
    use killer_ui::window::{Rect, Window};

    const SWORD: i32 = 1;
    const STONE: i32 = 2;
    const GEMS: i32 = 3;
    const OLD_SWORD: i32 = 4;
    const DAGGER_D: i32 = 5;

    struct Bench {
        window: RefineWindow,
        inventory: InventoryView,
        desktop: Desktop,
        now: Instant,
    }

    impl Bench {
        fn new() -> Bench {
            let mut desktop = Desktop::new((1280, 800));
            let mut window = Window::new(WINDOW_ID, Rect::new(0, 0, 266, 330), Rect::default());
            window.visible = false;
            desktop.windows.push(window);
            let mut inventory = InventoryView::with_sysstrings(|_| None);
            let item = |object_id, item_id, count, type2, grade, augmentation| InventoryItemView {
                object_id, item_id, count, augmentation, tip: Some(ItemTipData { type2, grade, ..Default::default() }), ..Default::default()
            };
            inventory.items = vec![
                item(SWORD, 2500, 1, 0, 2, 0),
                item(STONE, 8723, 3, 5, 0, 0),
                item(GEMS, 2130, 50, 5, 0, 0),
                item(OLD_SWORD, 2500, 1, 0, 2, 14561 << 16 | 1),
                item(DAGGER_D, 225, 1, 0, 1, 0),
            ];
            inventory.adena = 100_000;
            let mut window = RefineWindow::new(|_| None);
            window.options.insert(1, OptionData { quality: 1, lines: vec!["P. Def. +15.4".into()] });
            window.options.insert(14561, OptionData { quality: 3, lines: vec!["Active: Might".into()] });
            Bench { window, inventory, desktop, now: Instant::now() }
        }

        fn event(&mut self, event: RefineEvent) {
            self.window.world_event(&event, &mut self.desktop);
            self.sync();
        }

        fn sync(&mut self) -> Option<RefineAction> {
            self.window.sync(&self.inventory, None, &self.desktop, self.now)
        }

        fn wait(&mut self, time: Duration) -> Option<RefineAction> {
            self.now += time;
            self.sync()
        }

        fn click(&mut self, (x, y): (i32, i32)) -> Option<RefineAction> {
            self.window.mouse_down(x, y);
            let action = self.window.mouse_up(Some((x, y)), &mut self.desktop, self.now);
            self.sync();
            action
        }

        fn choice(&self) -> Vec<i32> {
            self.window.view.choice.iter().map(|entry| entry.object_id).collect()
        }

        fn visible(&self) -> bool {
            self.desktop.window(WINDOW_ID).unwrap().visible
        }

        fn ready() -> Bench {
            let mut bench = Bench::new();
            bench.event(RefineEvent::ShowMake);
            bench.event(RefineEvent::ItemFits { object_id: SWORD });
            bench.event(RefineEvent::StoneFits { object_id: STONE, gem_item_id: 2130, gem_count: 20 });
            bench.event(RefineEvent::GemsFit { object_id: GEMS, count: 20 });
            bench
        }
    }

    const FIRST: (i32, i32) = (GRID_RECT.x + 5, GRID_RECT.y + 5);
    const GO: (i32, i32) = (GO_RECT.x + 5, GO_RECT.y + 5);
    const CLOSE: (i32, i32) = (CLOSE_RECT.x + 5, CLOSE_RECT.y + 5);

    fn send(request: RefineRequest) -> Option<RefineAction> {
        Some(RefineAction::Send(request))
    }

    #[test]
    fn a_weapon_is_augmented_step_by_step() {
        let mut bench = Bench::new();
        bench.sync();
        assert!(!bench.visible());
        bench.event(RefineEvent::ShowMake);
        assert!(bench.visible());
        assert_eq!(bench.choice(), [SWORD], "no augmented weapon, and none below C grade");
        assert_eq!(bench.click(FIRST), send(RefineRequest::ConfirmItem { target: SWORD }));
        bench.event(RefineEvent::ItemFits { object_id: SWORD });
        assert_eq!(bench.choice(), [STONE]);
        assert_eq!(bench.click(FIRST), send(RefineRequest::ConfirmStone { target: SWORD, stone: STONE }));
        bench.event(RefineEvent::StoneFits { object_id: STONE, gem_item_id: 2130, gem_count: 20 });
        assert_eq!((bench.choice(), bench.window.view.cost), (vec![GEMS], Some(20)));
        assert_eq!(bench.click(FIRST), send(RefineRequest::ConfirmGems { target: SWORD, stone: STONE, gems: GEMS, count: 20 }));
        assert_eq!(bench.click(GO), None, "not before the server agreed");
        bench.event(RefineEvent::GemsFit { object_id: GEMS, count: 20 });
        assert_eq!(bench.click(GO), Some(RefineAction::Sound(SOUND_WORK)));
        assert_eq!(bench.wait(Duration::from_millis(1900)), None);
        assert_eq!(bench.click(GO), None);
        let make = RefineRequest::Make { target: SWORD, stone: STONE, gems: GEMS, count: 20 };
        assert_eq!(bench.wait(Duration::from_millis(200)), send(make));
        assert_eq!(bench.wait(Duration::from_millis(200)), None, "only once");
        // The server takes the items first and says so afterwards.
        bench.inventory.items.retain(|item| item.object_id != STONE && item.object_id != GEMS);
        bench.sync();
        bench.event(RefineEvent::Made { options: Some([1, 14561]) });
        assert!(bench.window.view.done);
        assert_eq!(bench.window.view.text, "P. Def. +15.4\nActive: Might");
        assert_eq!(bench.window.item_at(MIDDLE_SLOT.0 + 3, MIDDLE_SLOT.1 + 3), Some(SWORD));
    }

    #[test]
    fn closing_while_the_bar_runs_asks_for_nothing() {
        let mut bench = Bench::ready();
        bench.click(GO);
        bench.wait(Duration::from_millis(1000));
        assert_eq!(bench.click(CLOSE), None);
        assert!(!bench.visible());
        assert_eq!(bench.wait(Duration::from_secs(9)), None);
        bench.event(RefineEvent::ShowMake);
        assert_eq!((bench.choice(), bench.window.view.slots.iter().flatten().count()), (vec![SWORD], 0));
    }

    #[test]
    fn a_refusal_or_silence_leaves_the_window_ready_for_another_try() {
        let mut bench = Bench::ready();
        bench.click(GO);
        bench.wait(WORK);
        bench.event(RefineEvent::Made { options: None });
        assert_eq!(bench.click(GO), Some(RefineAction::Sound(SOUND_WORK)));
        assert!(matches!(bench.wait(WORK), Some(RefineAction::Send(_))));
        assert!(!bench.window.view.go.enabled);
        bench.wait(PATIENCE);
        assert!(bench.window.view.go.enabled);
        // A refused item sends no answer: the choice stands as before.
        bench.click((SLOTS[1].0 + 3, SLOTS[1].1 + 3));
        assert_eq!((bench.window.picked, bench.choice()), ([Some(SWORD), None, None], vec![STONE]));
        assert_eq!(bench.click(FIRST), bench.click(FIRST));
    }

    #[test]
    fn an_item_that_is_gone_takes_the_later_steps_with_it() {
        let mut bench = Bench::ready();
        bench.click(GO);
        bench.inventory.items.retain(|item| item.object_id != STONE);
        assert_eq!(bench.wait(WORK), None, "nothing is sent for a stone that isn't there");
        assert_eq!((bench.window.picked, bench.window.step), ([Some(SWORD), None, None], Step::Pick(1)));
    }

    #[test]
    fn a_press_counts_only_for_the_weapon_it_was_made_on() {
        const OTHER: i32 = 6;
        let mut bench = Bench::new();
        let other = InventoryItemView { object_id: OTHER, ..bench.inventory.items[3].clone() };
        bench.inventory.items.push(other);
        let fits = |object_id| RefineEvent::CancelItemFits { object_id, price: 1000 };
        bench.event(RefineEvent::ShowCancel);
        bench.event(fits(OLD_SWORD));
        bench.window.mouse_down(GO.0, GO.1);
        bench.event(fits(OTHER));
        assert_eq!(bench.window.mouse_up(Some(GO), &mut bench.desktop, bench.now), None);
        assert_eq!(bench.window.step, Step::Ready);
        assert_eq!(bench.wait(WORK), None);
        bench.click(GO);
        assert_eq!(bench.wait(WORK), send(RefineRequest::Cancel { target: OTHER }), "a new press is for the weapon shown now");

        // The same for the other window, and for the list below.
        let mut bench = Bench::ready();
        bench.window.mouse_down(GO.0, GO.1);
        bench.event(RefineEvent::GemsFit { object_id: GEMS, count: 20 });
        assert_eq!(bench.window.mouse_up(Some(GO), &mut bench.desktop, bench.now), None);
        let mut bench = Bench::new();
        bench.event(RefineEvent::ShowMake);
        bench.window.mouse_down(FIRST.0, FIRST.1);
        bench.event(RefineEvent::ItemFits { object_id: SWORD });
        assert_eq!(bench.window.mouse_up(Some(FIRST), &mut bench.desktop, bench.now), None);
    }

    #[test]
    fn too_few_gemstones_or_too_little_adena_stop_it() {
        for working in [false, true] {
            let mut bench = Bench::ready();
            if working {
                bench.click(GO);
            }
            bench.inventory.items[2].count = 20;
            bench.sync();
            assert_ne!(bench.window.step, Step::Pick(2), "just enough");
            bench.inventory.items[2].count = 19;
            assert_eq!(bench.wait(WORK), None);
            assert_eq!((bench.window.step, bench.window.view.go.enabled), (Step::Pick(2), false));
            assert_eq!(bench.window.picked, [Some(SWORD), Some(STONE), None]);
        }
        let mut bench = Bench::new();
        bench.event(RefineEvent::ShowCancel);
        bench.event(RefineEvent::CancelItemFits { object_id: OLD_SWORD, price: 100_000 });
        bench.click(GO);
        bench.inventory.adena = 99_999;
        assert_eq!(bench.wait(WORK), None);
        assert_eq!((bench.window.step, bench.window.view.go.enabled), (Step::Ready, false));
    }

    #[test]
    fn removing_costs_adena_and_waits_until_there_is_enough() {
        let mut bench = Bench::new();
        bench.event(RefineEvent::ShowCancel);
        assert_eq!(bench.choice(), [OLD_SWORD]);
        assert_eq!(bench.click(FIRST), send(RefineRequest::ConfirmCancelItem { target: OLD_SWORD }));
        bench.event(RefineEvent::CancelItemFits { object_id: OLD_SWORD, price: 150_000 });
        assert!(bench.window.view.too_dear);
        assert_eq!(bench.click(GO), None);
        bench.inventory.adena = 150_000;
        bench.sync();
        assert_eq!(bench.window.view.text, "P. Def. +15.4\nActive: Might");
        assert_eq!(bench.click(GO), Some(RefineAction::Sound(SOUND_WORK)));
        assert_eq!(bench.wait(WORK), send(RefineRequest::Cancel { target: OLD_SWORD }));
        bench.event(RefineEvent::Cancelled { success: true });
        assert!(bench.window.view.done);
        bench.event(RefineEvent::Made { options: Some([1, 1]) });
        assert!(bench.window.view.text.contains("1965"), "nothing of the other window gets in");
    }

    #[test]
    fn answers_for_a_closed_window_are_dropped() {
        let mut bench = Bench::new();
        bench.event(RefineEvent::ItemFits { object_id: SWORD });
        bench.event(RefineEvent::Made { options: Some([1, 1]) });
        assert!(!bench.visible());
        assert_eq!(bench.window.picked, [None; 3]);
    }
}
