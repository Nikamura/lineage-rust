//! The interface for somebody who watches another player's game in the browser. Its windows can be moved, sized, scrolled and
//! read, and the inventory opened. Nothing here reaches the paths that play the game (`GameUi::mouse_down_at`, `release_over`,
//! `key`), so a viewer has no way to send anything: what a window doesn't list below does nothing.

use crate::ui2d::{DEFAULT_CHAT_HEIGHT, GameUi};
use killer_ui::abnormal::{CELL, ICONS_PER_ROW, ICONS_X, MAX_ROWS, ROW_STEP};
use killer_ui::chat::{CHAT_WIDTH, MAX_HEIGHT, MIN_HEIGHT};
use killer_ui::duel::Columns;
use killer_ui::inventory::{GRID_RECT, GRID_ROWS, INVENTORY_SIZE, InventoryHit};
use killer_ui::menu::{BAG_RECT, BAG_SIZE};
use killer_ui::party::{BUFF_ICON, BUFFS_PER_ROW, CELL_STEP, MAX_MEMBERS, PARTY_MAX_WIDTH, PARTY_WIDTH, PartyHit};
use killer_ui::pet_status::PET_STATUS_SIZE;
use killer_ui::scroll::ScrollHit;
use killer_ui::shortcut::{SHORTCUT_LONG, SHORTCUT_SHORT};
use killer_ui::status::STATUS_SIZE;
use killer_ui::window::{Rect, WindowId as Id, clamp_to_screen};
use std::collections::BTreeMap;

/// Every window a viewer gets to see. The zone's name and the messages of the server lie over the picture besides.
pub const WINDOWS: [Id; 11] = [
    Id::STATUS, Id::TARGET, Id::PARTY_STATUS, Id::ABNORMAL_STATUS, Id::SHORTCUT, Id::CHAT, Id::RADAR, Id::PET_STATUS,
    Id::SUMMONED_STATUS, Id::INVENTORY, Id::MENU,
];

/// In a picture of this size, in points of the page, everything has its place at the full size.
const ROOMY: (f32, f32) = (900., 506.);
/// Smaller letters can't be read.
const SMALLEST: f32 = 0.7;
/// A picture narrower than this has an arrangement of its own.
const LARGE: i32 = 1000;
const EFFECTS: (i32, i32) = (ICONS_X + ICONS_PER_ROW as i32 * CELL, (MAX_ROWS as i32 + 1) * ROW_STEP + 1);
/// The compass is drawn this wide (`killer_render::radar::viewport`), more than the window it has in the game.
const RADAR_SIZE: (i32, i32) = (128, 102);
const PARTY_BUFFS: i32 = BUFFS_PER_ROW as i32 * BUFF_ICON;

/// How large the interface is drawn in a picture of so many points.
pub fn scale(width: f32, height: f32) -> f32 {
    let scale = (width / ROOMY.0).min(height / ROOMY.1).clamp(SMALLEST, 1.);
    // On a low picture the letters shrink a little more, so that the inventory still fits.
    scale.min((height / INVENTORY_SIZE.1 as f32).max(SMALLEST - 0.1))
}

/// Where a window was put, measured from the nearer edges, so that it stays there in a picture of another size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    right: bool,
    x: i32,
    bottom: bool,
    y: i32,
}

impl Place {
    fn of(rect: Rect, screen: (i32, i32)) -> Place {
        let right = rect.x * 2 + rect.w > screen.0;
        let bottom = rect.y * 2 + rect.h > screen.1;
        Place {
            right,
            x: if right { screen.0 - rect.x - rect.w } else { rect.x },
            bottom,
            y: if bottom { screen.1 - rect.y - rect.h } else { rect.y },
        }
    }

    fn rect(self, (w, h): (i32, i32), screen: (i32, i32)) -> Rect {
        let x = if self.right { screen.0 - w - self.x } else { self.x };
        let y = if self.bottom { screen.1 - h - self.y } else { self.y };
        clamp_to_screen(Rect::new(x, y, w, h), screen)
    }
}

/// What the viewer changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Arrangement {
    places: BTreeMap<u32, Place>,
    widths: BTreeMap<u32, i32>,
    chat: Option<i32>,
}

impl Arrangement {
    fn width(&self, id: Id) -> i32 {
        self.widths.get(&id.0).map_or(PARTY_WIDTH, |width| (*width).clamp(PARTY_WIDTH, PARTY_MAX_WIDTH))
    }
}

/// What needs a place.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Wish {
    screen: (i32, i32),
    status: i32,
    target: (i32, i32),
    party: usize,
    party_width: i32,
    buffs: bool,
    effects: i32,
    chat: i32,
    pet: bool,
    inventory: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Plan {
    spots: Vec<(Id, Rect)>,
    vertical: bool,
    rows: i32,
    columns: Option<Columns>,
    buffs: bool,
    cost: i32,
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

struct Room {
    screen: (i32, i32),
    taken: Vec<Rect>,
}

impl Room {
    /// The free spot nearest to where the window should be, along the edges of the picture and of the windows there already.
    fn find(&self, (w, h): (i32, i32), (x, y): (i32, i32)) -> Option<Rect> {
        if w > self.screen.0 || h > self.screen.1 {
            return None;
        }
        let (most_x, most_y) = (self.screen.0 - w, self.screen.1 - h);
        let (x, y) = (x.clamp(0, most_x), y.clamp(0, most_y));
        let mut xs = vec![x, 0, most_x];
        let mut ys = vec![y, 0, most_y];
        for rect in &self.taken {
            xs.extend([rect.x + rect.w, rect.x - w]);
            ys.extend([rect.y + rect.h, rect.y - h]);
        }
        xs.retain(|x| (0..=most_x).contains(x));
        ys.retain(|y| (0..=most_y).contains(y));
        let spots = xs.iter().flat_map(|x| ys.iter().map(|y| Rect::new(*x, *y, w, h)));
        spots.filter(|spot| !self.taken.iter().any(|rect| overlap(*spot, *rect))).min_by_key(|spot| (spot.x - x).pow(2) + (spot.y - y).pow(2))
    }
}

impl Wish {
    fn plan(&self) -> Plan {
        // Of plans that leave out equally much the first is taken.
        let bars = [(true, 2), (false, 2), (true, 1), (false, 1)];
        let plans = bars.into_iter().flat_map(|(vertical, rows)| (1..=4).map(move |columns| self.plan_with(vertical, rows, columns)));
        plans.min_by_key(|plan| plan.cost).expect("sixteen plans")
    }

    fn plan_with(&self, vertical: bool, rows: i32, columns: usize) -> Plan {
        let (w, h) = self.screen;
        let mut room = Room { screen: self.screen, taken: Vec::new() };
        let mut plan = Plan { spots: Vec::new(), vertical, rows, columns: None, buffs: false, cost: (2 - rows) * 10 };
        let across = rows * SHORTCUT_SHORT;
        let bar = if vertical { (across, SHORTCUT_LONG) } else { (SHORTCUT_LONG, across) };
        // What the bar takes at the right edge or at the bottom.
        let (right, bottom) = if vertical { (across, 0) } else { (0, across) };
        fn put(plan: &mut Plan, room: &mut Room, id: Id, sizes: &[(i32, i32)], ideal: (i32, i32), cost: i32) {
            match sizes.iter().find_map(|size| room.find(*size, ideal)) {
                Some(rect) => {
                    room.taken.push(rect);
                    plan.spots.push((id, rect));
                }
                None => plan.cost += cost,
            }
        }
        if self.inventory {
            put(&mut plan, &mut room, Id::INVENTORY, &[INVENTORY_SIZE], (w - right - INVENTORY_SIZE.0, h - bottom - INVENTORY_SIZE.1), 100);
        }
        put(&mut plan, &mut room, Id::STATUS, &[(self.status, STATUS_SIZE.1)], (0, 0), 100);
        let target = ((w - self.target.0) / 2).max(self.status + EFFECTS.0);
        put(&mut plan, &mut room, Id::TARGET, &[self.target], (target, 0), 80);
        let corner = w - right - RADAR_SIZE.0;
        put(&mut plan, &mut room, Id::MENU, &[BAG_SIZE], (corner - BAG_SIZE.0, 0), 100);
        self.put_party(&mut plan, &mut room, columns);
        put(&mut plan, &mut room, Id::SHORTCUT, &[bar], ((w - bar.0) / if vertical { 1 } else { 2 }, (h - bar.1) / if vertical { 2 } else { 1 }), 50);
        // Room for all rows of effects, so that nothing jumps when one ends.
        put(&mut plan, &mut room, Id::ABNORMAL_STATUS, &[(EFFECTS.0, EFFECTS.1.max(self.effects)), (EFFECTS.0, self.effects)], (self.status, 0), 30);
        put(&mut plan, &mut room, Id::CHAT, &[(CHAT_WIDTH, self.chat), (CHAT_WIDTH, MIN_HEIGHT as i32)], (0, h), 40);
        put(&mut plan, &mut room, Id::RADAR, &[RADAR_SIZE], (corner, 0), 20);
        if self.pet {
            put(&mut plan, &mut room, Id::PET_STATUS, &[PET_STATUS_SIZE], (self.status, EFFECTS.1), 30);
        }
        plan
    }

    fn put_party(&self, plan: &mut Plan, room: &mut Room, columns: usize) {
        if self.party == 0 {
            return;
        }
        plan.cost += (columns as i32 - 1) * 5;
        let under_status = (0, STATUS_SIZE.1);
        let found = if columns == 1 {
            let height = self.party as i32 * CELL_STEP;
            if self.buffs && let Some(rect) = room.find((self.party_width + PARTY_BUFFS, height), (0, EFFECTS.1)) {
                room.taken.push(rect);
                plan.buffs = true;
                plan.spots.push((Id::PARTY_STATUS, Rect { w: self.party_width, ..rect }));
                return;
            }
            [self.party_width, PARTY_WIDTH].into_iter().find_map(|width| room.find((width, height), under_status)).map(|rect| (rect, None))
        } else {
            let columns = Columns { rows: self.party.div_ceil(columns), width: 100 };
            room.find(columns.size(self.party), under_status).map(|rect| (rect, Some(columns)))
        };
        match found {
            Some((rect, columns)) => {
                room.taken.push(rect);
                plan.columns = columns;
                plan.spots.push((Id::PARTY_STATUS, rect));
            }
            None => plan.cost += 60,
        }
    }
}

/// What the pressed button holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Press {
    #[default]
    None,
    Picture,
    Move(Id),
    Width(Id),
    ChatHeight,
    InventorySlider,
    /// A part of a window that does nothing more.
    Window,
}

#[derive(Debug, Clone, Default)]
pub struct Viewer {
    small: Arrangement,
    large: Arrangement,
    /// Open until the viewer closes it, also on the next channel.
    inventory: bool,
    buffs: bool,
    press: Press,
    planned: Option<(Wish, Plan)>,
    revision: u32,
}

impl Viewer {
    /// Reads what `to_text` wrote. Anything else in it is ignored.
    pub fn from_text(text: &str) -> Viewer {
        let mut viewer = Viewer::default();
        for line in text.lines() {
            let mut words = line.split_whitespace();
            let arrangement = match words.next() {
                Some("small") => &mut viewer.small,
                Some("large") => &mut viewer.large,
                _ => continue,
            };
            let words: Vec<&str> = words.collect();
            let id = |word: &str| word.parse().ok().filter(|id| WINDOWS.contains(&Id(*id)));
            let number = |word: &str| word.parse::<i32>().ok().filter(|number| (0..=20_000).contains(number));
            match words[..] {
                ["place", window, right, x, bottom, y] => {
                    if let (Some(id), Some(x), Some(y)) = (id(window), number(x), number(y)) {
                        arrangement.places.insert(id, Place { right: right == "right", x, bottom: bottom == "bottom", y });
                    }
                }
                ["width", window, width] => {
                    if let (Some(id), Some(width)) = (id(window), number(width)) {
                        arrangement.widths.insert(id, width);
                    }
                }
                ["chat", height] => arrangement.chat = number(height),
                _ => {}
            }
        }
        viewer
    }

    pub fn to_text(&self) -> String {
        let mut text = String::new();
        for (name, arrangement) in [("small", &self.small), ("large", &self.large)] {
            for (id, place) in &arrangement.places {
                let (right, bottom) = (if place.right { "right" } else { "left" }, if place.bottom { "bottom" } else { "top" });
                text += &format!("{name} place {id} {right} {} {bottom} {}\n", place.x, place.y);
            }
            for (id, width) in &arrangement.widths {
                text += &format!("{name} width {id} {width}\n");
            }
            if let Some(height) = arrangement.chat {
                text += &format!("{name} chat {height}\n");
            }
        }
        text
    }

    /// Goes up when there is something new to store.
    pub fn revision(&self) -> u32 {
        self.revision
    }

    fn arrangement(&mut self, screen: (i32, i32)) -> &mut Arrangement {
        if screen.0 < LARGE { &mut self.small } else { &mut self.large }
    }

    /// Shows and places the windows of this frame. Everything that isn't for a viewer is hidden.
    pub fn arrange(&mut self, ui: &mut GameUi, target: bool) {
        ui.viewer = true;
        ui.chat.read_only = true;
        ui.shortcut.read_only = true;
        ui.shortcut.can_expand = true;
        ui.shortcut.pad_mode = false;
        ui.party_buffs_shown = self.buffs;
        ui.pet_no_buffs = true;
        let screen = ui.desktop.size;
        let shown = |id: Id| ui.desktop.window(id).filter(|window| window.visible).map(|window| window.rect);
        let arrangement = self.arrangement(screen).clone();
        let pets = [Id::PET_STATUS, Id::SUMMONED_STATUS].map(|id| shown(id).is_some());
        let effects = shown(Id::ABNORMAL_STATUS);
        let party = if shown(Id::PARTY_STATUS).is_some() { ui.party_cache.members.len().min(MAX_MEMBERS) } else { 0 };
        let wish = Wish {
            screen,
            status: arrangement.width(Id::STATUS),
            target: (arrangement.width(Id::TARGET), killer_ui::target::target_height(ui.target_expanded)),
            party,
            party_width: arrangement.width(Id::PARTY_STATUS),
            buffs: self.buffs,
            effects: effects.map_or(ROW_STEP + 1, |rect| rect.h),
            chat: arrangement.chat.unwrap_or(DEFAULT_CHAT_HEIGHT).clamp(MIN_HEIGHT as i32, MAX_HEIGHT as i32),
            pet: pets[0] || pets[1],
            inventory: self.inventory,
        };
        if self.planned.as_ref().is_none_or(|(planned, _)| *planned != wish) {
            let plan = wish.plan();
            self.planned = Some((wish.clone(), plan));
        }
        let Some((_, plan)) = &self.planned else { return };
        ui.shortcut.vertical = plan.vertical;
        ui.shortcut.extra_rows = plan.rows as usize - 1;
        ui.party_cache.columns = plan.columns;
        ui.party_cache.no_buffs = plan.columns.is_some() || self.buffs && !plan.buffs;
        let silent = ui.chat.is_silent();
        for window in &mut ui.desktop.windows {
            let id = window.id;
            if !WINDOWS.contains(&id) {
                window.visible &= id == Id::ZONE_TITLE;
                continue;
            }
            let wanted = match id {
                Id::TARGET => target,
                Id::PARTY_STATUS => party > 0,
                Id::ABNORMAL_STATUS => effects.is_some(),
                Id::CHAT => !silent,
                Id::PET_STATUS => pets[0],
                Id::SUMMONED_STATUS => pets[1],
                Id::INVENTORY => self.inventory,
                _ => true,
            };
            let spot = if id == Id::SUMMONED_STATUS { Id::PET_STATUS } else { id };
            let planned = plan.spots.iter().find(|(planned, _)| *planned == spot).map(|(_, rect)| *rect);
            let place = arrangement.places.get(&id.0);
            window.visible = wanted && (planned.is_some() || place.is_some());
            if !window.visible {
                continue;
            }
            let mut size = match (planned, id) {
                (Some(rect), _) => (rect.w, rect.h),
                (None, Id::STATUS) => (wish.status, STATUS_SIZE.1),
                (None, Id::TARGET) => wish.target,
                (None, Id::PARTY_STATUS) => (wish.party_width, party as i32 * CELL_STEP),
                (None, Id::CHAT) => (CHAT_WIDTH, wish.chat),
                (None, Id::SHORTCUT) => ui.shortcut.size(),
                (None, Id::INVENTORY) => INVENTORY_SIZE,
                (None, Id::MENU) => BAG_SIZE,
                (None, Id::RADAR) => RADAR_SIZE,
                (None, _) => (window.rect.w, window.rect.h),
            };
            if id == Id::ABNORMAL_STATUS && let Some(rect) = effects {
                size = (rect.w, rect.h);
            }
            window.rect = match (place, planned) {
                (Some(place), _) => place.rect(size, screen),
                (None, Some(rect)) => Rect::new(rect.x, rect.y, size.0, size.1),
                (None, None) => continue,
            };
            // Nothing else is done with a window, so it can be dragged anywhere.
            window.grip = Rect::new(0, 0, size.0, size.1);
            if id == Id::CHAT {
                ui.chat.height = size.1;
            }
        }
    }

    fn under(ui: &GameUi, x: i32, y: i32) -> Option<(Id, i32, i32)> {
        ui.window_under(x, y).filter(|(id, _, _)| WINDOWS.contains(id))
    }

    /// Whether this belongs to the picture, whose camera it may turn.
    pub fn pointer(&mut self, ui: &mut GameUi, kind: &str, x: i32, y: i32, button: i32) -> bool {
        match kind {
            "down" => {
                self.release(ui);
                self.press = self.pressed(ui, x, y, button);
            }
            "move" => {
                if self.press == Press::Picture {
                    return true;
                }
                self.moved(ui, x, y);
            }
            "up" | "cancel" => self.release(ui),
            "leave" => {
                ui.pointer_left();
                ui.keys.hover(None, &ui.shortcut);
            }
            _ => {}
        }
        matches!(self.press, Press::None | Press::Picture)
    }

    fn moved(&mut self, ui: &mut GameUi, x: i32, y: i32) {
        let place = |ui: &GameUi, id: Id| ui.desktop.window(id).map(|window| window.rect);
        let before = if let Press::Move(id) = self.press { place(ui, id) } else { None };
        ui.mouse_move(x, y);
        if let Some((Id::MENU, lx, ly)) = Self::under(ui, x, y).filter(|_| self.press == Press::None)
            && BAG_RECT.contains(lx, ly)
        {
            let name = ui.keys.sysstrings.get(&killer_ui::menu::MenuButton::Inventory.tooltip_sysstring()).cloned().unwrap_or_default();
            ui.keys.tooltip = (!name.is_empty()).then(|| killer_ui::tooltip::Tooltip { name, ..Default::default() });
        }
        let screen = ui.desktop.size;
        match self.press {
            Press::Move(id) => {
                if place(ui, id) != before {
                    self.keep(ui, id);
                }
            }
            Press::Width(id) => {
                if let Some(width) = ui.desktop.window(id).map(|window| window.rect.w) {
                    self.arrangement(screen).widths.insert(id.0, width);
                    self.keep(ui, id);
                }
            }
            Press::ChatHeight => {
                if self.arrangement(screen).chat != Some(ui.chat.height) {
                    self.arrangement(screen).chat = Some(ui.chat.height);
                    self.keep(ui, Id::CHAT);
                }
            }
            Press::InventorySlider => {
                if let Some(top) = ui.desktop.window(Id::INVENTORY).map(|window| window.rect.y) {
                    let y = y - top - GRID_RECT.y - killer_ui::scroll::BUTTON_SIZE;
                    if let Some(first) = ui.keys.inventory.scroll.slider.mouse_move(y) {
                        ui.keys.inventory.scroll_row = first.max(0) as usize;
                    }
                }
            }
            Press::None | Press::Picture | Press::Window => {}
        }
    }

    /// The window stays where it is now.
    fn keep(&mut self, ui: &GameUi, id: Id) {
        let screen = ui.desktop.size;
        let Some(window) = ui.desktop.window(id) else { return };
        let place = Place::of(window.rect, screen);
        self.arrangement(screen).places.insert(id.0, place);
    }

    fn pressed(&mut self, ui: &mut GameUi, x: i32, y: i32, button: i32) -> Press {
        let Some((id, lx, ly)) = Self::under(ui, x, y) else { return Press::Picture };
        // A finger points at something only by pressing it.
        ui.mouse_move(x, y);
        if button != 0 {
            return Press::Window;
        }
        ui.desktop.bring_to_front(id);
        let Some(window) = ui.desktop.window(id) else { return Press::Window };
        let width = window.rect.w;
        match id {
            Id::PARTY_STATUS if ui.party_cache.hit(lx, ly, width) == Some(PartyHit::BuffButton) => {
                self.buffs = !self.buffs;
                return Press::Window;
            }
            Id::TARGET if killer_ui::target::info_button().contains(lx, ly) => {
                ui.toggle_target_info();
                return Press::Window;
            }
            Id::STATUS | Id::TARGET | Id::PARTY_STATUS if (id != Id::PARTY_STATUS || ui.party_cache.columns.is_none()) && ui.status_resize.press(window, x, y) => {
                return Press::Width(id);
            }
            Id::SHORTCUT => {
                if let Some(button) = ui.shortcut.page_button_at(lx, ly) {
                    ui.shortcut.press_page_button(button);
                    return Press::Window;
                }
            }
            Id::CHAT => {
                if ui.chat.size_press(lx, ly) {
                    return Press::ChatHeight;
                }
                if let Some(tab) = ui.chat.tab_at(lx, ly) {
                    ui.chat.select_tab(tab);
                    return Press::Window;
                }
                if ui.chat.scroll_press(lx, ly) {
                    return Press::Window;
                }
            }
            Id::MENU if BAG_RECT.contains(lx, ly) => {
                self.toggle_inventory();
                return Press::Window;
            }
            Id::INVENTORY => match ui.keys.inventory.hit(lx, ly) {
                Some(InventoryHit::Close) => {
                    self.inventory = false;
                    return Press::Window;
                }
                Some(InventoryHit::Tab(tab)) => {
                    ui.keys.inventory.tab = tab;
                    ui.keys.inventory.update_rows();
                    return Press::Window;
                }
                Some(InventoryHit::Scroll(hit)) => return self.scroll(ui, hit),
                _ => {}
            },
            _ => {}
        }
        if ui.desktop.begin_drag(x, y) { Press::Move(id) } else { Press::Window }
    }

    fn scroll(&mut self, ui: &mut GameUi, hit: ScrollHit) -> Press {
        use killer_ui::scroll::{line_down, line_up};
        let inventory = &mut ui.keys.inventory;
        let (first, visible, total) = (inventory.scroll_row as i32, GRID_ROWS as i32, inventory.total_rows());
        match hit {
            ScrollHit::Up => inventory.set_first_row(line_up(first, visible, total)),
            ScrollHit::Down => inventory.set_first_row(line_down(first, visible, total)),
            ScrollHit::Slider(y) => {
                inventory.scroll.slider.mouse_down(y);
                return Press::InventorySlider;
            }
        }
        Press::Window
    }

    fn release(&mut self, ui: &mut GameUi) {
        if matches!(std::mem::take(&mut self.press), Press::Move(_) | Press::Width(_) | Press::ChatHeight) {
            self.revision = self.revision.wrapping_add(1);
        }
        ui.desktop.end_drag();
        ui.status_resize.release();
        ui.chat.size_release();
        ui.chat.scroll_release();
        ui.keys.inventory.scroll.slider.mouse_up();
    }

    /// Whether a window scrolled. Otherwise the wheel zooms the picture.
    pub fn wheel(&mut self, ui: &mut GameUi, x: i32, y: i32, ticks: f32) -> bool {
        match Self::under(ui, x, y) {
            Some((Id::CHAT, _, _)) => ui.chat.scroll_by(ticks.round() as i32),
            Some((Id::INVENTORY, lx, ly)) => {
                ui.keys.wheel(Id::INVENTORY, lx, ly, (ticks * killer_ui::inventory::WHEEL_DELTA as f32).round() as i32);
            }
            _ => return false,
        }
        ui.mouse_move(x, y);
        true
    }

    fn toggle_inventory(&mut self) {
        self.inventory = !self.inventory;
    }

    /// Tab or V, also with Alt, opens and closes the inventory, and Escape closes it. No other key does anything.
    pub fn key(&mut self, vk: u32) {
        match vk {
            0x09 | 0x56 => self.toggle_inventory(),
            0x1b => self.inventory = false,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui2d::{WorldViews, tests as game};
    use killer_platform::time::Instant;
    use killer_ui::abnormal::BuffIcon;
    use killer_ui::chat::ChatEntry;
    use killer_ui::party::PartyMemberView;
    use killer_world::World;

    fn member(id: i32) -> PartyMemberView {
        PartyMemberView {
            object_id: id, name: format!("Member{id}"), class_id: 17, cp: (1, 2), hp: (1, 2), mp: (1, 2), leader: id == 1,
            buffs: vec![BuffIcon { skill_id: 1069, level: 1, icon: Some("icon.skill1069".into()), ..Default::default() }],
        }
    }

    fn views(party: i32) -> WorldViews {
        let mut views = WorldViews::default();
        views.party.members = (1..=party).map(member).collect();
        views.abnormal.buffs = (0..24).map(|id| BuffIcon { skill_id: id, level: 1, ..Default::default() }).collect();
        views.abnormal.short_buff = Some(BuffIcon::default());
        views
    }

    /// A picture of so many points of the page, with everything a viewer can have in it.
    fn watch(viewer: &mut Viewer, (w, h): (i32, i32), party: i32) -> GameUi {
        let scale = scale(w as f32, h as f32);
        let mut ui = game::game_ui(((w as f32 / scale) as i32, (h as f32 / scale) as i32));
        ui.chat.ingest(&ChatEntry::new(0, "Somebody", "Hello"));
        frame(viewer, &mut ui, party);
        ui
    }

    fn frame(viewer: &mut Viewer, ui: &mut GameUi, party: i32) {
        ui.show_pet_window(&views(party));
        viewer.arrange(ui, true);
        ui.desktop.raise_newly_shown();
    }

    fn visible(ui: &GameUi) -> Vec<(Id, Rect)> {
        ui.desktop.windows.iter().filter(|window| window.visible).map(|window| (window.id, window.rect)).collect()
    }

    fn rect(ui: &GameUi, id: Id) -> Rect {
        ui.desktop.window(id).filter(|window| window.visible).unwrap_or_else(|| panic!("{id:?} is hidden")).rect
    }

    fn drag(viewer: &mut Viewer, ui: &mut GameUi, from: (i32, i32), to: (i32, i32)) {
        assert!(!viewer.pointer(ui, "down", from.0, from.1, 0));
        for step in 1..=10 {
            assert!(!viewer.pointer(ui, "move", from.0 + (to.0 - from.0) * step / 10, from.1 + (to.1 - from.1) * step / 10, 0));
            frame(viewer, ui, 8);
        }
        viewer.pointer(ui, "up", to.0, to.1, 0);
        frame(viewer, ui, 8);
    }

    #[test]
    fn nothing_covers_anything_in_a_picture_of_any_size() {
        let shapes = [(16, 9), (4, 3), (21, 9), (3, 4), (9, 19)];
        for width in (280..=2000).step_by(20) {
            for (across, down) in shapes {
                for party in [0, 1, 5, 8] {
                    for options in 0..4 {
                        let mut viewer = Viewer { inventory: options & 1 != 0, buffs: options & 2 != 0, ..Default::default() };
                        let ui = watch(&mut viewer, (width, width * down / across), party);
                        let screen = ui.desktop.size;
                        let mut shown = visible(&ui);
                        if options & 2 != 0 && !ui.party_cache.no_buffs && party > 0 {
                            let party = rect(&ui, Id::PARTY_STATUS);
                            shown.push((Id(0), Rect::new(party.x + party.w, party.y, PARTY_BUFFS, party.h)));
                        }
                        for (index, (id, rect)) in shown.iter().enumerate() {
                            assert!(rect.x >= 0 && rect.y >= 0 && rect.x + rect.w <= screen.0 && rect.y + rect.h <= screen.1, "{id:?} {rect:?} in {screen:?}");
                            for (other, there) in &shown[index + 1..] {
                                assert!(!overlap(*rect, *there), "{id:?} {rect:?} and {other:?} {there:?} at {width} {across}:{down} party {party} options {options}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn from_640_points_on_everything_has_a_place_with_both_pages_of_the_bar() {
        for width in [640, 800, 960, 1300, 1920] {
            for inventory in [false, true] {
                let mut viewer = Viewer { inventory, ..Default::default() };
                let ui = watch(&mut viewer, (width, width * 9 / 16), 8);
                for id in WINDOWS {
                    let expected = match id {
                        Id::PET_STATUS | Id::SUMMONED_STATUS => false,
                        Id::INVENTORY => inventory,
                        _ => true,
                    };
                    assert_eq!(ui.desktop.window(id).unwrap().visible, expected, "{id:?} at {width}, inventory {inventory}");
                }
                assert_eq!((ui.shortcut.rows(), ui.shortcut.row_page(0), ui.shortcut.row_page(1)), (1, 0, 1));
                assert_eq!(rect(&ui, Id::SHORTCUT).w, 92);
                assert_eq!(ui.party_cache.columns, None);
            }
        }
    }

    #[test]
    fn a_phone_keeps_what_fits() {
        for size in [(390, 292), (360, 270)] {
            for inventory in [false, true] {
                let mut viewer = Viewer { inventory, ..Default::default() };
                let ui = watch(&mut viewer, size, 8);
                for id in [Id::STATUS, Id::TARGET, Id::MENU, Id::PARTY_STATUS] {
                    rect(&ui, id);
                }
                assert_eq!(ui.desktop.window(Id::SHORTCUT).unwrap().visible, !inventory);
                assert_eq!(ui.desktop.window(Id::INVENTORY).unwrap().visible, inventory);
            }
        }
    }

    #[test]
    fn a_viewer_sees_no_line_to_write_in_no_menu_bar_and_no_empty_chat() {
        let mut viewer = Viewer::default();
        let mut ui = watch(&mut viewer, (1300, 731), 8);
        let paint = |ui: &GameUi| ui.frame(&World::default(), &[], &[], None, &views(8)).quads.iter().map(|quad| quad.texture.to_string()).collect::<Vec<_>>();
        let textures = paint(&ui);
        let has = |textures: &[String], texture: &str| textures.iter().any(|name| name == texture);
        assert!(has(&textures, killer_ui::chat::CHATTING_TAB_ON));
        for left_out in [killer_ui::chat::CHATTING_IME_EN, killer_ui::chat::CHATTING_OPTION, killer_ui::chat::MESSENGER_NORMAL, killer_ui::shortcut::SHORTCUT_ROTATE, killer_ui::shortcut::SHORTCUT_EXPAND] {
            assert!(!has(&textures, left_out), "{left_out}");
        }
        assert_eq!(killer_ui::menu::BUTTON_TEXTURES.map(|texture| has(&textures, texture)), [false, true, false, false]);
        ui.chat.clear_lists();
        frame(&mut viewer, &mut ui, 8);
        assert!(!ui.desktop.window(Id::CHAT).unwrap().visible);
        // What the hunter hits for is only on the other tabs.
        ui.chat.lists[1].push(ChatEntry::new(killer_ui::color::CHAT_SYSTEM, "", "You hit for 12 damage."));
        frame(&mut viewer, &mut ui, 8);
        assert!(!ui.desktop.window(Id::CHAT).unwrap().visible);
        ui.chat.lists[1].push(ChatEntry::new(8, "Somebody", "Selling"));
        frame(&mut viewer, &mut ui, 8);
        assert!(ui.desktop.window(Id::CHAT).unwrap().visible);
    }

    /// Every window of the game is open at once, and the mouse and every key go over all of it.
    #[test]
    fn a_viewer_sends_nothing_whatever_they_do() {
        let world = World { me: Some(game::me()), ..Default::default() };
        for size in [(1300, 731), (640, 360), (390, 292)] {
            let mut viewer = Viewer { inventory: true, buffs: true, ..Default::default() };
            let mut ui = watch(&mut viewer, size, 8);
            ui.keys.inventory.items = (0..60).map(|id| killer_ui::inventory::InventoryItemView { object_id: id, item_id: 57, count: 5, ..Default::default() }).collect();
            ui.keys.inventory.update_rows();
            for index in 0..24 {
                ui.shortcut.set(index, killer_ui::shortcut::ShortcutSlot::new(killer_ui::shortcut::SlotKind::Item { object_id: index as i32 }, "icon"));
            }
            let every: Vec<Id> = ui.desktop.windows.iter().map(|window| window.id).collect();
            assert!(every.len() > 60, "{}", every.len());
            ui.take_commands();
            let mut touched = std::collections::BTreeSet::new();
            let screen = ui.desktop.size;
            for (step, y) in (0..screen.1).step_by(9).enumerate() {
                for x in (step as i32 % 9..screen.0).step_by(9) {
                    // The server may open any window for the one who plays, right before the viewer clicks.
                    if (x + y) % 5 == 0 {
                        for window in &mut ui.desktop.windows {
                            window.visible = true;
                        }
                    }
                    touched.extend(ui.window_under(x, y).map(|(id, _, _)| id.0));
                    for button in [0, 0, 2, 1] {
                        viewer.pointer(&mut ui, "down", x, y, button);
                        viewer.pointer(&mut ui, "up", x, y, button);
                    }
                    viewer.pointer(&mut ui, "down", x, y, 0);
                    viewer.pointer(&mut ui, "move", screen.0 - x, screen.1 - y, 0);
                    viewer.pointer(&mut ui, if x % 2 == 0 { "up" } else { "cancel" }, screen.0 - x, screen.1 - y, 0);
                    viewer.wheel(&mut ui, x, y, if x % 2 == 0 { 1. } else { -1. });
                    viewer.pointer(&mut ui, "leave", x, y, 0);
                    viewer.key((x * 7 + y) as u32 % 256);
                    assert!(ui.take_commands().is_empty(), "at {x}, {y}");
                    // Back to where everything was, or all windows soon lie in one corner.
                    viewer = Viewer { inventory: true, buffs: viewer.buffs, ..Default::default() };
                    frame(&mut viewer, &mut ui, 8);
                }
            }
            // A tab puts the sign of its channel into the line, which a viewer neither sees nor can write in.
            assert!(!ui.chat.focused && ["", "#", "@", "%", "$", "+"].contains(&ui.chat.input.text.as_str()) && ui.dialog.is_none());
            assert!(!ui.target_clicked && !ui.status_clicked && ui.take_status_click(&world).is_none() && ui.take_board_command().is_none());
            assert!(ui.shortcut.take_events().iter().all(|event| matches!(event, killer_ui::shortcut::BarEvent::PageChanged(_))));
            for id in WINDOWS.into_iter().filter(|id| size.0 >= 640 && !matches!(*id, Id::PET_STATUS | Id::SUMMONED_STATUS)) {
                assert!(touched.contains(&id.0), "{id:?} was never under the mouse at {size:?}");
            }
            // What the game makes of all this in its next frame.
            ui.sync_windows(&world, None, Instant::now());
            assert!(ui.take_commands().is_empty());
        }
    }

    #[test]
    fn typing_does_nothing_but_open_and_close_the_bag() {
        let mut viewer = Viewer::default();
        let mut ui = watch(&mut viewer, (1300, 731), 8);
        for vk in (0..256).filter(|vk| ![0x09, 0x56].contains(vk)) {
            viewer.key(vk);
            assert!(!viewer.inventory, "{vk:#x}");
        }
        for (vk, open) in [(0x09, true), (0x56, false), (0x56, true), (0x1b, false), (0x1b, false)] {
            viewer.key(vk);
            frame(&mut viewer, &mut ui, 8);
            assert_eq!(ui.desktop.window(Id::INVENTORY).unwrap().visible, open);
        }
    }

    #[test]
    fn the_bag_stays_open_on_the_next_channel_and_in_the_next_world() {
        let mut viewer = Viewer::default();
        let mut ui = watch(&mut viewer, (960, 540), 8);
        let bag = rect(&ui, Id::MENU);
        assert!(!viewer.pointer(&mut ui, "down", bag.x + 30, bag.y + 20, 0));
        viewer.pointer(&mut ui, "up", bag.x + 30, bag.y + 20, 0);
        let mut next = watch(&mut viewer, (960, 540), 3);
        let inventory = rect(&next, Id::INVENTORY);
        assert!(viewer.to_text().is_empty(), "nothing of it is stored");
        let close = killer_ui::inventory::close_button();
        viewer.pointer(&mut next, "down", inventory.x + close.x + 2, inventory.y + close.y + 2, 0);
        frame(&mut viewer, &mut next, 3);
        assert!(!next.desktop.window(Id::INVENTORY).unwrap().visible);
    }

    #[test]
    fn a_moved_window_stays_there_on_every_channel_and_visit() {
        let mut viewer = Viewer::default();
        let mut ui = watch(&mut viewer, (1300, 731), 8);
        let before = visible(&ui);
        drag(&mut viewer, &mut ui, (40, 20), (640, 420));
        let status = rect(&ui, Id::STATUS);
        assert_eq!((status.x, status.y), (600, 400));
        for (id, rect) in before.into_iter().filter(|(id, _)| *id != Id::STATUS) {
            assert_eq!(ui.desktop.window(id).unwrap().rect, rect, "{id:?} moved along");
        }
        assert_eq!(viewer.revision(), 1);
        let mut later = Viewer::from_text(&viewer.to_text());
        assert_eq!(later.to_text(), viewer.to_text());
        assert_eq!(rect(&watch(&mut later, (1300, 731), 8), Id::STATUS), status);
        // Measured from the nearer edges, and a small picture has an arrangement of its own.
        let wider = rect(&watch(&mut later, (1500, 831), 8), Id::STATUS);
        assert_eq!((wider.x, wider.y), (800, 500));
        assert_eq!(rect(&watch(&mut later, (640, 360), 8), Id::STATUS), Rect::new(0, 0, 172, 84));
    }

    #[test]
    fn a_click_that_moves_nothing_pins_nothing() {
        let mut viewer = Viewer::default();
        let mut ui = watch(&mut viewer, (1300, 731), 8);
        viewer.pointer(&mut ui, "down", 40, 20, 0);
        viewer.pointer(&mut ui, "move", 40, 20, 0);
        viewer.pointer(&mut ui, "up", 40, 20, 0);
        assert!(viewer.to_text().is_empty());
    }

    #[test]
    fn windows_get_wider_and_the_chat_higher() {
        let mut viewer = Viewer::default();
        let mut ui = watch(&mut viewer, (1300, 731), 8);
        drag(&mut viewer, &mut ui, (168, 50), (228, 50));
        assert_eq!(rect(&ui, Id::STATUS), Rect::new(0, 0, 232, 84));
        let chat = rect(&ui, Id::CHAT);
        drag(&mut viewer, &mut ui, (chat.x + 5, chat.y + 2), (chat.x + 5, chat.y - 88));
        let higher = rect(&ui, Id::CHAT);
        assert_eq!((higher.y + higher.h, higher.h > chat.h, ui.chat.height), (chat.y + chat.h, true, higher.h));
        let mut later = Viewer::from_text(&viewer.to_text());
        let ui = watch(&mut later, (1300, 731), 8);
        assert_eq!((rect(&ui, Id::STATUS).w, rect(&ui, Id::CHAT)), (232, higher));
    }

    #[test]
    fn the_picture_turns_and_zooms_only_outside_the_windows() {
        for button in [0, 2] {
            let mut viewer = Viewer::default();
            let mut ui = watch(&mut viewer, (1300, 731), 8);
            assert!(viewer.pointer(&mut ui, "down", 650, 400, button));
            assert!(viewer.pointer(&mut ui, "move", 40, 20, button), "also when it passes over a window");
            viewer.pointer(&mut ui, "up", 40, 20, button);
            assert!(!viewer.pointer(&mut ui, "down", 1290, 300, button));
            assert!(!viewer.pointer(&mut ui, "move", 650, 400, button));
            viewer.pointer(&mut ui, "up", 650, 400, button);
        }
        let mut viewer = Viewer::default();
        let mut ui = watch(&mut viewer, (1300, 731), 8);
        assert!(!viewer.wheel(&mut ui, 650, 400, 1.));
        let chat = rect(&ui, Id::CHAT);
        assert!(viewer.wheel(&mut ui, chat.x + 50, chat.y + 50, 1.));
    }

    #[test]
    fn the_chat_and_the_bag_scroll() {
        let mut viewer = Viewer { inventory: true, ..Default::default() };
        let mut ui = watch(&mut viewer, (1300, 731), 8);
        for line in 0..60 {
            ui.chat.ingest(&ChatEntry::new(0, "Somebody", format!("line {line}")));
        }
        ui.keys.inventory.items = (0..60).map(|id| killer_ui::inventory::InventoryItemView { object_id: id, ..Default::default() }).collect();
        ui.keys.inventory.update_rows();
        ui.frame(&World::default(), &[], &[], None, &views(8));
        let (chat, bag) = (rect(&ui, Id::CHAT), rect(&ui, Id::INVENTORY));
        viewer.wheel(&mut ui, chat.x + 50, chat.y + 50, 3.);
        assert_eq!(ui.chat.offset(), 3);
        viewer.pointer(&mut ui, "down", chat.x + killer_ui::chat::TAB_X[2] + 5, chat.y + chat.h - 10, 0);
        viewer.pointer(&mut ui, "up", 0, 0, 0);
        assert_eq!(ui.chat.active_tab, 2);
        viewer.wheel(&mut ui, bag.x + 50, bag.y + 220, -1.);
        assert_eq!(ui.keys.inventory.scroll_row, 1);
        let bar = (bag.x + GRID_RECT.x + 225, bag.y + GRID_RECT.y);
        viewer.pointer(&mut ui, "down", bar.0, bar.1 + 130, 0);
        viewer.pointer(&mut ui, "up", bar.0, bar.1 + 130, 0);
        assert_eq!(ui.keys.inventory.scroll_row, 2);
    }

    #[test]
    fn a_tap_names_the_class_of_a_member_until_the_next_one() {
        let mut viewer = Viewer::default();
        let mut ui = watch(&mut viewer, (390, 292), 8);
        assert_eq!(ui.hovered_member(), None);
        let party = rect(&ui, Id::PARTY_STATUS);
        let cell = ui.party_cache.cell(1, party.w).unwrap();
        for (at, named) in [((party.x + cell.x + 30, party.y + cell.y + 20), Some(1)), ((rect(&ui, Id::STATUS).x + 20, 20), None)] {
            viewer.pointer(&mut ui, "down", at.0, at.1, 0);
            viewer.pointer(&mut ui, "up", at.0, at.1, 0);
            assert_eq!(ui.hovered_member(), named);
        }
    }

    #[test]
    fn a_damaged_store_is_read_as_far_as_it_makes_sense() {
        let viewer = Viewer::from_text("small place 12 left 5 top 7\nsmall place 7 left 1 top 1\nlarge width 12 99999\nhuge chat 3\nlarge chat -4\nsmall place 12\n\u{0}");
        assert_eq!(viewer.to_text(), "small place 12 left 5 top 7\n");
        let ui = watch(&mut Viewer::from_text("large width 12 9000\nlarge chat 9000\nlarge place 44 left 9000 top 9000"), (1300, 731), 8);
        assert_eq!(rect(&ui, Id::STATUS).w, PARTY_MAX_WIDTH);
        assert_eq!(rect(&ui, Id::CHAT).h, MAX_HEIGHT as i32);
    }
}
