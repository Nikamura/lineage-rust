//! The interface for somebody who watches another player's game in the browser. Its windows can be moved, sized, scrolled and
//! read, and the inventory opened. Nothing here reaches the paths that play the game (`GameUi::mouse_down_at`, `release_over`,
//! `key`), so a viewer has no way to send anything: what a window doesn't list below does nothing. A click on somebody only
//! tells the page around the picture who it was (`pick`), and the page changes the channel.

use crate::characters::{Label, label_rects};
use crate::ui2d::{DEFAULT_CHAT_HEIGHT, GameUi};
use killer_ui::abnormal::{CELL, ICONS_PER_ROW, ICONS_X, ROW_STEP};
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
use std::collections::{BTreeMap, HashSet};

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
/// Three rows of effects and one of what the weight and the like do. More than that is rare, and moves the rest.
const EFFECTS: (i32, i32) = (ICONS_X + ICONS_PER_ROW as i32 * CELL, 4 * ROW_STEP + 1);
/// The compass is drawn this wide (`killer_render::radar::viewport`), more than the window it has in the game.
const RADAR_SIZE: (i32, i32) = (128, 102);
const PARTY_BUFFS: i32 = BUFFS_PER_ROW as i32 * BUFF_ICON;

/// How large the interface is drawn in a picture of so many points.
pub fn scale(width: f32, height: f32) -> f32 {
    let scale = (width / ROOMY.0).min(height / ROOMY.1).clamp(SMALLEST, 1.);
    // On a low picture the letters shrink a little more, so that the inventory still fits.
    scale.min((height / INVENTORY_SIZE.1 as f32).max(SMALLEST - 0.1))
}

/// Pixels for a point of the interface, and how many points it has, in a picture of so many pixels.
pub fn fit((w, h): (u32, u32), density: f32) -> (f32, (i32, i32)) {
    let (w, h) = (w as f32, h as f32);
    let scale = density * scale(w / density, h / density);
    // Dividing can end up a hair below the whole number that the scale was made for.
    let points = |pixels: f32| (pixels / scale + 0.01) as i32;
    (scale, (points(w), points(h)))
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
    /// The window moved last comes first. It keeps its place when two of them want the same one.
    places: Vec<(Id, Place)>,
    widths: BTreeMap<u32, i32>,
    chat: Option<i32>,
}

impl Arrangement {
    fn width(&self, id: Id) -> i32 {
        self.widths.get(&id.0).map_or(PARTY_WIDTH, |width| (*width).clamp(PARTY_WIDTH, PARTY_MAX_WIDTH))
    }

    fn put(&mut self, id: Id, place: Place) {
        self.places.retain(|(known, _)| *known != id);
        self.places.insert(0, (id, place));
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
    effects: (i32, i32),
    chat: i32,
    pets: [bool; 2],
    inventory: bool,
    places: Vec<(Id, Place)>,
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

impl Plan {
    fn spot(&self, id: Id) -> Option<Rect> {
        self.spots.iter().find(|(planned, _)| *planned == id).map(|(_, rect)| *rect)
    }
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

/// Who chooses a place first where nothing was moved. The bar comes before what a viewer misses less.
const ORDER: [Id; 11] = [
    Id::INVENTORY, Id::STATUS, Id::TARGET, Id::MENU, Id::PARTY_STATUS, Id::SHORTCUT, Id::ABNORMAL_STATUS, Id::CHAT, Id::RADAR,
    Id::PET_STATUS, Id::SUMMONED_STATUS,
];

/// How bad it is to leave a window out.
fn weight(id: Id) -> i32 {
    match id {
        Id::RADAR => 20,
        Id::ABNORMAL_STATUS | Id::PET_STATUS | Id::SUMMONED_STATUS => 30,
        Id::CHAT => 40,
        Id::SHORTCUT => 50,
        Id::PARTY_STATUS => 60,
        Id::TARGET => 80,
        _ => 100,
    }
}

impl Wish {
    fn wanted(&self, id: Id) -> bool {
        match id {
            Id::PARTY_STATUS => self.party > 0,
            Id::PET_STATUS => self.pets[0],
            Id::SUMMONED_STATUS => self.pets[1],
            Id::INVENTORY => self.inventory,
            _ => true,
        }
    }

    /// The windows that were moved come first and the others go around them.
    fn plan(&self) -> Option<Plan> {
        let mut wish = self.clone();
        if !wish.places.is_empty() {
            // What has no room in this picture doesn't get it by having been moved in a larger one.
            let plain = Wish { places: Vec::new(), ..self.clone() }.best(&ORDER)?;
            wish.places.retain(|(id, _)| plain.spot(*id).is_some());
        }
        let order = |first: &[Id]| {
            let mut order: Vec<Id> = Vec::new();
            for id in first.iter().copied().chain(wish.places.iter().map(|(id, _)| *id)).chain(ORDER) {
                if !order.contains(&id) {
                    order.push(id);
                }
            }
            order
        };
        let plan = wish.best(&order(&[]))?;
        // Whoever opens the inventory sees it, also when the windows they moved are in the way.
        if self.inventory && plan.spot(Id::INVENTORY).is_none() { wish.best(&order(&[Id::INVENTORY])) } else { Some(plan) }
    }

    /// Of plans that leave out equally much the first is taken.
    fn best(&self, order: &[Id]) -> Option<Plan> {
        let bars = [(true, 2), (false, 2), (true, 1), (false, 1)];
        bars.into_iter().flat_map(|(vertical, rows)| (1..=4).map(move |columns| self.plan_with(order, vertical, rows, columns))).min_by_key(|plan| plan.cost)
    }

    fn plan_with(&self, order: &[Id], vertical: bool, rows: i32, columns: usize) -> Plan {
        let mut room = Room { screen: self.screen, taken: Vec::new() };
        let mut plan = Plan { spots: Vec::new(), vertical, rows, columns: None, buffs: false, cost: (2 - rows) * 10 };
        for id in order.iter().copied().filter(|id| self.wanted(*id)) {
            let found = if id == Id::PARTY_STATUS {
                self.party_spot(&mut plan, &room, columns)
            } else {
                self.sizes(id, vertical, rows).into_iter().find_map(|size| room.find(size, self.ideal(id, size, vertical, rows)))
            };
            let Some(rect) = found else {
                plan.cost += weight(id);
                continue;
            };
            room.taken.push(rect);
            let w = if plan.buffs && id == Id::PARTY_STATUS { self.party_width } else { rect.w };
            plan.spots.push((id, Rect { w, ..rect }));
        }
        plan
    }

    /// The sizes a window can have, the best first.
    fn sizes(&self, id: Id, vertical: bool, rows: i32) -> Vec<(i32, i32)> {
        let across = rows * SHORTCUT_SHORT;
        match id {
            Id::STATUS => vec![(self.status, STATUS_SIZE.1)],
            Id::TARGET => vec![self.target],
            Id::MENU => vec![BAG_SIZE],
            Id::SHORTCUT => vec![if vertical { (across, SHORTCUT_LONG) } else { (SHORTCUT_LONG, across) }],
            // Room for all rows of effects, so that nothing jumps when one ends.
            Id::ABNORMAL_STATUS if !self.moved(id) => vec![(EFFECTS.0, EFFECTS.1.max(self.effects.1)), (EFFECTS.0, self.effects.1)],
            Id::ABNORMAL_STATUS => vec![self.effects],
            Id::CHAT => vec![(CHAT_WIDTH, self.chat), (CHAT_WIDTH, MIN_HEIGHT as i32)],
            Id::RADAR => vec![RADAR_SIZE],
            Id::PET_STATUS | Id::SUMMONED_STATUS => vec![PET_STATUS_SIZE],
            Id::INVENTORY => vec![INVENTORY_SIZE],
            _ => Vec::new(),
        }
    }

    fn moved(&self, id: Id) -> bool {
        self.places.iter().any(|(moved, _)| *moved == id)
    }

    /// Where a window should be: where it was moved to, or its own place.
    fn ideal(&self, id: Id, size: (i32, i32), vertical: bool, rows: i32) -> (i32, i32) {
        if let Some((_, place)) = self.places.iter().find(|(moved, _)| *moved == id) {
            let rect = place.rect(size, self.screen);
            return (rect.x, rect.y);
        }
        let (w, h) = self.screen;
        // What the bar takes at the right edge or at the bottom.
        let across = rows * SHORTCUT_SHORT;
        let (right, bottom) = if vertical { (across, 0) } else { (0, across) };
        let corner = w - right - RADAR_SIZE.0;
        match id {
            Id::INVENTORY => (w - right - size.0, h - bottom - size.1),
            Id::TARGET => (((w - size.0) / 2).max(self.status + EFFECTS.0), 0),
            Id::MENU => (corner - BAG_SIZE.0, 0),
            Id::PARTY_STATUS => (0, STATUS_SIZE.1),
            Id::SHORTCUT if vertical => (w - size.0, (h - size.1) / 2),
            Id::SHORTCUT => ((w - size.0) / 2, h - size.1),
            Id::ABNORMAL_STATUS => (self.status, 0),
            Id::CHAT => (0, h),
            Id::RADAR => (corner, 0),
            Id::PET_STATUS | Id::SUMMONED_STATUS => (self.status, EFFECTS.1),
            _ => (0, 0),
        }
    }

    fn party_spot(&self, plan: &mut Plan, room: &Room, columns: usize) -> Option<Rect> {
        plan.cost += (columns as i32 - 1) * 5;
        let ideal = |size| self.ideal(Id::PARTY_STATUS, size, plan.vertical, plan.rows);
        if columns > 1 {
            let columns = Columns { rows: self.party.div_ceil(columns), width: 100 };
            let size = columns.size(self.party);
            let found = room.find(size, ideal(size));
            plan.columns = found.map(|_| columns);
            return found;
        }
        let height = self.party as i32 * CELL_STEP;
        if self.buffs {
            let (x, y) = ideal((self.party_width, height));
            let y = if self.moved(Id::PARTY_STATUS) { y } else { EFFECTS.1 };
            if let Some(rect) = room.find((self.party_width + PARTY_BUFFS, height), (x, y)) {
                plan.buffs = true;
                return Some(rect);
            }
        }
        [self.party_width, PARTY_WIDTH].into_iter().map(|width| (width, height)).find_map(|size| room.find(size, ideal(size)))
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
    /// Somebody of the party (`held`). Moving further makes it a drag of the window.
    Member,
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
    /// The tab of the chat they picked. Until then it follows what there is to read.
    tab: Option<usize>,
    press: Press,
    held: Option<(String, (i32, i32))>,
    /// Whom the page can switch to. Nobody else can be clicked.
    channels: HashSet<String>,
    picked: Option<String>,
    /// A mouse rests on the picture. Where a finger was last, nothing lights up.
    pub hovers: bool,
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
                        let place = Place { right: right == "right", x, bottom: bottom == "bottom", y };
                        if !arrangement.places.iter().any(|(known, _)| known.0 == id) {
                            arrangement.places.push((Id(id), place));
                        }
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
            for (Id(id), place) in &arrangement.places {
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

    /// Puts the windows where `to_text` said. Whom the page can switch to has nothing to do with that and stays.
    pub fn restore(&mut self, text: &str) {
        *self = Viewer { channels: std::mem::take(&mut self.channels), ..Viewer::from_text(text) };
    }

    /// Goes up when there is something new to store.
    pub fn revision(&self) -> u32 {
        self.revision
    }

    pub fn set_channels(&mut self, names: Vec<String>) {
        self.channels = names.into_iter().collect();
    }

    pub fn has_channel(&self, name: &str) -> bool {
        self.channels.contains(name)
    }

    pub fn knows_channels(&self) -> bool {
        !self.channels.is_empty()
    }

    /// The viewer clicked somebody.
    pub fn pick(&mut self, ui: &mut GameUi, name: String) {
        if self.has_channel(&name) {
            self.picked = Some(name);
            // The next party has somebody else in this place, and a finger that is gone points at nobody.
            ui.pointer_left();
        }
    }

    pub fn take_picked(&mut self) -> Option<String> {
        self.picked.take()
    }

    /// The member of the party here, if the viewer can switch to them.
    fn member_at(&self, ui: &GameUi, x: i32, y: i32) -> Option<usize> {
        let (_, lx, ly) = Self::under(ui, x, y).filter(|(id, _, _)| *id == Id::PARTY_STATUS)?;
        let Some(PartyHit::Member(index)) = ui.party_cache.hit(lx, ly, ui.desktop.window(Id::PARTY_STATUS)?.rect.w) else { return None };
        ui.party_cache.members.get(index).filter(|member| self.has_channel(&member.name)).map(|_| index)
    }

    /// The same, right under the mouse.
    pub fn pointed_member(&self, ui: &GameUi) -> Option<usize> {
        ui.hovered_member().filter(|_| matches!(self.press, Press::None | Press::Member))?;
        self.member_at(ui, ui.cursor.0, ui.cursor.1)
    }

    /// The window of the target says who it is. The same name over a head right behind it can't be read, nor can that one.
    pub fn uncover_target(ui: &GameUi, labels: &mut [Label], target: Option<i32>) {
        let Some(window) = ui.desktop.window(Id::TARGET).filter(|window| window.visible).map(|window| window.rect) else { return };
        for label in labels.iter_mut().filter(|label| Some(label.object_id) == target) {
            let beside = if label.mark.is_some() { crate::characters::TARGET_MARK_WIDTH } else { 0 };
            let Some(&(x, y, w, h)) = label_rects(label, &ui.large).first() else { continue };
            if overlap(Rect::new(x - beside, y, w + 2 * beside, h), window) {
                label.name_visible = false;
                label.mark = None;
                label.relation_icons = Default::default();
                label.broadcast_icon = None;
            }
        }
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
        ui.member_lit = self.pointed_member(ui).filter(|_| self.hovers || self.press == Press::Member);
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
            effects: effects.map_or((EFFECTS.0, ROW_STEP + 1), |rect| (rect.w, rect.h)),
            chat: arrangement.chat.unwrap_or(DEFAULT_CHAT_HEIGHT).clamp(MIN_HEIGHT as i32, MAX_HEIGHT as i32),
            pets,
            inventory: self.inventory,
            places: arrangement.places,
        };
        if self.planned.as_ref().is_none_or(|(planned, _)| *planned != wish) {
            self.planned = wish.plan().map(|plan| (wish.clone(), plan));
        }
        let Some((_, plan)) = &self.planned else { return };
        ui.shortcut.vertical = plan.vertical;
        ui.shortcut.extra_rows = plan.rows as usize - 1;
        ui.party_cache.columns = plan.columns;
        ui.party_cache.no_buffs = plan.columns.is_some() || self.buffs && !plan.buffs;
        let silent = ui.chat.is_silent();
        // Nobody is taken away from the lines they scrolled back to.
        let follow = || ui.chat.liveliest_tab().filter(|_| ui.chat.offset() == 0);
        if let Some(tab) = self.tab.or_else(follow).filter(|tab| *tab != ui.chat.active_tab) {
            ui.chat.select_tab(tab);
        }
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
            let Some(rect) = plan.spot(id).filter(|_| wanted) else {
                window.visible = false;
                continue;
            };
            window.visible = true;
            let size = effects.filter(|_| id == Id::ABNORMAL_STATUS).map_or((rect.w, rect.h), |rect| (rect.w, rect.h));
            window.rect = Rect::new(rect.x, rect.y, size.0, size.1);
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

    /// Whether a window is in front of the picture here. The buffs of the party hang out of theirs.
    pub fn covers(ui: &GameUi, x: i32, y: i32) -> bool {
        Self::under(ui, x, y).is_some()
            || ui.party_buffs_shown
                && !ui.party_cache.no_buffs
                && ui
                    .desktop
                    .window(Id::PARTY_STATUS)
                    .is_some_and(|window| window.visible && ui.party_cache.buff_at(x - window.rect.x, y - window.rect.y, window.rect.w))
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
            "up" => {
                if let Some((name, _)) = self.held.take()
                    && self.member_at(ui, x, y).is_some_and(|index| ui.party_cache.members[index].name == name)
                {
                    self.pick(ui, name);
                }
                self.release(ui);
            }
            "cancel" => self.release(ui),
            "leave" => {
                ui.pointer_left();
                ui.keys.hover(None, &ui.shortcut);
            }
            _ => {}
        }
        matches!(self.press, Press::None | Press::Picture)
    }

    fn moved(&mut self, ui: &mut GameUi, x: i32, y: i32) {
        if self.press == Press::Member && let Some((_, from)) = &self.held {
            let from = *from;
            let far = crate::input::CLICK_DRAG_THRESHOLD_PX as i32;
            if (x - from.0).pow(2) + (y - from.1).pow(2) <= far.pow(2) {
                return;
            }
            self.held = None;
            self.press = if ui.desktop.begin_drag(from.0, from.1) { Press::Move(Id::PARTY_STATUS) } else { Press::Window };
        }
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
            Press::None | Press::Picture | Press::Member | Press::Window => {}
        }
    }

    /// The window stays where it is now.
    fn keep(&mut self, ui: &GameUi, id: Id) {
        let screen = ui.desktop.size;
        let Some(window) = ui.desktop.window(id) else { return };
        let place = Place::of(window.rect, screen);
        self.arrangement(screen).put(id, place);
    }

    fn pressed(&mut self, ui: &mut GameUi, x: i32, y: i32, button: i32) -> Press {
        // A finger points at something, or at nothing any more, only by pressing.
        ui.mouse_move(x, y);
        let Some((id, lx, ly)) = Self::under(ui, x, y) else {
            return if Self::covers(ui, x, y) { Press::Window } else { Press::Picture };
        };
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
                    self.tab = Some(tab);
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
        if let Some(index) = self.member_at(ui, x, y) {
            self.held = Some((ui.party_cache.members[index].name.clone(), (x, y)));
            return Press::Member;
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
        self.held = None;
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
        for width in (280..=2000).step_by(40) {
            for (across, down) in shapes {
                for party in [0, 1, 5, 8] {
                    for options in 0..4 {
                        let mut viewer = Viewer { inventory: options & 1 != 0, buffs: options & 2 != 0, ..Default::default() };
                        let ui = watch(&mut viewer, (width, width * down / across), party);
                        apart(&ui, party, &format!("{width} {across}:{down} party {party} options {options}"));
                    }
                }
            }
        }
    }

    /// Every window lies in the picture, and none on another.
    fn apart(ui: &GameUi, party: i32, what: &str) {
        let screen = ui.desktop.size;
        let mut shown = visible(ui);
        if ui.party_buffs_shown && !ui.party_cache.no_buffs && party > 0 && ui.desktop.window(Id::PARTY_STATUS).unwrap().visible {
            let party = rect(ui, Id::PARTY_STATUS);
            shown.push((Id(0), Rect::new(party.x + party.w, party.y, PARTY_BUFFS, party.h)));
        }
        for (index, (id, rect)) in shown.iter().enumerate() {
            assert!(rect.x >= 0 && rect.y >= 0 && rect.x + rect.w <= screen.0 && rect.y + rect.h <= screen.1, "{id:?} {rect:?} in {screen:?}, {what}");
            for (other, there) in &shown[index + 1..] {
                assert!(!overlap(*rect, *there), "{id:?} {rect:?} and {other:?} {there:?} in {screen:?}, {what}");
            }
        }
    }

    #[test]
    fn moved_windows_cover_nothing_either() {
        let sizes = [(1300, 731), (960, 540), (640, 360), (1920, 1080), (800, 600), (390, 292), (1000, 563), (640, 360), (1300, 731)];
        let mut seed = 7u32;
        let mut random = |below: i32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) as i32 % below
        };
        for round in 0..40 {
            let mut viewer = Viewer { buffs: round % 3 == 0, ..Default::default() };
            for (step, size) in sizes.into_iter().enumerate() {
                let mut ui = watch(&mut viewer, size, 8);
                for _ in 0..3 {
                    let shown: Vec<(Id, Rect)> = visible(&ui).into_iter().filter(|(id, _)| *id != Id::SHORTCUT).collect();
                    let (id, window) = shown[random(shown.len() as i32) as usize];
                    // The middle of a window is no button. The inventory has its slots there, which can be dragged by as well.
                    let from = (window.x + window.w / 2, window.y + window.h / 2);
                    let to = (random(ui.desktop.size.0), random(ui.desktop.size.1));
                    viewer.pointer(&mut ui, "down", from.0, from.1, 0);
                    viewer.pointer(&mut ui, "move", to.0, to.1, 0);
                    frame(&mut viewer, &mut ui, 8);
                    apart(&ui, 8, &format!("while {id:?} is moved"));
                    viewer.pointer(&mut ui, "up", to.0, to.1, 0);
                    viewer.inventory = !viewer.inventory;
                    frame(&mut viewer, &mut ui, 8);
                    apart(&ui, 8, &format!("round {round} step {step}, inventory {}", viewer.inventory));
                    assert_eq!(ui.desktop.window(Id::INVENTORY).unwrap().visible, viewer.inventory, "{size:?}");
                }
            }
        }
    }

    #[test]
    fn the_others_go_around_a_moved_window_and_come_back() {
        let mut viewer = Viewer::default();
        let mut ui = watch(&mut viewer, (1300, 731), 8);
        viewer.inventory = true;
        frame(&mut viewer, &mut ui, 8);
        let before = rect(&ui, Id::INVENTORY);
        viewer.inventory = false;
        // To where the inventory opens.
        drag(&mut viewer, &mut ui, (40, 20), (before.x + 60, before.y + 60));
        let status = rect(&ui, Id::STATUS);
        assert_eq!((status.x, status.y), (before.x + 20, before.y + 40));
        viewer.inventory = true;
        frame(&mut viewer, &mut ui, 8);
        assert_eq!(rect(&ui, Id::STATUS), status);
        assert!(!overlap(rect(&ui, Id::INVENTORY), status));
        viewer.inventory = false;
        frame(&mut viewer, &mut ui, 8);
        assert_eq!(rect(&ui, Id::STATUS), status);
    }

    #[test]
    fn of_two_that_meet_in_a_smaller_picture_the_one_moved_last_stays() {
        let mut viewer = Viewer::default();
        viewer.small.places = vec![(Id::STATUS, Place { right: false, x: 300, bottom: false, y: 200 }), (Id::TARGET, Place { right: true, x: 300, bottom: true, y: 200 })];
        let stored = viewer.to_text();
        let ui = watch(&mut viewer, (640, 360), 0);
        let status = rect(&ui, Id::STATUS);
        assert_eq!((status.x, status.y), (300, 200));
        assert!(!overlap(status, rect(&ui, Id::TARGET)));
        assert_eq!(viewer.to_text(), stored);
        assert_eq!(Viewer::from_text(&stored).small, viewer.small, "also after a reload");
        let ui = watch(&mut viewer, (990, 990), 0);
        let target = rect(&ui, Id::TARGET);
        assert_eq!((ui.desktop.size.0 - target.x - target.w, ui.desktop.size.1 - target.y - target.h), (300, 200), "back where it was put");
    }

    #[test]
    fn having_been_moved_makes_no_room_on_a_phone() {
        let mut viewer = Viewer::default();
        viewer.small.places = vec![(Id::CHAT, Place { right: false, x: 100, bottom: false, y: 100 })];
        assert_eq!(rect(&watch(&mut viewer, (640, 360), 8), Id::CHAT).x, 100);
        let ui = watch(&mut viewer, (390, 292), 8);
        assert!(!ui.desktop.window(Id::CHAT).unwrap().visible);
        for id in [Id::STATUS, Id::TARGET, Id::MENU, Id::PARTY_STATUS, Id::SHORTCUT] {
            rect(&ui, id);
        }
    }

    #[test]
    fn a_tap_on_the_empty_picture_points_at_nothing() {
        let mut viewer = Viewer { inventory: true, ..Default::default() };
        let mut ui = watch(&mut viewer, (1300, 731), 8);
        ui.keys.inventory.items = vec![killer_ui::inventory::InventoryItemView { object_id: 1, item_id: 57, name: "Adena".into(), count: 5, ..Default::default() }];
        ui.keys.inventory.update_rows();
        let (party, bag) = (rect(&ui, Id::PARTY_STATUS), rect(&ui, Id::INVENTORY));
        let mut tap = |ui: &mut GameUi, x: i32, y: i32| {
            viewer.pointer(ui, "down", x, y, 0);
            viewer.pointer(ui, "up", x, y, 0);
        };
        tap(&mut ui, party.x + 40, party.y + 20);
        assert_eq!(ui.hovered_member(), Some(0));
        tap(&mut ui, 650, 300);
        assert_eq!(ui.hovered_member(), None);
        tap(&mut ui, bag.x + GRID_RECT.x + 10, bag.y + GRID_RECT.y + 10);
        assert!(ui.keys.tooltip.is_some());
        tap(&mut ui, 650, 300);
        assert!(ui.keys.tooltip.is_none());
    }

    fn channels(viewer: &mut Viewer, ids: impl IntoIterator<Item = i32>) {
        viewer.set_channels(ids.into_iter().map(|id| format!("Member{id}")).collect());
    }

    #[test]
    fn a_click_on_somebody_of_the_party_picks_them_at_every_size() {
        for size in [(1300, 731), (640, 360), (390, 292)] {
            let mut viewer = Viewer::default();
            let mut ui = watch(&mut viewer, size, 8);
            channels(&mut viewer, [1, 2, 3, 5, 6, 7, 8]);
            let party = rect(&ui, Id::PARTY_STATUS);
            for index in 0..8 {
                let cell = ui.party_cache.cell(index, party.w).unwrap();
                let (x, y) = (party.x + cell.x + cell.w / 2, party.y + cell.y + cell.h / 2);
                viewer.pointer(&mut ui, "move", x, y, 0);
                let known = index != 3;
                assert_eq!(viewer.pointed_member(&ui), known.then_some(index), "{size:?}");
                viewer.pointer(&mut ui, "down", x, y, 0);
                viewer.pointer(&mut ui, "move", x + 2, y - 2, 0);
                assert_eq!(viewer.take_picked(), None, "not before the button is up");
                viewer.pointer(&mut ui, "up", x + 2, y - 2, 0);
                assert_eq!(viewer.take_picked(), known.then(|| format!("Member{}", index + 1)));
                assert_eq!(viewer.take_picked(), None);
                assert_eq!(viewer.pointed_member(&ui), None, "somebody else stands there in the next party");
                frame(&mut viewer, &mut ui, 8);
                assert_eq!(rect(&ui, Id::PARTY_STATUS), party);
            }
            assert!(viewer.to_text().is_empty(), "a click moves no window");
        }
    }

    #[test]
    fn nothing_is_clicked_through_the_buffs_of_the_party_or_a_window() {
        let mut viewer = Viewer::default();
        let mut ui = watch(&mut viewer, (1300, 731), 8);
        let party = rect(&ui, Id::PARTY_STATUS);
        let cell = ui.party_cache.cell(1, party.w).unwrap();
        let (left, top) = killer_ui::party::buff_icon_pos(0, cell.w).unwrap();
        let (x, y) = (party.x + cell.x + left + 4, party.y + cell.y + top + 4);
        assert!(x >= party.x + party.w, "it hangs out of the window");
        assert!(!Viewer::covers(&ui, x, y) && viewer.pointer(&mut ui, "down", x, y, 0), "no buffs are shown");
        viewer.pointer(&mut ui, "up", x, y, 0);
        viewer.buffs = true;
        frame(&mut viewer, &mut ui, 8);
        let y = y + rect(&ui, Id::PARTY_STATUS).y - party.y;
        assert!(Viewer::covers(&ui, x, y));
        assert!(!viewer.pointer(&mut ui, "down", x, y, 0));
        viewer.pointer(&mut ui, "up", x, y, 0);
        assert!(!Viewer::covers(&ui, x + 40, y), "one buff is no more than one icon");
        for id in [Id::CHAT, Id::PARTY_STATUS, Id::STATUS] {
            let window = rect(&ui, id);
            assert!(Viewer::covers(&ui, window.x + window.w / 2, window.y + window.h / 2), "{id:?}");
        }
        assert!(!Viewer::covers(&ui, 650, 300));
    }

    #[test]
    fn restoring_the_layout_keeps_whom_the_page_can_switch_to() {
        let text = "large chat 200\n";
        let mut viewer = Viewer::default();
        channels(&mut viewer, [1]);
        viewer.restore(text);
        assert!(viewer.has_channel("Member1"));
        assert_eq!(viewer.to_text(), Viewer::from_text(text).to_text());
    }

    #[test]
    fn a_drag_of_the_party_picks_nobody() {
        let mut viewer = Viewer::default();
        let mut ui = watch(&mut viewer, (1300, 731), 8);
        channels(&mut viewer, 1..=8);
        let party = rect(&ui, Id::PARTY_STATUS);
        drag(&mut viewer, &mut ui, (party.x + 60, party.y + 60), (party.x + 460, party.y + 160));
        assert_eq!(rect(&ui, Id::PARTY_STATUS).x, party.x + 400);
        assert_eq!(viewer.take_picked(), None);
        // Also when it ends where it began.
        let party = rect(&ui, Id::PARTY_STATUS);
        let at = (party.x + 60, party.y + 60);
        for (kind, x) in [("down", at.0), ("move", at.0 + 30), ("move", at.0), ("up", at.0)] {
            viewer.pointer(&mut ui, kind, x, at.1, 0);
        }
        // Another button, a broken off touch and somebody else in the row by the time the button is up.
        for (kind, button) in [("down", 2), ("up", 2), ("down", 0), ("cancel", 0), ("up", 0)] {
            viewer.pointer(&mut ui, kind, at.0, at.1, button);
        }
        viewer.pointer(&mut ui, "down", at.0, at.1, 0);
        ui.party_cache.members.remove(0);
        viewer.pointer(&mut ui, "up", at.0, at.1, 0);
        viewer.pointer(&mut ui, "down", at.0, at.1, 0);
        ui.party_cache.members.clear();
        viewer.pointer(&mut ui, "up", at.0, at.1, 0);
        assert_eq!(viewer.take_picked(), None);
    }

    #[test]
    fn nobody_is_picked_who_has_no_channel_by_the_time_of_the_click() {
        let mut viewer = Viewer::default();
        let mut ui = watch(&mut viewer, (1300, 731), 8);
        let party = rect(&ui, Id::PARTY_STATUS);
        let at = (party.x + 60, party.y + 20);
        channels(&mut viewer, [1]);
        viewer.pointer(&mut ui, "down", at.0, at.1, 0);
        channels(&mut viewer, []);
        viewer.pointer(&mut ui, "up", at.0, at.1, 0);
        viewer.pick(&mut ui, "Member1".into());
        assert_eq!(viewer.take_picked(), None);
    }

    #[test]
    fn the_name_of_the_target_leaves_the_place_behind_its_window() {
        let mut viewer = Viewer::default();
        let ui = watch(&mut viewer, (1300, 731), 8);
        let window = rect(&ui, Id::TARGET);
        let label = |object_id, y: i32| Label {
            object_id, name: "Beast Lord Behemoth".into(), title: "Raid Boss".into(), store_sign: None, speech: None, modern_text_size: None, name_visible: true,
            name_color: [255; 3], title_color: [255; 3], screen: [(window.x + window.w / 2) as f32, y as f32], depth: 0., clan_crest: None, ally_crest: None,
            mark: Some(crate::characters::TargetMark::Target), relation_icons: Default::default(), broadcast_icon: None, flag: None, by: None,
        };
        let shown = |target| {
            let mut labels = [label(7, window.y + 30), label(7, window.y + window.h + 60), label(8, window.y + 30)];
            Viewer::uncover_target(&ui, &mut labels, target);
            labels.map(|label| label.name_visible && label.mark.is_some())
        };
        assert_eq!(shown(Some(7)), [false, true, true], "only the target, and only behind the window");
        assert_eq!(shown(None), [true; 3]);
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
                assert!(!ui.desktop.window(Id::CHAT).unwrap().visible, "no room");
            }
        }
    }

    #[test]
    fn the_inventory_opens_in_every_small_picture_at_every_density() {
        assert_eq!(fit((720, 534), 2.).1.1, 401);
        for density in [1., 1.1, 1.25, 1.5, 1.75, 2., 2.625, 3., 3.5] {
            for width in (320..=700).step_by(20) {
                for height in 241..=420 {
                    let pixels = |points: i32| (points as f32 * density).round() as u32;
                    let (_, size) = fit((pixels(width), pixels(height)), density);
                    assert!(size.1 >= INVENTORY_SIZE.1, "{width}x{height} at {density}: {size:?}");
                    if height % 30 == 0 || (width, height) == (360, 267) {
                        let mut viewer = Viewer { inventory: true, ..Default::default() };
                        let mut ui = game::game_ui(size);
                        frame(&mut viewer, &mut ui, 8);
                        rect(&ui, Id::INVENTORY);
                    }
                }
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
    }

    fn hit() -> ChatEntry {
        ChatEntry::new(killer_ui::color::CHAT_SYSTEM, "", "You hit for 12 damage.")
    }

    /// The game's own filter keeps messages of the system from the first tab. Nobody has said anything yet.
    fn alone(viewer: &mut Viewer, size: (i32, i32)) -> GameUi {
        let mut ui = watch(viewer, size, 0);
        let ini = include_str!("../../../crates/killer-ui/tests/fixtures/chatfilter.ini").replace("system=False", "system=True").replacen("system=True", "system=False", 1);
        ui.chat.filter = killer_ui::ini::ChatFilter::from_ini(&killer_ui::ini::parse_ini(&ini));
        ui.chat.clear_lists();
        frame(viewer, &mut ui, 0);
        ui
    }

    fn click_tab(viewer: &mut Viewer, ui: &mut GameUi, tab: usize) {
        let chat = rect(ui, Id::CHAT);
        let at = (chat.x + killer_ui::chat::TAB_X[tab] + 5, chat.y + chat.h - 10);
        viewer.pointer(ui, "down", at.0, at.1, 0);
        viewer.pointer(ui, "up", at.0, at.1, 0);
        frame(viewer, ui, 0);
    }

    #[test]
    fn the_log_of_somebody_who_hunts_alone_is_open_until_somebody_speaks() {
        for size in [(1300, 731), (640, 360)] {
            let mut viewer = Viewer::default();
            let mut ui = alone(&mut viewer, size);
            assert!(!ui.desktop.window(Id::CHAT).unwrap().visible);
            ui.chat.ingest(&ChatEntry::new(10, "", "The server restarts tonight."));
            ui.chat.ingest(&hit());
            frame(&mut viewer, &mut ui, 0);
            rect(&ui, Id::CHAT);
            assert_eq!((ui.chat.active_tab, ui.chat.active_list().len()), (1, 2), "the first tab with messages of the system");
            ui.chat.ingest(&ChatEntry::new(0, "Somebody", "Hello"));
            frame(&mut viewer, &mut ui, 0);
            assert_eq!(ui.chat.active_tab, 0);
        }
    }

    #[test]
    fn a_picked_tab_stays_open_whoever_speaks_and_on_the_next_channel() {
        let mut viewer = Viewer::default();
        let mut ui = watch(&mut viewer, (1300, 731), 0);
        click_tab(&mut viewer, &mut ui, 2);
        ui.chat.ingest(&hit());
        ui.chat.ingest(&ChatEntry::new(0, "Somebody", "Hello"));
        frame(&mut viewer, &mut ui, 0);
        assert_eq!(ui.chat.active_tab, 2);
        assert_eq!(watch(&mut viewer, (1300, 731), 0).chat.active_tab, 2);
        // Also the one that was open already.
        let mut viewer = Viewer::default();
        let mut ui = alone(&mut viewer, (1300, 731));
        ui.chat.ingest(&hit());
        frame(&mut viewer, &mut ui, 0);
        click_tab(&mut viewer, &mut ui, 1);
        ui.chat.ingest(&ChatEntry::new(0, "Somebody", "Hello"));
        frame(&mut viewer, &mut ui, 0);
        assert_eq!(ui.chat.active_tab, 1);
    }

    #[test]
    fn nobody_who_reads_back_in_the_log_is_taken_elsewhere() {
        let mut viewer = Viewer::default();
        let mut ui = alone(&mut viewer, (1300, 731));
        (0..60).for_each(|_| ui.chat.ingest(&hit()));
        frame(&mut viewer, &mut ui, 0);
        ui.frame(&World::default(), &[], &[], None, &views(0));
        let chat = rect(&ui, Id::CHAT);
        viewer.wheel(&mut ui, chat.x + 50, chat.y + 50, 3.);
        ui.chat.ingest(&ChatEntry::new(0, "Somebody", "Hello"));
        frame(&mut viewer, &mut ui, 0);
        assert_eq!(ui.chat.active_tab, 1);
        viewer.wheel(&mut ui, chat.x + 50, chat.y + 50, -9.);
        frame(&mut viewer, &mut ui, 0);
        assert_eq!(ui.chat.active_tab, 0);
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

    /// When the camera flies to the next character the interface isn't made anew.
    #[test]
    fn the_next_character_finds_every_window_as_it_is_and_nothing_of_the_last_one() {
        let player = |id: i32, name: &str| {
            let mut world = World { me: Some(killer_world::world::Entity { name: name.into(), ..game::me() }), ..Default::default() };
            world.inventory.items = (0..150).map(|item| l2_net::game::packets::InventoryItem { object_id: id + item, item_id: 57 + item, count: 1, ..Default::default() }).collect();
            world
        };
        let (first, second) = (player(1000, "First"), player(5000, "Second"));
        let mut viewer = Viewer::default();
        let mut ui = watch(&mut viewer, (1300, 731), 8);
        ui.sync_windows(&first, None, Instant::now());
        drag(&mut viewer, &mut ui, (40, 20), (640, 420));
        viewer.key(0x56);
        frame(&mut viewer, &mut ui, 8);
        let bag = rect(&ui, Id::INVENTORY);
        viewer.wheel(&mut ui, bag.x + GRID_RECT.x + 20, bag.y + GRID_RECT.y + 20, -3.);
        click_tab(&mut viewer, &mut ui, 2);
        ui.shortcut.set_page(3);
        ui.toggle_target_info();
        frame(&mut viewer, &mut ui, 8);
        // One of the windows is on its way when the exchange comes.
        let status = rect(&ui, Id::STATUS);
        viewer.pointer(&mut ui, "down", status.x + 40, status.y + 20, 0);
        let state = |ui: &GameUi| (visible(ui), ui.keys.inventory.scroll_row, ui.chat.active_tab, ui.shortcut.page, ui.target_expanded);
        let before = state(&ui);
        assert!(before.1 > 0 && before.2 == 2 && before.3 == 3 && before.4);
        ui.next_character();
        assert!(ui.chat.is_silent() && ui.keys.inventory.items.is_empty() && ui.take_commands().is_empty());
        // The new feed brings its own past.
        ui.chat.ingest(&ChatEntry::new(0, "Somebody", "Hello"));
        ui.sync_windows(&second, None, Instant::now());
        frame(&mut viewer, &mut ui, 8);
        assert_eq!(state(&ui), before);
        assert!(ui.keys.inventory.items.len() == 150 && ui.keys.inventory.items.iter().all(|item| item.object_id >= 5000));
        viewer.pointer(&mut ui, "move", status.x + 60, status.y + 30, 0);
        frame(&mut viewer, &mut ui, 8);
        assert_eq!((rect(&ui, Id::STATUS).x, rect(&ui, Id::STATUS).y), (status.x + 20, status.y + 10), "still in the hand");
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
