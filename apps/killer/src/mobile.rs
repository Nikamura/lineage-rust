//! Shared touch layer. Geometry uses device-independent points, independent of the
//! resolution used for 3D rendering and of the original client's bitmap windows.
use crate::{joystick::Joystick, lobby::LobbyScreen, touch_hud::Button, ui2d::GameUi};
use egui::{Align2, Color32 as Color, Context, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2};
use killer_platform::time::{Duration, Instant};
use killer_ui::{
    draw::DrawList,
    keys::{Effect, Hooked, MainTab},
    lobby_login::{Field, LoginScreen},
    shortcut::SLOTS,
    target::{TargetKind, TargetView},
    window::WindowId as Id,
};
use killer_world::World;
use winit::{
    event::{Touch, TouchPhase},
    window::Window,
};

const INK: Color = Color::from_rgba_premultiplied(11, 19, 26, 235);
const GOLD: Color = Color::from_rgb(229, 198, 139);
const IVORY: Color = Color::from_rgb(253, 244, 215);
const EDGE: Color = Color::from_rgb(149, 123, 80);
const CELL: f32 = 44.;
const PAGE_WIDTH: f32 = CELL * (SLOTS + 2) as f32;
const STICK_REACH: f32 = 70.;
// The touch button can acquire ranged targets without changing macro or attack ranges.
const TOUCH_TARGET_RANGE: f32 = 900.;
const ON: Color = Color::from_rgb(112, 242, 174);
const SHOT_HOLD: Duration = Duration::from_millis(450);
const GAP: f32 = 8.;

#[repr(C)]
#[derive(Default)]
struct WindowInsets {
    side: f32,
    top: f32,
    bottom: f32,
    right_clear: i32,
}

#[derive(Clone, Copy)]
pub struct Layout {
    pub safe: Rect,
    pub density: f32,
    right_clear: bool,
}

impl Layout {
    /// CSS safe-area insets and physical backing size share one transform
    /// with the pointer coordinates passed to the renderer.
    pub fn browser(size: (u32, u32), dpr: f32, insets: [f32; 4]) -> Self {
        let [left, top, right, bottom] = insets.map(|n| n.max(0.) * dpr);
        let (width, height) = (size.0 as f32, size.1 as f32);
        let min_width = if height > width { 320. } else { 568. };
        let density =
            dpr.min(((width - left - right) / min_width).max(0.1)).min(((height - top - bottom) / 320.).max(0.1));
        Self {
            density,
            right_clear: false,
            safe: Rect::from_min_max(pos2(left, top) / density, pos2(width - right, height - bottom) / density),
        }
    }

    pub fn from_window(window: &Window) -> Self {
        let density = window.scale_factor() as f32;
        let full = window.outer_size().to_logical::<f32>(density as f64);
        #[cfg(target_os = "ios")]
        let insets = {
            unsafe extern "C" {
                fn killer_window_insets() -> WindowInsets;
            }
            // SAFETY: Layout is constructed on the UIKit event thread.
            unsafe { killer_window_insets() }
        };
        #[cfg(not(target_os = "ios"))]
        let insets = WindowInsets::default();
        Self::from_surface(full.width, full.height, density, insets)
    }

    fn from_surface(width: f32, height: f32, density: f32, insets: WindowInsets) -> Self {
        // A landscape scene can still report portrait insets (62 above and
        // 34 below on a 17 Pro). The cutout belongs on the short edge.
        let portrait_insets = width > height && insets.side == 0. && insets.top > 0.;
        let side = if portrait_insets { insets.top } else { insets.side };
        // Reserve at most the landscape home indicator on a full-screen phone.
        let bottom = if width > height { insets.bottom.min(21.) } else { insets.bottom };
        Self {
            right_clear: insets.right_clear != 0,
            safe: Rect::from_min_max(
                pos2(side, if height > width { insets.top } else { 0. }),
                pos2(width - side, height - bottom),
            ),
            density,
        }
    }

    pub fn scale(self, ui: Option<&GameUi>, lobby: Option<LobbyScreen>) -> f32 {
        let width = self.safe.width() - 2. * GAP;
        let height = self.safe.height() - 2. * GAP;
        let world = lobby.is_none();
        let mut scale = match lobby {
            None if self.portrait() => {
                // Three rows of the party fit above the stick, below the target card and below the status with three rows of
                // buffs, as long as the text stays readable.
                let stick = self.stick().y - STICK_REACH;
                let rows = ((stick - self.target().bottom()) / 142.).min(stick / 337.);
                (width / 340.).min(height / 400.).min(1.25).min(rows.max(0.9))
            }
            None => (height / 400.).min(width / 720.).min(1.25),
            Some(LobbyScreen::Characters) => (height / 330.).min(width / 665.).min(1.5),
            Some(LobbyScreen::Create) => (height / 418.).min(width / 680.).min(1.5),
            Some(LobbyScreen::Servers) => (height / 340.).min(width / 650.).min(1.5),
            Some(LobbyScreen::Login) => (height / 560.).min(width / 800.).min(1.),
        };
        if let Some(ui) = ui {
            if world && ui.desktop.window(Id::CHAT).is_some_and(|w| w.visible) {
                scale = scale.min((width - 66.) / (2. * killer_ui::chat::CHAT_WIDTH as f32));
            }
            for w in ui.desktop.windows.iter().filter(|w| w.visible && panel(w.id)) {
                let room = if world { self.panel_area(w.id).size() } else { vec2(width, height) };
                let mut needed = w.rect.h.max(1);
                if world && self.portrait() && w.id == Id::TUTORIAL_VIEWER {
                    needed += Self::tutorial_offset(ui);
                }
                scale = scale.min(room.x / w.rect.w.max(1) as f32).min(room.y / needed as f32);
            }
        }
        self.density * scale.max(0.1)
    }

    fn tutorial_offset(ui: &GameUi) -> i32 {
        let status = ui.desktop.window(Id::STATUS).map_or(0, |w| w.rect.h);
        status.max(killer_ui::radar::RADAR_SIZE.1) + 10
    }

    fn portrait(self) -> bool {
        self.safe.height() > self.safe.width()
    }

    fn dock(self) -> Rect {
        if self.portrait() {
            // Leave the bottom left free for the browser keyboard toggle.
            let width = (self.safe.width() - 56.).min(CELL * TABS.len() as f32);
            let x = (self.safe.center().x - width / 2.).max(self.safe.left() + 48.);
            return Rect::from_min_size(pos2(x, self.safe.bottom() - CELL - GAP), vec2(width, CELL));
        }
        let right = if self.right_clear { self.safe.right() + self.safe.left() } else { self.safe.right() };
        Rect::from_center_size(
            pos2(right - GAP - CELL / 2., self.safe.center().y),
            vec2(CELL, (CELL * TABS.len() as f32).min(self.safe.height() - GAP)),
        )
    }

    fn tab(self, index: usize) -> Rect {
        let dock = self.dock();
        if self.portrait() {
            let width = dock.width() / TABS.len() as f32;
            return Rect::from_min_size(dock.min + vec2(width * index as f32, 0.), vec2(width, CELL));
        }
        let height = dock.height() / TABS.len() as f32;
        Rect::from_min_size(dock.min + vec2(0., height * index as f32), vec2(CELL, height))
    }

    fn panel_area(self, id: Id) -> Rect {
        let mut area = self.safe.shrink(GAP);
        if self.portrait() {
            area.max.y = self.dock().top() - GAP;
        } else {
            area.max.x = area.right().min(self.dock().left() - GAP);
        }
        // Keep the drop targets clear when dragging items and skills out of a window.
        if matches!(id, Id::INVENTORY | Id::MAIN) {
            area.max.y = self.shortcuts().top() - GAP;
        }
        area
    }

    // One full page in landscape. Narrow phones wrap the slots into two rows
    // and put the two page arrows in the first column.
    fn shortcuts(self) -> Rect {
        if self.portrait() {
            let size = vec2(CELL * (SLOTS / 2 + 1) as f32, 2. * CELL);
            return Rect::from_center_size(self.safe.center_bottom() - vec2(0., 2. * CELL + 2. * GAP), size);
        }
        let right = self.dock().left() - GAP;
        let width = PAGE_WIDTH;
        let left = self.stick().x + STICK_REACH;
        let (x, size) = if right - left >= width {
            ((self.safe.center().x - width / 2.).clamp(left, right - width), vec2(width, CELL))
        } else {
            let w = CELL * (SLOTS / 2 + 1) as f32;
            (((left + right - 86. - w) * 0.5).min(right - 86. - w), vec2(w, 2. * CELL))
        };
        Rect::from_min_size(pos2(x, self.safe.bottom() - size.y - 4.), size)
    }

    fn shortcut_cells(self) -> impl Iterator<Item = (Control, Rect)> {
        let strip = self.shortcuts();
        let wrapped = strip.height() > CELL + 1.;
        let columns = if wrapped { SLOTS / 2 } else { SLOTS };
        (0..SLOTS + 2).map(move |i| {
            let (button, col, row) = match i {
                0 => (Previous, 0, 0),
                i if i == SLOTS + 1 => {
                    if wrapped {
                        (Next, 0, 1)
                    } else {
                        (Next, SLOTS + 1, 0)
                    }
                }
                _ => (Slot(i - 1), 1 + (i - 1) % columns, (i - 1) / columns),
            };
            (button, Rect::from_min_size(strip.min + vec2(col as f32, row as f32) * CELL, vec2(CELL, CELL)))
        })
    }

    fn shortcut_at(self, p: Pos2) -> Option<Control> {
        self.shortcut_cells().find(|(_, rect)| rect.contains(p)).map(|(button, _)| button)
    }

    fn action(self, b: Button) -> (Pos2, f32) {
        if self.portrait() {
            let attack = pos2(self.safe.right() - 54., self.shortcuts().top() - 74.);
            return match b {
                Button::Attack => (attack, 37.),
                Button::Target => (attack - vec2(78., 0.), 27.),
            };
        }
        let wrapped = self.shortcuts().height() > CELL + 1.;
        let base = pos2(self.dock().left() - 48., self.safe.bottom() - if wrapped { 53. } else { 101. });
        match b {
            Button::Attack => (base, 37.),
            Button::Target => (base - if wrapped { vec2(0., 76.) } else { vec2(77., 0.) }, 27.),
        }
    }

    fn stick(self) -> Pos2 {
        if self.portrait() {
            return pos2(self.safe.left() + 76., self.shortcuts().top() - 74.);
        }
        // Shift the stick slightly when the camera cutout is on the menu side.
        let room = self.dock().left() - GAP - PAGE_WIDTH - STICK_REACH;
        pos2(room.clamp(60., 82.), self.safe.bottom() - 72.)
    }

    pub fn on_stick(self, touch: Touch) -> bool {
        let p = pos2(touch.location.x as f32, touch.location.y as f32) / self.density;
        p.distance(self.stick()) <= STICK_REACH
    }

    fn target(self) -> Rect {
        if self.portrait() {
            return Rect::from_center_size(self.safe.center_top() + vec2(0., 170.), vec2(274., 52.));
        }
        let w = (self.safe.width() - 330.).clamp(212., 274.);
        Rect::from_center_size(self.safe.center_top() + vec2(0., 38.), vec2(w, 60.))
    }

    /// Where the card is now: upright, more than a row of buffs moves it down.
    fn target_card(self, ui: &GameUi) -> Rect {
        self.target().translate(vec2(0., ui.target_drop))
    }

    fn chat_close(self) -> Rect {
        Rect::from_min_size(self.safe.right_top() + vec2(-52., 8.), vec2(44., 44.))
    }

    fn hit(self, p: Pos2, chat: bool, busy: bool) -> Option<Control> {
        if chat {
            return self.chat_close().contains(p).then_some(Control::Chat);
        }
        if let Some((_, button)) = TABS.iter().enumerate().find(|(i, _)| self.tab(*i).contains(p)) {
            return Some(*button);
        }
        if !busy {
            if let Some(control) = self.shortcut_at(p) {
                return Some(control);
            }
            for button in Button::ALL {
                let (center, radius) = self.action(button);
                if center.distance(p) <= radius + 4. {
                    return Some(Control::Action(button));
                }
            }
        }
        None
    }

    /// The own pet, the party and the opponents of a duel. They stand in one column under the status and the buffs while there
    /// is room above the stick and beside the own character. What doesn't fit goes into columns on both sides of the own
    /// character: the party left, the opponents right. The Target button finds none of them, so each one needs a place to tap.
    ///
    /// The target card goes below the buffs if everybody still has their place then.
    fn arrange_bars(self, ui: &mut GameUi, units: f32, (x, y): (i32, i32)) {
        let buffs = ui.desktop.window(Id::ABNORMAL_STATUS).filter(|w| w.visible).map_or(0, |w| w.rect.h);
        let status = ui.desktop.window(Id::STATUS).map_or(0, |w| w.rect.h);
        ui.target_drop = if self.portrait() && buffs > 0 {
            ((y + status + 4 + buffs) as f32 / units + 2. - self.target().top()).max(0.)
        } else {
            0.
        };
        if !self.place_bars(ui, units, (x, y)) && ui.target_drop > 0. {
            ui.target_drop = 0.;
            self.place_bars(ui, units, (x, y));
        }
    }

    /// Whether everybody has a place that is wide enough and leaves the own character free.
    fn place_bars(self, ui: &mut GameUi, units: f32, (x, y): (i32, i32)) -> bool {
        use killer_ui::duel::{self, Columns};
        use killer_ui::party::{BUFF_ICON, BUFFS_PER_ROW, CELL_STEP, PARTY_WIDTH};
        use killer_ui::pet_status::PET_STATUS_SIZE;
        // Narrower columns are hard to hit with a finger.
        const NARROWEST: i32 = 39;
        let shown = |id| ui.desktop.window(id).filter(|w| w.visible).map_or(0, |w| w.rect.h);
        let count = if shown(Id::PARTY_STATUS) > 0 { ui.party_cache.members.len().min(killer_ui::party::MAX_MEMBERS) } else { 0 };
        let opponents = ui.keys.duel.view.opponents.len().min(duel::MAX_ROWS);
        let pet = shown(Id::PET_STATUS).max(shown(Id::SUMMONED_STATUS));
        let px = |points: f32| (points * units) as i32;
        let (target, middle) = (self.target_card(ui), self.safe.center());
        let under_target = px(target.bottom()) + 2;
        let stick = px(self.stick().y - STICK_REACH);
        let (left, right) = (px(middle.x - 24.), px(middle.x + 24.));

        let stacked = y + shown(Id::STATUS) + shown(Id::ABNORMAL_STATUS) + 9;
        let clear = stacked.max(under_target);
        let pet_at = (x, if self.portrait() && stacked + pet > px(target.top()) { clear } else { stacked });
        let mut top = pet_at.1 + pet;
        // Upright, a pet as low as the own character is narrower and ends beside it.
        let mut pet_size = PET_STATUS_SIZE;
        if self.portrait() && top > px(middle.y - 60.) {
            pet_size.0 = pet_size.0.min(left - x);
        }
        if self.portrait() {
            top = top.max(clear);
        }
        // In portrait one column of the full width reaches the own character.
        let end = if self.portrait() { stick.min(px(middle.y - 60.)) } else { stick };
        let single = |n: usize| n as i32 * CELL_STEP;
        // The columns of a room, and where they start. Of several rooms the one with the widest columns is taken.
        let fit = |n: usize, rooms: &[(i32, i32, i32, i32)]| {
            let fits = rooms.iter().filter(|(_, top, _, bottom)| bottom - top >= CELL_STEP);
            let fits = fits.map(|&(left, top, right, bottom)| ((left, top, right), Columns::fit(n, (right - left, bottom - top))));
            let widest = fits.rev().max_by_key(|(_, columns)| columns.width);
            let enough = widest.is_some_and(|(_, columns)| columns.width >= NARROWEST);
            (widest.unwrap_or(((x, top, x + PARTY_WIDTH), Columns::default())), enough)
        };

        let mut fits = top <= stick;
        let (mut duel_at, mut duel) = ((x, top + single(count)), Columns::default());
        let edge = if self.portrait() { px(self.safe.right() - GAP) } else { px(self.dock().left() - GAP) };
        let slots = px(self.shortcuts().top() - GAP);
        if opponents > 0 && top + single(count + opponents) > end {
            let radar = ui.desktop.window(Id::RADAR).filter(|w| w.visible).map_or((0, 0), |w| (w.rect.w, w.rect.h));
            let buttons = Button::ALL.map(|b| self.action(b));
            let over = buttons.iter().map(|(at, radius)| px(at.y - radius - GAP)).min().unwrap_or(slots);
            let beside = buttons.iter().map(|(at, radius)| px(at.x - radius - GAP)).min().unwrap_or(edge);
            let (((_, top, right), columns), enough) = if self.portrait() {
                fit(opponents, &[(right, clear, edge, stick)])
            } else {
                fit(opponents, &[
                    (right, under_target.max(y + radar.1 + 4), edge, over.min(slots)),
                    (right, under_target, beside.min(edge - radar.0 - 4), slots),
                ])
            };
            fits &= enough;
            (duel_at, duel) = ((right - columns.size(opponents).0, top), columns);
        }
        let (mut party_at, mut party) = ((x, top), None);
        if count > 0 && top + single(count) > end {
            let beside_pet = if pet > 0 { x + pet_size.0 + 4 } else { 0 };
            let mut rooms = vec![(x, top.max(under_target), left, stick)];
            if !self.portrait() {
                rooms.push(((px(self.stick().x + STICK_REACH) + 1).max(beside_pet), clear, left, slots));
            } else if opponents == 0 && pet > 0 {
                rooms.push((right.max(beside_pet), clear, edge, stick));
            }
            let (mut found, enough) = fit(count, &rooms);
            fits &= enough;
            if self.portrait() && !enough {
                // No other way: over the own character, up to the opponents.
                found = fit(count, &[(x, top, if opponents > 0 { duel_at.0 - 4 } else { edge }, stick)]).0;
            }
            let ((left, top, _), columns) = found;
            (party_at, party) = ((left, top), Some(columns));
        }
        ui.keys.duel.view.columns = duel;
        ui.party_cache.columns = party;
        let party_size = party.map_or((PARTY_WIDTH, single(count)), |columns| columns.size(count));
        let duel_size = ui.keys.duel.view.size();
        // The buffs of the members and of the pet stand right of their rows, if nobody else is there.
        let icons = BUFFS_PER_ROW as i32 * BUFF_ICON;
        let free = |(x, y): (i32, i32), h: i32, (at, size): ((i32, i32), (i32, i32))| {
            size.1 == 0 || x + icons <= at.0 || at.0 + size.0 <= x || y + h <= at.1 || at.1 + size.1 <= y
        };
        let duel_rect = (duel_at, if opponents > 0 { duel_size } else { (0, 0) });
        ui.party_cache.no_buffs = party.is_some_and(|columns| columns.rows < count)
            || !free((party_at.0 + party_size.0, party_at.1), party_size.1, duel_rect);
        let pet_side = (pet_at.0 + pet_size.0, pet_at.1);
        ui.pet_no_buffs = [(party_at, party_size), duel_rect].into_iter().any(|rect| !free(pet_side, pet, rect));
        for (id, at, size) in [
            (Id::PET_STATUS, pet_at, pet_size),
            (Id::SUMMONED_STATUS, pet_at, pet_size),
            (Id::PARTY_STATUS, party_at, party_size),
            (duel::WINDOW_ID, duel_at, duel_size),
        ] {
            let Some(window) = ui.desktop.window_mut(id) else { continue };
            (window.rect.x, window.rect.y) = at;
            (window.rect.w, window.rect.h) = size;
        }
        fits
    }

    // Use the same rects for the renderer and the original window hit tests.
    pub fn arrange(self, ui: &mut GameUi, scale: f32, chat: bool) {
        let units = self.density / scale;
        let safe = self.safe.shrink(GAP);
        let x = (safe.left() * units).ceil() as i32;
        let y = (safe.top() * units).ceil() as i32;
        let right = (safe.right() * units).floor() as i32;
        // The camera cutout is halfway down the short edge. Only the middle
        // controls and full-height dialogs need the entire horizontal inset.
        let corner = ((GAP + self.safe.left().min(14.)) * units).ceil() as i32;
        let far_corner = if self.portrait() { right } else { ((self.dock().left() - GAP) * units).floor() as i32 };
        let drag = ui.desktop.dragging();
        let tutorial_offset = Self::tutorial_offset(ui);

        let status_h = ui.desktop.window(Id::STATUS).map_or(0, |w| w.rect.h);
        self.arrange_bars(ui, units, (x, y));
        for window in &mut ui.desktop.windows {
            let id = window.id;
            let r = &mut window.rect;
            let area = self.panel_area(id);
            let panel_right = (area.right() * units).floor() as i32;
            let bottom = (area.bottom() * units).floor() as i32;
            match id {
                Id::MENU => window.visible = false,
                Id::CHAT => {
                    window.visible = chat;
                    r.x = (right - r.w - (54. * units) as i32).max(x);
                    r.y = ((self.safe.height() * 0.49) * units) as i32 - r.h;
                    r.y = r.y.max(y);
                }
                Id::SYSTEM_MSG => {
                    window.visible = chat;
                    r.x = x;
                    r.y = y;
                }
                Id::STATUS => {
                    r.x = corner;
                    r.y = y;
                }
                Id::ABNORMAL_STATUS => {
                    r.x = if (y + status_h + 4 + r.h) as f32 <= self.safe.height() * 0.36 * units { corner } else { x };
                    r.y = y + status_h + 4;
                }
                Id::TARGET => window.visible = false,
                Id::RADAR => {
                    r.x = far_corner - r.w;
                    r.y = y;
                }
                Id::PET_STATUS | Id::SUMMONED_STATUS | Id::PARTY_STATUS | killer_ui::duel::WINDOW_ID | killer_ui::target_effects::WINDOW_ID => {}
                Id::SHORTCUT => window.visible = false,
                Id::TUTORIAL_VIEWER if self.portrait() && window.visible && drag != Some(id) => {
                    r.x = x + (panel_right - x - r.w).max(0) / 2;
                    r.y = (y + tutorial_offset).min(bottom - r.h).max(y);
                }
                Id::INVENTORY | Id::MAIN | Id::BOARD | Id::SYSTEM_MENU | Id::MAP_COVER if window.visible => {
                    r.x = x + (panel_right - x - r.w).max(0) / 2;
                    r.y = y + (bottom - y - r.h).max(0) / 2;
                }
                _ if window.visible && drag != Some(id) => {
                    r.x = r.x.clamp(x, (panel_right - r.w).max(x));
                    r.y = r.y.clamp(y, (bottom - r.h).max(y));
                }
                _ => {}
            }
        }
        self.place_target_effects(ui, units);
    }

    /// Under the target card. Whoever can be tapped there, and the own effects, come first.
    fn place_target_effects(self, ui: &mut GameUi, units: f32) {
        let id = killer_ui::target_effects::WINDOW_ID;
        let Some((w, h)) = ui.desktop.window(id).filter(|w| w.visible).map(|w| (w.rect.w, w.rect.h)) else { return };
        let card = self.target_card(ui);
        let rect = killer_ui::window::Rect::new((card.center().x * units) as i32 - w / 2, (card.bottom() * units) as i32 + 2, w, h);
        let free = [Id::PET_STATUS, Id::SUMMONED_STATUS, Id::PARTY_STATUS, killer_ui::duel::WINDOW_ID, Id::STATUS, Id::ABNORMAL_STATUS, Id::RADAR]
            .into_iter()
            .filter_map(|other| ui.desktop.window(other).filter(|w| w.visible).map(|w| w.rect))
            .all(|other| rect.x + rect.w <= other.x || other.x + other.w <= rect.x || rect.y + rect.h <= other.y || other.y + other.h <= rect.y);
        if let Some(window) = ui.desktop.window_mut(id) {
            window.rect = rect;
            window.visible = free;
        }
    }
}

fn panel(id: Id) -> bool {
    !matches!(
        id,
        Id::STATUS
            | Id::TARGET
            | Id::ABNORMAL_STATUS
            | Id::RADAR
            | Id::PARTY_STATUS
            | Id::SHORTCUT
            | Id::CHAT
            | Id::SYSTEM_MSG
            | Id::MENU
            | killer_ui::duel::WINDOW_ID
            | killer_ui::target_effects::WINDOW_ID
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Chat,
    Hero,
    Bag,
    Skills,
    Board,
    Map,
    Menu,
    ToggleShot(i32),
    Consumed,
    Slot(usize),
    Previous,
    Next,
    Action(Button),
    ClearTarget,
    TargetPanel,
}
use Control::*;
const TABS: [Control; 7] = [Chat, Hero, Bag, Skills, Board, Map, Menu];

impl Control {
    fn label(self) -> &'static str {
        match self {
            Chat => "Chat",
            Hero => "Hero",
            Bag => "Bag",
            Skills => "Skills",
            Board => "Board",
            Map => "Map",
            Menu => "Menu",
            ToggleShot(_) | Consumed | Slot(_) | Previous | Next | ClearTarget | TargetPanel => "",
            Action(Button::Target) => "Target",
            Action(Button::Attack) => "Attack",
        }
    }
    fn active(self, ui: &GameUi) -> bool {
        let shown = |id| ui.desktop.window(id).is_some_and(|w| w.visible);
        match self {
            Hero => shown(Id::MAIN) && ui.keys.main.tab != MainTab::Skills,
            Skills => shown(Id::MAIN) && ui.keys.main.tab == MainTab::Skills,
            Bag => shown(Id::INVENTORY),
            Board => shown(Id::BOARD),
            Map => shown(Id::MAP_COVER),
            Menu => shown(Id::SYSTEM_MENU),
            _ => false,
        }
    }
}

struct BoardDrag {
    start: Touch,
    tap: Touch,
    last_y: i32,
    scrolling: bool,
    hit: Option<killer_ui::board::BoardHit>,
}

const DEMO_HOME: &str = r#"<html><body><center>Community Board<br>Offline preview<br><table align=center><tr><td><button value="Locations" action="bypass _bbstop;gatekeeper/main.html" width=114 height=30 back="L2UI_CH3.Button.bigbutton2_down" fore="L2UI_CH3.Button.bigbutton2"></td></tr></table></center></body></html>"#;
const DEMO_LOCATIONS: &str = r#"<html><body><center>Locations<br>Giran Castle Town<br><button value="Home" action="bypass _bbstop;home.html" width=114 height=30 back="L2UI_CH3.Button.bigbutton2_down" fore="L2UI_CH3.Button.bigbutton2"></center></body></html>"#;

pub fn demo_board(ui: &mut GameUi, command: &str) -> bool {
    let html = match command {
        "_bbstop;gatekeeper/main.html" => DEMO_LOCATIONS,
        "_bbstop;home.html" => DEMO_HOME,
        _ => return false,
    };
    ui.show_board(Some((&[], html)));
    true
}

pub fn demo_shots(world: &mut World) {
    use l2_net::game::{InventoryItem, Shortcut, ShortcutKind};
    world.inventory.items.push(InventoryItem { item_id: 1835, object_id: 109, count: 100, ..Default::default() });
    world.shortcuts.push(Shortcut { slot: 4, kind: ShortcutKind::Item { object_id: 109 }, character_type: 1 });
}

#[derive(Default)]
pub struct Mobile {
    held: Option<(u64, Control)>,
    board_drag: Option<BoardDrag>,
    pub chat: bool,
    target_visible: bool,
    shot_hold: Option<(i32, Instant)>,
    pub editing: bool,
    #[cfg(any(target_os = "android", test))]
    shifted: bool,
    #[cfg(any(target_os = "android", test))]
    symbols: bool,
    login_press: Option<(u64, LoginHit)>,
    #[cfg(not(target_arch = "wasm32"))]
    login_check: Option<std::thread::JoinHandle<bool>>,
    #[cfg(not(target_arch = "wasm32"))]
    login_ready: Option<bool>,
}

impl Mobile {
    /// The board is a scrollable HTML document. Keep the original hit through
    /// finger jitter and only hand a completed tap to the regular HTML path.
    pub fn board_touch(
        &mut self,
        layout: Layout,
        t: Touch,
        scale: f32,
        ui: &mut GameUi,
    ) -> Option<Vec<winit::event::WindowEvent>> {
        use killer_ui::board::content_rect;
        let local = |t: Touch| ((t.location.x / scale as f64) as i32, (t.location.y / scale as f64) as i32);
        let (x, y) = local(t);
        if t.phase == TouchPhase::Started
            && self.board_drag.is_none()
            && self.held.is_none()
            && ui.dialog.is_none()
            && !ui.warning.shown
            && Board.active(ui)
            && let Some((Id::BOARD, bx, by)) = ui.window_under(x, y)
            && content_rect().contains(bx, by)
        {
            let mut tap = t;
            let mut hit = ui.board.hit(bx, by, &ui.small);
            // The navigation column has narrow gaps. Only expand links that
            // open another page. Actions such as buying and teleporting must
            // still be tapped inside their exact bounds.
            if hit.is_none() {
                let radius = (4. * layout.density / scale).ceil().min(12.) as i32;
                let (sx, sy) = crate::touch::nearest(bx, by, radius, |a, b| {
                    matches!(ui.board.hit(a,b,&ui.small),Some(killer_ui::board::BoardHit::Link(cmd))
                        if cmd.starts_with("bypass _bbstop;") && cmd.ends_with(".html"))
                });
                hit = ui.board.hit(sx, sy, &ui.small);
                tap.location.x = ((x + sx - bx) as f64 + 0.5) * scale as f64;
                tap.location.y = ((y + sy - by) as f64 + 0.5) * scale as f64;
            }
            self.board_drag = Some(BoardDrag { start: t, tap, last_y: y, scrolling: false, hit });
        }
        let drag = self.board_drag.as_mut()?;
        if drag.start.id != t.id {
            return None;
        }
        let (ox, oy) = local(drag.start);
        drag.scrolling |= ((x - ox) as f32).hypot((y - oy) as f32) * scale > 8. * layout.density;
        if drag.scrolling && t.phase == TouchPhase::Moved && Board.active(ui) {
            ui.board.scroll_by(drag.last_y - y);
            drag.last_y = y;
        }
        if matches!(t.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            let drag = self.board_drag.take().unwrap();
            let (tx, ty) = local(drag.tap);
            if t.phase == TouchPhase::Ended
                && !ui.warning.shown
                && !drag.scrolling
                && ui.dialog.is_none()
                && let Some((Id::BOARD, bx, by)) = ui.window_under(tx, ty)
                && drag.hit.is_some()
                && drag.hit == ui.board.hit(bx, by, &ui.small)
                && let Some((Id::BOARD, ex, ey)) = ui.window_under(x, y)
                && ui.board.hit(ex, ey, &ui.small).is_none_or(|hit| Some(hit) == drag.hit)
            {
                return Some(crate::touch::tap(drag.tap));
            }
        }
        Some(Vec::new())
    }

    pub fn handle(
        &mut self,
        layout: Layout,
        t: Touch,
        ui: &mut GameUi,
        world: &mut World,
        demo: bool,
    ) -> bool {
        let (consumed, fired) = self.control(layout, t, self.busy(ui), ui);
        match fired {
            Some(Action(Button::Target)) => {
                // Use the same selection path as tapping a creature. A demo has no
                // server to acknowledge an Action, but must still update its target.
                if let Some(id) = world.next_enemy(TOUCH_TARGET_RANGE, world.target.unwrap_or(-1))
                    && let Some(command) = crate::input::target_action(world, id, false, ui.keys.shift)
                    && !demo
                {
                    ui.keys.send(command);
                }
            }
            Some(ClearTarget) if demo => world.target = None,
            Some(control) => self.activate(control, ui, world, demo),
            None => {}
        }
        consumed
    }

    pub fn busy(&self, ui: &GameUi) -> bool {
        self.chat || ui.desktop.windows.iter().any(|w| w.visible && panel(w.id) && w.rect.w > 60 && w.rect.h > 60)
    }

    // Keep the bar in place when arranging shortcuts, but never over a shop,
    // a dialog, or another window that needs the full screen.
    fn editing_bar(&self, ui: &GameUi) -> bool {
        !self.chat
            && ui.dialog.is_none()
            && (Bag.active(ui) || Skills.active(ui) || Hero.active(ui))
            && !ui.desktop.windows.iter().any(|w| {
                w.visible && panel(w.id) && !matches!(w.id, Id::INVENTORY | Id::MAIN) && w.rect.w > 60 && w.rect.h > 60
            })
    }

    pub fn control(&mut self, layout: Layout, t: Touch, busy: bool, ui: &GameUi) -> (bool, Option<Control>) {
        let p = pos2(t.location.x as f32, t.location.y as f32) / layout.density;
        let card = layout.target_card(ui);
        let hit = if self.target_visible && !self.chat && !busy && card.contains(p) {
            Some(if p.x >= card.right() - 44. { ClearTarget } else { TargetPanel })
        } else {
            layout
                .hit(p, self.chat, busy)
                .or_else(|| if busy && self.editing_bar(ui) { layout.shortcut_at(p) } else { None })
        };
        match (self.held, t.phase) {
            (None, TouchPhase::Started) => {
                self.held = hit.map(|b| (t.id, b));
                self.shot_hold = hit.and_then(|b| self.shot_item(ui, b)).map(|item| (item, Instant::now()));
                (hit.is_some(), None)
            }
            (Some((id, b)), phase) if id == t.id => {
                let mut fired = (phase == TouchPhase::Ended && hit == Some(b)).then_some(b);
                if let Some((item, start)) = self.shot_hold {
                    if hit != Some(b) || self.shot_item(ui, b) != Some(item) {
                        self.held = Some((id, Consumed));
                        self.shot_hold = None;
                        fired = None;
                    } else if fired.is_some() && start.elapsed() >= SHOT_HOLD {
                        // The touch can end between two rendered frames.
                        fired = Some(ToggleShot(item));
                    }
                }
                if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
                    self.held = None;
                    self.shot_hold = None;
                }
                (true, fired)
            }
            _ => (false, None),
        }
    }

    fn shot_item(&self, ui: &GameUi, control: Control) -> Option<i32> {
        let Slot(i) = control else { return None };
        let id = ui.shortcut.slot(self.first_slot(ui) + i)?.item_id;
        is_shot(id).then_some(id)
    }

    pub fn tick_shot(&mut self, ui: &mut GameUi, world: &World, now: Instant) {
        let (Some((finger, control)), Some((item, start))) = (self.held, self.shot_hold) else { return };
        let valid =
            (!self.busy(ui) || self.editing_bar(ui)) && !ui.keys.hidden && self.shot_item(ui, control) == Some(item);
        if valid && now.saturating_duration_since(start) < SHOT_HOLD {
            return;
        }
        // Keep ownership through release so it cannot also use the item or tap the world.
        self.held = Some((finger, Consumed));
        self.shot_hold = None;
        if valid {
            self.activate(ToggleShot(item), ui, world, false);
        }
    }

    pub fn activate(&mut self, control: Control, ui: &mut GameUi, world: &World, offline_demo: bool) {
        if ui.dialog.is_some() {
            return;
        }
        // Treat these as mutually exclusive tabs. Leave server-owned dialogs,
        // trade and shop inventory alone.
        if TABS.contains(&control) && !self.chat {
            for (id, keep) in [
                (Id::MAIN, matches!(control, Hero | Skills)),
                (Id::SYSTEM_MENU, control == Menu),
                (Id::BOARD, control == Board),
                (Id::MAP_COVER, control == Map),
            ] {
                if !keep && let Some(w) = ui.desktop.window_mut(id) {
                    w.visible = false;
                }
            }
            if control != Bag
                && Bag.active(ui)
                && !ui.desktop.window(Id::SHOP).is_some_and(|w| w.visible)
                && world.trade.partner_id.is_none()
            {
                ui.apply_hooked(&Hooked { effects: vec![Effect::Inventory], handled: true }, world);
            }
        }
        // In the offline renderer there is no server to answer RequestItemList or ShowMinimap.
        if offline_demo {
            match control {
                Bag if !Bag.active(ui) => {
                    if let Some(w) = ui.desktop.window_mut(Id::INVENTORY) {
                        w.visible = true;
                    }
                    return;
                }
                Map => {
                    let event = killer_world::WorldEvent::ShowMinimap(l2_net::game::ShowMinimap { map_id: 0, flag: 0 });
                    ui.keys.world_event(&event, &mut ui.desktop, world);
                    return;
                }
                Board if !Board.active(ui) => {
                    ui.show_board(Some((&[], DEMO_HOME)));
                    return;
                }
                _ => {}
            }
        }
        let effect = match control {
            Chat => {
                self.chat = !self.chat;
                if !self.chat {
                    ui.unfocus_chat();
                }
                Effect::ToggleChat
            }
            Hero => Effect::ToggleMain(Some(MainTab::Status)),
            Bag => Effect::Inventory,
            Skills => Effect::ToggleMain(Some(MainTab::Skills)),
            Board => Effect::Board,
            Map => Effect::Minimap,
            Menu => Effect::SystemMenu,
            Consumed => return,
            ToggleShot(id) => {
                toggle_shot(ui, world, id);
                return;
            }
            Slot(i) => {
                let index = self.first_slot(ui) + i;
                ui.shortcut.use_slot(index);
                ui.keys.drain_bar(&mut ui.shortcut, world);
                return;
            }
            Previous | Next => {
                if control == Previous {
                    ui.shortcut.prev_page();
                } else {
                    ui.shortcut.next_page();
                }
                ui.keys.drain_bar(&mut ui.shortcut, world);
                return;
            }
            ClearTarget => Effect::TargetCancel,
            TargetPanel => return,
            Action(button) => {
                ui.keys.run_macro_text_command(world, button.command());
                return;
            }
        };
        ui.apply_hooked(&Hooked { effects: vec![effect], handled: true }, world);
    }

    fn first_slot(&self, ui: &GameUi) -> usize {
        ui.shortcut.page as usize * SLOTS
    }

    fn dragging(ui: &GameUi) -> bool {
        (Bag.active(ui) || Skills.active(ui) || Hero.active(ui)) && ui.keys.drag_icon(&ui.shortcut).is_some()
    }

    pub fn drop_slot(&self, l: Layout, ui: &GameUi, cursor: (f32, f32), scale: f32) -> Option<usize> {
        if !Self::dragging(ui) {
            return None;
        }
        let p = pos2(cursor.0, cursor.1) * (scale / l.density);
        match l.shortcut_at(p) {
            Some(Slot(i)) => Some(i),
            _ => None,
        }
    }

    pub fn shortcuts(&self, ctx: &Context, l: Layout, scale: f32, ui: &GameUi, list: &mut DrawList) {
        if (self.busy(ui) && !self.editing_bar(ui)) || ui.keys.hidden {
            return;
        }
        let p = painter(ctx);
        let unit = l.density / scale;
        for (button, rect) in l.shortcut_cells() {
            let c = rect.center();
            let r = Rect::from_center_size(c, vec2(40., 40.));
            let Slot(i) = button else {
                let sign = if button == Previous { -1. } else { 1. };
                plate(&p, r, 10, INK, EDGE);
                let tip = c + vec2(sign * 4., -4.);
                p.add(Shape::line(
                    vec![tip - vec2(sign * 6., 6.), tip, tip - vec2(sign * 6., -6.)],
                    Stroke::new(1.7, GOLD),
                ));
                label(&p, c + vec2(0., 10.), &(ui.shortcut.page + 1).to_string(), 11., GOLD);
                continue;
            };
            let index = self.first_slot(ui) + i;
            let held = self.held.is_some_and(|(_, h)| h == button);
            if let Some(slot) = ui.shortcut.slot(index) {
                let size = (36. * unit).round() as i32;
                let x = (c.x * unit).round() as i32 - size / 2;
                let y = (c.y * unit).round() as i32 - size / 2;
                list.draw_texture(x, y, size, size, 0, 0, 32, 32, slot.icon(), 1.);
                if let Some(cool) = slot.cool {
                    killer_ui::cooltime::paint(list, x, y, size, cool);
                }
                let auto = is_shot(slot.item_id) && slot.disabled;
                let tint =
                    if held || (slot.disabled && !auto) { Color::from_black_alpha(112) } else { Color::TRANSPARENT };
                plate(
                    &p,
                    r.shrink(1.),
                    4,
                    tint,
                    if auto {
                        ON
                    } else if slot.toggled || held {
                        IVORY
                    } else {
                        GOLD
                    },
                );
                if held && let Some((_, start)) = self.shot_hold {
                    let fraction = (start.elapsed().as_secs_f32() / SHOT_HOLD.as_secs_f32()).min(1.);
                    let from = c - vec2(17., 15.);
                    p.line_segment([from, from + vec2(34. * fraction, 0.)], Stroke::new(3., ON));
                }
                if auto {
                    let at = c + vec2(0., 11.);
                    p.rect_filled(Rect::from_center_size(at, vec2(29., 14.)), 4, INK);
                    label(&p, at, "ON", 11., ON);
                }
            } else {
                plate(&p, r.shrink(2.), 6, Color::from_black_alpha(140), EDGE);
                label(&p, c, &(i + 1).to_string(), 12., Color::from_white_alpha(160));
            }
        }
    }

    pub fn paint_target(
        &mut self,
        ctx: &Context,
        l: Layout,
        ui: &GameUi,
        target: Option<&TargetView>,
        anchor: Option<Pos2>,
    ) {
        self.target_visible = target.is_some() && !self.busy(ui) && !ui.keys.hidden;
        let Some(t) = target.filter(|_| self.target_visible) else { return };
        let p = painter(ctx);
        let card = l.target_card(ui);
        let hp = health(t.hp);
        let accent = if t.kind == TargetKind::Monster { Color::from_rgb(255, 143, 105) } else { GOLD };
        if let Some(point) = anchor {
            let mut tip = point - vec2(0., 23.);
            if (card.left() - 32. ..=card.right() + 32.).contains(&tip.x) {
                tip.y = tip.y.max(card.bottom() + 28.);
            }
            if l.safe.contains(tip) {
                let arrow = vec![tip - vec2(10., 11.), tip, tip + vec2(10., -11.)];
                p.add(Shape::line(arrow.clone(), Stroke::new(7., Color::BLACK)));
                p.add(Shape::line(arrow, Stroke::new(3.5, accent)));
                if let Some((_, _, fraction)) = hp {
                    hp_bar(&p, Rect::from_center_size(tip - vec2(0., 19.), vec2(64., 6.)), fraction);
                }
            }
        }
        plate(&p, card, 12, INK, accent);
        let close = card.right_center() - vec2(22., 0.);
        for slope in [-1., 1.] {
            let d = vec2(6., 6. * slope);
            p.line_segment([close - d, close + d], Stroke::new(1.8, GOLD));
        }
        let left = card.left() + 12.;
        let right = card.right() - 44.;
        let y = card.top() + 16.;
        icon(&p, pos2(left + 8., y), Action(Button::Target), accent, 0.9);
        let name = if !t.name.trim().is_empty() {
            t.name.as_str()
        } else if t.kind == TargetKind::Monster {
            "Monster"
        } else {
            "Selected target"
        };
        let clip = Rect::from_min_max(pos2(left + 22., card.top()), pos2(right, y + 12.));
        p.with_clip_rect(clip).text(
            clip.left_top() + vec2(0., 16.),
            Align2::LEFT_CENTER,
            name,
            FontId::proportional(15.),
            IVORY,
        );
        let bar = Rect::from_min_max(pos2(left, card.top() + 31.), pos2(right, card.bottom() - 8.));
        if let Some((current, max, fraction)) = hp {
            hp_bar(&p, bar, fraction);
            let text = format!("HP   {current} / {max}    {:.0}%", fraction * 100.);
            label(&p, bar.center() + vec2(0., 1.), &text, 12., Color::BLACK);
            label(&p, bar.center(), &text, 12., Color::WHITE);
        } else {
            label(&p, bar.center(), "HP unavailable", 12., GOLD);
        }
    }

    pub fn paint(&self, ctx: &Context, l: Layout, ui: &GameUi, joystick: &Joystick) {
        let p = painter(ctx);
        if self.chat {
            let r = l.chat_close();
            plate(&p, r, 10, INK, EDGE);
            let c = r.center();
            for s in [-1., 1.] {
                p.line_segment([c + vec2(-7., -7. * s), c + vec2(7., 7. * s)], Stroke::new(1.8, GOLD));
            }
            return;
        }
        if Self::dragging(ui) {
            return;
        }
        let dock = l.dock();
        plate(&p, dock, 13, INK, EDGE);
        for (i, b) in TABS.into_iter().enumerate() {
            let c = l.tab(i).center();
            let active = b.active(ui) || self.held.is_some_and(|(_, h)| h == b);
            if active {
                plate(&p, l.tab(i).shrink(3.), 9, Color::from_rgb(86, 61, 34), GOLD);
            }
            icon(&p, c - vec2(0., 7.), b, if active { IVORY } else { GOLD }, 1.);
            label(&p, c + vec2(0., 11.), b.label(), 11., IVORY);
        }
        if self.busy(ui) {
            return;
        }
        for button in Button::ALL {
            let (c, r) = l.action(button);
            let held = self.held.is_some_and(|(_, h)| h == Action(button));
            let attack = button == Button::Attack;
            let radius = if held { r - 2. } else { r };
            let fill = if held {
                Color::from_rgb(125, 84, 38)
            } else if attack {
                Color::from_rgba_unmultiplied(79, 30, 26, 230)
            } else {
                INK
            };
            p.circle(c + vec2(0., 2.), radius + 1., Color::from_black_alpha(100), Stroke::NONE);
            p.circle(c, radius, fill, Stroke::new(1.5, GOLD));
            p.circle_stroke(c, radius - 3., Stroke::new(0.7, EDGE));
            icon(&p, c - vec2(0., 6.), Action(button), IVORY, if attack { 1.42 } else { 1. });
            label(
                &p,
                c + vec2(0., if attack { 14. } else { 10. }),
                Action(button).label(),
                if attack { 12. } else { 10.5 },
                GOLD,
            );
        }
        let at = |v: winit::dpi::PhysicalPosition<f64>| pos2(v.x as f32, v.y as f32) / l.density;
        let (c, k) = joystick.knob().map_or((l.stick(), l.stick()), |n| (at(n.origin), at(n.current)));
        let radius = joystick.radius() as f32 / l.density;
        p.circle(c, radius, Color::from_black_alpha(83), Stroke::new(1.2, GOLD.gamma_multiply(0.75)));
        p.circle_stroke(c, radius - 5., Stroke::new(1., Color::from_white_alpha(66)));
        for a in [0., 1., 2., 3.] {
            let d = egui::Vec2::angled(a * std::f32::consts::FRAC_PI_2);
            let side = d.rot90() * 5.;
            let tip = c + d * (radius - 10.);
            p.add(Shape::line(vec![tip - d * 4. + side, tip, tip - d * 4. - side], Stroke::new(1.5, GOLD)));
        }
        p.circle(k, 22., Color::from_rgba_unmultiplied(26, 38, 47, 190), Stroke::new(1.5, GOLD));
        p.circle_stroke(k, 18., Stroke::new(1., EDGE));
    }
}

fn is_shot(id: i32) -> bool {
    killer_ui::shortcut::is_soulshot_item(id) || matches!(id, 20332..=20334)
}

fn shot_on(world: &World, id: i32) -> bool {
    world.combat.auto_soulshots.get(&id).copied().unwrap_or(false)
}

fn toggle_shot(ui: &mut GameUi, world: &World, id: i32) {
    if is_shot(id) && world.inventory.items.iter().any(|item| item.item_id == id && item.count > 0) {
        ui.keys.send(killer_world::NetCommand::AutoSoulShot { item_id: id, enable: !shot_on(world, id) });
    }
}

fn health(hp: Option<(i32, i32)>) -> Option<(i32, i32, f32)> {
    let (value, max) = hp.filter(|&(_, max)| max > 0)?;
    let value = value.clamp(0, max);
    Some((value, max, value as f32 / max as f32))
}

fn hp_bar(p: &Painter, bar: Rect, fraction: f32) {
    plate(p, bar, 4, Color::from_rgb(45, 18, 19), EDGE);
    let mut fill = bar.shrink(1.);
    fill.max.x = fill.min.x + fill.width() * fraction;
    if fill.width() > 0. {
        p.rect_filled(fill, 3, Color::from_rgb(181, 43, 42));
        p.line_segment(
            [fill.left_top() + vec2(0., 1.), fill.right_top() + vec2(0., 1.)],
            Stroke::new(1., Color::from_rgb(246, 100, 75)),
        );
    }
}

fn painter(ctx: &Context) -> Painter {
    // egui clips layer painters to the safe area by default. Layout already
    // avoids the cutout, so allow corner controls to use the whole viewport.
    egui::Painter::new(
        ctx.clone(),
        egui::LayerId::new(egui::Order::Foreground, egui::Id::new("mobile")),
        ctx.viewport_rect(),
    )
}
fn label(p: &Painter, c: Pos2, s: &str, size: f32, color: Color) {
    p.text(c, Align2::CENTER_CENTER, s, FontId::proportional(size), color);
}
fn plate(p: &Painter, r: Rect, round: u8, fill: Color, edge: Color) {
    p.rect(r, round, fill, Stroke::new(1., edge), StrokeKind::Inside);
}

// Line icons share one stroke and palette, independent of installed symbol fonts.
fn icon(p: &Painter, c: Pos2, b: Control, color: Color, s: f32) {
    let pen = Stroke::new(1.55 * s, color);
    let at = |x: f32, y: f32| c + vec2(x, y) * s;
    let path = |pts: &[(f32, f32)]| {
        p.add(Shape::line(pts.iter().map(|&(x, y)| at(x, y)).collect(), pen));
    };
    match b {
        ToggleShot(_) | Consumed | Slot(_) | Previous | Next | ClearTarget | TargetPanel => {}
        Chat => {
            path(&[(-9., -7.), (9., -7.), (9., 5.), (0., 5.), (-5., 9.), (-5., 5.), (-9., 5.), (-9., -7.), (-8., -7.)])
        }
        Hero => {
            p.circle_stroke(at(0., -5.), 4., pen);
            path(&[(-8., 8.), (-7., 4.), (-3., 2.), (3., 2.), (7., 4.), (8., 8.), (-8., 8.)]);
        }
        Bag => {
            path(&[(-7., -4.), (7., -4.), (8., 8.), (-8., 8.), (-7., -4.)]);
            path(&[(-4., -2.), (-4., -6.), (-2., -8.), (2., -8.), (4., -6.), (4., -2.)]);
        }
        Skills => path(&[(2., -10.), (-7., 2.), (-1., 2.), (-2., 10.), (7., -2.), (1., -2.), (2., -10.)]),
        Board => {
            path(&[(-8., -8.), (8., -8.), (8., 8.), (-8., 8.), (-8., -8.)]);
            for y in [-4., 0., 4.] {
                path(&[(-4., y), (4., y)]);
            }
        }
        Map => {
            path(&[(-9., -5.), (-3., -8.), (3., -5.), (9., -8.), (9., 5.), (3., 8.), (-3., 5.), (-9., 8.), (-9., -5.)]);
            path(&[(-3., -8.), (-3., 5.)]);
            path(&[(3., -5.), (3., 8.)]);
        }
        Menu => {
            for y in [-6., 0., 6.] {
                path(&[(-8., y), (8., y)]);
            }
        }
        Action(Button::Target) => {
            p.circle_stroke(c, 6.5, pen);
            p.circle_filled(c, 1.5, color);
            for a in [-1., 1.] {
                path(&[(0., a * 5.), (0., a * 9.)]);
                path(&[(a * 5., 0.), (a * 9., 0.)]);
            }
        }
        Action(Button::Attack) => {
            for a in [-1., 1.] {
                path(&[(-a * 8., 8.), (a * 8., -8.), (a * 7., -4.), (-a * 3., 6.)]);
                path(&[(-a * 8., 2.), (-a * 2., 8.)]);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoginHit {
    Id,
    Password,
    Submit,
    Options,
    Background,
    #[cfg(any(target_os = "android", test))]
    Key(char),
}

// NativeActivity has no editable Android View. Use the same login model as
// hardware keys, without passing passwords through a clipboard or IME helper.
#[cfg(any(target_os = "android", test))]
fn login_keys(safe: Rect, shifted: bool, symbols: bool) -> impl Iterator<Item = (Rect, char)> {
    let rows = if symbols {
        ["!@#$%^&*()", "-_=+[]{}|~", ";:'\",.<>/?", "§\\\u{60} ⌫✓"]
    } else if shifted {
        ["1234567890", "QWERTYUIOP", "ASDFGHJKL", "⇧ZXCVBNM⌫§"]
    } else {
        ["1234567890", "qwertyuiop", "asdfghjkl", "⇧zxcvbnm⌫§"]
    };
    let top = safe.top() + 10. + (safe.height() * 0.54).clamp(160., 194.);
    let height = ((safe.bottom() - top - 5.) / 4.).clamp(1., 50.);
    let width = ((safe.width() - 12.) / 10.).min(66.);
    rows.into_iter().enumerate().flat_map(move |(row, keys)| {
        let start = safe.center().x - width * keys.chars().count() as f32 / 2.;
        keys.chars().enumerate().map(move |(column, key)| {
            let at = pos2(start + width * column as f32, top + height * row as f32);
            (Rect::from_min_size(at, vec2(width, height)), key)
        })
    })
}

struct LoginLayout {
    panel: Rect,
    rows: [Rect; 3],
    emblem: Rect,
}
impl LoginLayout {
    fn new(safe: Rect, editing: bool) -> Self {
        let w = (safe.width() * 0.43).clamp(222., 326.).min(safe.width() - 24.);
        let h = if editing { (safe.height() * 0.54).clamp(160., 194.) } else { 210. };
        let top = safe.top() + if editing { 5. } else { (safe.height() - h) * 0.5 };
        let portrait = safe.height() > safe.width();
        let left = if portrait { safe.center().x - w / 2. } else { safe.center().x + safe.width() * 0.03 };
        let panel = Rect::from_min_size(pos2(left, top), vec2(w, h));
        let rh = ((h - 28.) / 3.).min(50.);
        let y = panel.center().y - rh * 1.5 - 6.;
        let rows = std::array::from_fn(|i| {
            Rect::from_min_size(pos2(panel.left() + 14., y + i as f32 * (rh + 6.)), vec2(w - 28., rh))
        });
        let side = (w * 0.8).min(if editing { h * 0.83 } else { h * 1.05 });
        let emblem = if portrait {
            let side = side.min((panel.top() - safe.top()) * 0.7);
            Rect::from_center_size(panel.center_top() - vec2(0., side * 0.9), vec2(side, side))
        } else {
            Rect::from_center_size(
                pos2(safe.left() + safe.width() * 0.27, panel.center().y - if editing { 4. } else { 17. }),
                vec2(side, side),
            )
        };
        Self { panel, rows, emblem }
    }
    fn hit(&self, p: Pos2) -> LoginHit {
        for (r, hit) in self.rows.iter().zip([LoginHit::Id, LoginHit::Password, LoginHit::Submit]) {
            if r.contains(p) {
                return hit;
            }
        }
        if self.options().contains(p) { LoginHit::Options } else { LoginHit::Background }
    }
    fn options(&self) -> Rect {
        Rect::from_center_size(self.panel.center_bottom() + vec2(0., 25.), vec2(100., 44.))
    }
    /// Under the emblem, or upright, where that is the middle, under the Options button.
    #[cfg(any(not(target_arch = "wasm32"), test))]
    fn status(&self) -> Pos2 {
        let options = self.options();
        let below = if self.emblem.center().x == self.panel.center().x { 36. } else { 0. };
        pos2(self.emblem.center().x, options.center().y + below)
    }
}
impl Mobile {
    #[cfg(target_arch = "wasm32")]
    pub fn input_rects(&self, l: Layout, login: bool) -> Vec<Rect> {
        if login {
            LoginLayout::new(l.safe, self.editing).rows[..2].to_vec()
        } else if !self.chat {
            vec![l.tab(0)]
        } else {
            vec![Rect::from_min_max(l.safe.min, pos2(l.chat_close().left(), l.safe.bottom()))]
        }
    }

    pub fn login_touch(
        &mut self,
        l: Layout,
        t: Touch,
        login: &mut LoginScreen,
    ) -> Option<killer_ui::lobby_login::LoginAction> {
        use killer_ui::lobby_login::LoginAction;
        let mut hit =
            LoginLayout::new(l.safe, self.editing).hit(pos2(t.location.x as f32, t.location.y as f32) / l.density);
        #[cfg(any(target_os = "android", test))]
        if self.editing && let Some((_, key)) = login_keys(l.safe, self.shifted, self.symbols)
            .find(|(rect, _)| rect.contains(pos2(t.location.x as f32, t.location.y as f32) / l.density)) {
            hit = LoginHit::Key(key);
        }
        if self.editing && hit == LoginHit::Options {
            hit = LoginHit::Background;
        }
        if t.phase == TouchPhase::Started && self.login_press.is_none() {
            self.login_press = Some((t.id, hit));
        }
        if self.login_press.is_none_or(|(id, _)| id != t.id) {
            return None;
        }
        if t.phase == TouchPhase::Cancelled {
            self.login_press = None;
        }
        if t.phase != TouchPhase::Ended || self.login_press.take() != Some((t.id, hit)) {
            return None;
        }
        self.editing = matches!(hit, LoginHit::Id | LoginHit::Password);
        match hit {
            #[cfg(any(target_os = "android", test))]
            LoginHit::Key(key) => {
                use killer_ui::chat::InputKey;
                self.editing = true;
                match key {
                    '⇧' => self.shifted = !self.shifted,
                    '§' => self.symbols = !self.symbols,
                    '✓' => self.editing = false,
                    '⌫' => return login.key(InputKey::Backspace, false),
                    ch => {
                        self.shifted = false;
                        return login.key(InputKey::Char(ch), false);
                    }
                }
            }
            LoginHit::Id => login.focus = Field::Id,
            LoginHit::Password => login.focus = Field::Password,
            LoginHit::Background => login.focus = Field::Login,
            LoginHit::Options => return Some(LoginAction::Options),
            LoginHit::Submit => {
                login.focus = Field::Login;
                return login.key(killer_ui::chat::InputKey::Enter, false);
            }
        }
        None
    }

    // Ask iOS for LAN access before the first password submission. Check only
    // the configured private endpoint, once, without sending any account data.
    #[cfg(not(target_arch = "wasm32"))]
    fn login_status(&mut self, p: &Painter, at: Pos2) {
        let Some(ip) = crate::lobby::config::MOBILE_HOST
            .and_then(|s| s.trim().parse::<std::net::Ipv4Addr>().ok())
            .filter(|ip| ip.is_private())
        else {
            return;
        };
        let addr = std::net::SocketAddr::from((ip, crate::lobby::config::DEFAULT_PORT));
        if self.login_ready.is_none() {
            if let Some(job) = &self.login_check {
                if job.is_finished() {
                    let ready = self.login_check.take().unwrap().join().unwrap_or(false);
                    log::info!("Login server {addr} sent a greeting: {ready}");
                    self.login_ready = Some(ready);
                }
            } else {
                self.login_check = Some(std::thread::spawn(move || {
                    // The initial connection can fail while the permission prompt is open.
                    if login_greeting(addr) {
                        return true;
                    }
                    std::thread::sleep(std::time::Duration::from_secs(3));
                    login_greeting(addr)
                }));
            }
        }
        let (text, color) = match self.login_ready {
            Some(true) => (format!("{ip}  ·  Reachable"), Color::from_rgb(170, 223, 177)),
            Some(false) => ("Check Wi-Fi and Local Network access".to_string(), GOLD),
            None => (format!("Checking {ip}…"), IVORY),
        };
        let note = p.layout_no_wrap(text, FontId::proportional(12.), color);
        let rect = Rect::from_center_size(at, note.size());
        p.rect_filled(rect.expand2(vec2(8., 5.)), 8, INK);
        p.galley(rect.min, note, color);
    }

    pub fn login_frame(
        &mut self,
        ctx: &Context,
        l: Layout,
        scale: f32,
        login: &LoginScreen,
        connecting: bool,
    ) -> DrawList {
        let mut list = DrawList::default();
        let geometry = LoginLayout::new(l.safe, self.editing);
        let logo = geometry.emblem;
        let unit = l.density / scale;
        let mut texture = |r: Rect, w, h, name: &str| {
            list.draw_texture(
                (r.left() * unit) as i32,
                (r.top() * unit) as i32,
                (r.width() * unit) as i32,
                (r.height() * unit) as i32,
                0,
                0,
                w,
                h,
                name,
                1.,
            );
        };
        texture(logo, 256, 256, &login.logo);
        let mini_w = logo.width() * 0.66;
        texture(
            Rect::from_center_size(logo.center() + vec2(0., logo.height() * 0.53), vec2(mini_w, mini_w * 120. / 232.)),
            232,
            120,
            &login.mini_logo,
        );
        let p = painter(ctx);
        let r = geometry.panel;
        plate(&p, r.expand(3.), 15, Color::from_black_alpha(122), Color::from_black_alpha(80));
        plate(&p, r, 12, INK, EDGE);
        plate(&p, r.shrink(4.), 9, Color::TRANSPARENT, Color::from_white_alpha(26));
        for (i, (field, name, input)) in
            [(Field::Id, "Account", &login.id), (Field::Password, "Password", &login.password)].into_iter().enumerate()
        {
            let row = geometry.rows[i];
            let focus = (self.editing || cfg!(target_arch = "wasm32")) && login.focus == field;
            plate(&p, row, 6, Color::from_rgb(10, 16, 22), if focus { GOLD } else { Color::from_rgb(70, 80, 87) });
            let at = row.left_center() + vec2(23., 0.);
            if i == 0 {
                icon(&p, at, Hero, GOLD, 0.93);
            } else {
                p.circle_stroke(at - vec2(0., 3.), 5., Stroke::new(1.6, GOLD));
                plate(
                    &p,
                    Rect::from_center_size(at + vec2(0., 3.), vec2(14., 11.)),
                    2,
                    Color::from_rgb(10, 16, 22),
                    GOLD,
                );
                p.circle_filled(at + vec2(0., 3.), 1.6, GOLD);
            }
            let display = |s: &str| if i == 0 { s.to_owned() } else { "•".repeat(s.chars().count()) };
            let text = display(&input.text);
            let font = FontId::proportional(16.);
            let width = p.layout_no_wrap(display(&input.before_cursor().to_string()), font.clone(), IVORY).size().x;
            let clip = Rect::from_min_max(row.left_top() + vec2(44., 0.), row.right_bottom() - vec2(10., 0.));
            let start = clip.left_center() - vec2((width - clip.width() + 3.).max(0.), 0.);
            p.with_clip_rect(clip).text(
                start,
                Align2::LEFT_CENTER,
                if text.is_empty() { name } else { &text },
                font,
                if text.is_empty() { Color::from_gray(174) } else { IVORY },
            );
            if focus {
                p.line_segment([start + vec2(width, -9.), start + vec2(width, 9.)], Stroke::new(1.3, GOLD));
            }
        }
        #[cfg(target_os = "android")]
        if self.editing {
            for (rect, key) in login_keys(l.safe, self.shifted, self.symbols) {
                let held = self.login_press.is_some_and(|(_, hit)| hit == LoginHit::Key(key));
                plate(&p, rect.shrink(2.), 5, if held { EDGE } else { INK }, EDGE);
                let text = match key {
                    '§' => if self.symbols { "ABC" } else { "#+=" }.to_owned(),
                    '⌫' => "Del".to_owned(),
                    '⇧' => "Shift".to_owned(),
                    '✓' => "Done".to_owned(),
                    ' ' => "Space".to_owned(),
                    ch => ch.to_string(),
                };
                label(&p, rect.center(), &text, if text.len() > 1 { 12. } else { 17. }, IVORY);
            }
        }
        let pressed = self.login_press.is_some_and(|(_, h)| h == LoginHit::Submit);
        let submit = geometry.rows[2];
        plate(&p, submit, 6, if pressed { EDGE } else { GOLD }, IVORY);
        label(&p, submit.center(), if connecting { "Connecting…" } else { "Log in" }, 17., Color::from_rgb(33, 25, 18));
        if !self.editing {
            let options = geometry.options();
            #[cfg(not(target_arch = "wasm32"))]
            self.login_status(&p, geometry.status());
            plate(&p, options.shrink2(vec2(6., 7.)), 12, INK, EDGE);
            label(&p, options.center(), "Options", 13., IVORY);
            let msg = if login.message.is_empty() { crate::lobby_c4::COPYRIGHT } else { &login.message };
            let note = p.layout(msg.to_string(), FontId::proportional(12.), IVORY, l.safe.width() - 24.);
            let at = pos2(l.safe.center().x - note.size().x / 2., l.safe.bottom() - note.size().y - 6.);
            p.rect_filled(Rect::from_min_size(at, note.size()).expand(4.), 4, Color::from_black_alpha(145));
            p.galley(at, note, IVORY);
        }
        list
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn login_greeting(addr: std::net::SocketAddr) -> bool {
    use std::{io::Read, net::TcpStream, time::Duration};
    let timeout = Duration::from_secs(4);
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, timeout) else { return false };
    let mut header = [0; 2];
    stream.set_read_timeout(Some(timeout)).is_ok()
        && stream.read_exact(&mut header).is_ok()
        && u16::from_le_bytes(header) > 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui2d::fixture_ui;
    use winit::{dpi::PhysicalPosition, event::DeviceId};

    #[test]
    fn login_check_reads_the_greeting_without_sending_credentials() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        for (frame, expected) in [(vec![194, 0], true), (vec![2, 0], false), (vec![1], false)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut client, _) = listener.accept().unwrap();
                client.write_all(&frame).unwrap();
                client.shutdown(std::net::Shutdown::Write).unwrap();
                assert_eq!(client.read(&mut [0]).unwrap(), 0);
            });
            assert_eq!(login_greeting(addr), expected);
            server.join().unwrap();
        }
    }

    fn phone() -> Layout {
        Layout { right_clear: true, safe: Rect::from_min_max(pos2(62., 0.), pos2(812., 381.)), density: 3. }
    }

    fn touch(p: Pos2, phase: TouchPhase) -> Touch {
        Touch {
            device_id: DeviceId::dummy(),
            phase,
            location: PhysicalPosition::new(p.x as f64 * 3., p.y as f64 * 3.),
            force: None,
            id: 1,
        }
    }

    #[test]
    fn board_tap_delivers_the_full_bypass_at_phone_and_browser_scales() {
        for layout in
            [phone(), Layout::browser((1688, 780), 2., [47., 0., 47., 21.]), Layout::browser((740, 360), 1., [0.; 4])]
        {
            let mut ui = fixture_ui((1024, 768));
            let mut mobile = Mobile::default();
            let world = World::default();
            mobile.activate(Board, &mut ui, &world, true);
            let scale = layout.scale(Some(&ui), None);
            layout.arrange(&mut ui, scale, false);
            let rect = ui.desktop.window(Id::BOARD).unwrap().rect;
            let area = killer_ui::board::content_rect();
            let (x, y) = (area.y..area.y + area.h)
                .flat_map(|y| (area.x..area.x + area.w).map(move |x| (x, y)))
                .find(|&(x, y)| matches!(ui.board.hit(x, y, &ui.small), Some(killer_ui::board::BoardHit::Link(_))))
                .unwrap();
            let (x, y) = (rect.x + x + 50, rect.y + y + 14);
            let p = pos2(x as f32 + 0.5, y as f32 + 0.5) * scale / 3.;
            let mut send =
                |phase, dy| mobile.board_touch(layout, touch(p + vec2(0., dy), phase), scale, &mut ui).unwrap();
            use TouchPhase::*;
            assert!(send(Started, 0.).is_empty());
            assert!(send(Moved, 14.).is_empty());
            assert!(send(Ended, 0.).is_empty());
            assert!(send(Started, 0.).is_empty());
            assert!(send(Cancelled, 0.).is_empty());
            assert!(send(Started, 0.).is_empty());
            assert_eq!(send(Ended, 1.).len(), 3);
            // A press just outside the rendered navigation button is still
            // sent through the real press/release path at its corrected pixel.
            let gap = -16. * scale / 3.;
            assert!(send(Started, gap).is_empty());
            let events = send(Ended, gap);
            assert_eq!(events.len(), 3);
            let winit::event::WindowEvent::CursorMoved { position, .. } = events[0] else { panic!() };
            let (x, y) = ((position.x / scale as f64) as i32, (position.y / scale as f64) as i32);
            ui.mouse_move(x, y);
            assert!(ui.mouse_down_at(x, y, Instant::now(), &world));
            let action = ui.release_over(&world, None).unwrap();
            assert_eq!(
                crate::ui2d::html_action(&action),
                Some(crate::ui2d::KeyAction::Bypass("_bbstop;gatekeeper/main.html".into()))
            );
        }
    }

    #[test]
    fn board_swipes_scroll_and_action_buttons_do_not_expand_into_the_gaps() {
        use winit::event::TouchPhase::*;
        let layout = phone();
        let mut ui = fixture_ui((1280, 768));
        let html = format!(
            "<html><body>{}</body></html>",
            r#"<button value="Buy" action="bypass _bbsmultisell;100,merchant/main" width=114 height=30><br>"#
                .repeat(28)
        );
        ui.show_board(Some((&[], &html)));
        let scale = layout.scale(Some(&ui), None);
        layout.arrange(&mut ui, scale, false);
        let rect = ui.desktop.window(Id::BOARD).unwrap().rect;
        let area = killer_ui::board::content_rect();
        let (x, y) = ui
            .board
            .lines
            .iter()
            .find_map(|line| line.widgets.iter().find(|w| w.action.is_some()).map(|w| (w.x, line.y)))
            .unwrap();
        let point = |dx: i32, dy: i32| {
            pos2((rect.x + area.x + x + dx) as f32 + 0.5, (rect.y + area.y + y + dy) as f32 + 0.5) * scale
                / layout.density
        };
        let mut m = Mobile::default();
        for phase in [Started, Ended] {
            assert!(m.board_touch(layout, touch(point(116, 15), phase), scale, &mut ui).unwrap().is_empty());
        }
        let start = point(50, 120);
        for (phase, p) in [(Started, start), (Moved, start - vec2(0., 38.)), (Ended, start - vec2(0., 38.))] {
            assert!(m.board_touch(layout, touch(p, phase), scale, &mut ui).unwrap().is_empty());
        }
        assert!(ui.board.scroll > 0);
        assert!(ui.take_commands().is_empty());
    }

    #[test]
    fn the_debuffs_of_the_target_lie_under_its_card_and_over_nobody_who_can_be_tapped() {
        use killer_ui::target_effects::WINDOW_ID;
        for layout in [Layout::browser((844, 390), 1., [0.; 4]), Layout::browser((390, 844), 1., [0.; 4]), Layout::browser((360, 640), 1., [0.; 4])] {
            let mut ui = fixture_ui((1024, 768));
            let mut arranged = |opponents: i32| {
                ui.keys.duel.view.opponents = (1..=opponents).map(|object_id| killer_ui::party::PartyMemberView {
                    object_id, name: String::new(), class_id: 88, cp: (1, 1), hp: (1, 1), mp: (1, 1), leader: false, buffs: Vec::new(),
                }).collect();
                for (id, w, h) in [(killer_ui::duel::WINDOW_ID, 176, opponents * 46), (WINDOW_ID, 156, 26)] {
                    let window = ui.desktop.window_mut(id).unwrap();
                    window.visible = h > 0;
                    (window.rect.w, window.rect.h) = (w, h);
                }
                let scale = layout.scale(Some(&ui), None);
                layout.arrange(&mut ui, scale, false);
                let units = layout.density / scale;
                let window = |id| ui.desktop.window(id).filter(|w| w.visible).map(|w| Rect::from_min_size(pos2(w.rect.x as f32, w.rect.y as f32) / units, vec2(w.rect.w as f32, w.rect.h as f32) / units));
                (window(WINDOW_ID), window(killer_ui::duel::WINDOW_ID), layout.target_card(&ui))
            };
            let (row, _, card) = arranged(0);
            let row = row.unwrap();
            assert!(row.top() >= card.bottom() && (row.center().x - card.center().x).abs() < 2. && layout.safe.contains_rect(row), "{row:?} {card:?}");
            for opponents in 1..=9 {
                let (row, duel, _) = arranged(opponents);
                assert!(row.is_none_or(|row| !row.shrink(0.5).intersects(duel.unwrap())), "{opponents} {row:?} {duel:?}");
            }
        }
    }

    #[test]
    fn every_party_member_and_duel_opponent_has_a_place_to_tap_on_a_phone() {
        use killer_ui::party::{PartyHit, PartyMemberView};
        let member = |object_id| PartyMemberView {
            object_id, name: format!("P{object_id}"), class_id: 88, cp: (1, 1), hp: (1, 1), mp: (1, 1), leader: false, buffs: Vec::new(),
        };
        for layout in [
            phone(),
            Layout::browser((1688, 780), 2., [47., 0., 47., 21.]),
            Layout::browser((844, 390), 1., [0.; 4]),
            Layout::browser((740, 360), 1., [0.; 4]),
            Layout::browser((390, 844), 1., [0.; 4]),
            Layout::browser((360, 640), 1., [0.; 4]),
            Layout::browser((414, 640), 1., [0.; 4]),
        ] {
            let mut ui = fixture_ui((1024, 768));
            for (own, count) in (0..=8).flat_map(|own| [0, 1, 2, 4, 9].map(|count| (own, count))) {
                for (buffs, pet) in [((0, 0), false), ((0, 0), true), ((252, 50), false), ((312, 66), false), ((312, 66), true), ((312, 96), false), ((312, 96), true)] {
                    for chat in [false, true] {
                        ui.party_cache.members = (1..=own).map(member).collect();
                        ui.keys.duel.view.opponents = (101..=100 + count).map(member).collect();
                        let (duel, all) = (killer_ui::duel::WINDOW_ID, killer_ui::party::PARTY_WIDTH);
                        for (id, w, h) in [(Id::PARTY_STATUS, all, own * 46), (duel, all, count * 46), (Id::ABNORMAL_STATUS, buffs.0, buffs.1), (Id::PET_STATUS, 172, 46 * pet as i32)] {
                            let window = ui.desktop.window_mut(id).unwrap();
                            window.visible = h > 0;
                            (window.rect.w, window.rect.h) = (w, h);
                        }
                        // Each picture takes its scale from the windows as the one before left them.
                        let mut scale = 0.;
                        for _ in 0..2 {
                            scale = layout.scale(Some(&ui), None);
                            layout.arrange(&mut ui, scale, chat);
                        }
                        let units = layout.density / scale;
                        let case = format!("{:?} own {own} opponents {count} buffs {buffs:?} pet {pet} chat {chat}", layout.safe);
                        let rects: Vec<_> = [Id::PARTY_STATUS, duel, Id::ABNORMAL_STATUS, Id::STATUS, Id::PET_STATUS, Id::RADAR]
                            .iter()
                            .filter_map(|id| ui.desktop.window(*id).filter(|w| w.visible).map(|w| (*id, w.rect)))
                            .collect();
                        let pet_rect = ui.desktop.window(Id::PET_STATUS).unwrap().rect;
                        let corners = [(0, 0), (pet_rect.w, 0), (0, pet_rect.h), (pet_rect.w, pet_rect.h)];
                        for (dx, dy) in corners.into_iter().filter(|_| pet) {
                            let p = pos2((pet_rect.x + dx) as f32, (pet_rect.y + dy) as f32) / units;
                            assert!(!layout.target_card(&ui).contains(p), "{case}: the pet {pet_rect:?} lies in the target card");
                        }
                        let character = Rect::from_center_size(layout.safe.center(), vec2(40., 110.));
                        let pet_area = Rect::from_min_size(pos2(pet_rect.x as f32, pet_rect.y as f32) / units, vec2(pet_rect.w as f32, pet_rect.h as f32) / units);
                        assert!(!pet || !layout.portrait() || !pet_area.intersects(character), "{case}: the pet {pet_area:?} covers the own character");
                        let buffs_end = ui.desktop.window(Id::ABNORMAL_STATUS).filter(|w| w.visible).map_or(0, |w| w.rect.y + w.rect.h);
                        let over_card = layout.portrait() && buffs_end as f32 / units > layout.target_card(&ui).top();
                        // The buffs may lie over the card only where the party or the opponents don't fit under a card that made
                        // room for them: the smallest phone has two or three rows there, of three columns on each side.
                        let moved = (buffs_end as f32 / units + 2.).max(layout.target().top()) + layout.target().height();
                        let rows = ((layout.stick().y - STICK_REACH - moved) * units - 2.) as i32 / 46;
                        let own_rows = if pet && count > 0 { rows - 1 } else { rows };
                        let tight = own > 3 * own_rows || count > 3 * rows;
                        assert!(!over_card || tight && layout.safe.height() <= 640., "{case}: the buffs lie over the target card");
                        let icons = killer_ui::window::Rect::new(pet_rect.x + pet_rect.w, pet_rect.y, 160, pet_rect.h);
                        let icons_shown = pet && !ui.pet_no_buffs;
                        // The only place where the own character may be covered: the smallest phone with seven or eight members, opponents and a pet.
                        let crowded = layout.safe.width() <= 360. && own >= 7 && count > 0 && pet;
                        let mut over_middle = false;
                        let mut found = std::collections::BTreeMap::new();
                        for &(id, rect) in rects.iter().filter(|(id, _)| [Id::PARTY_STATUS, duel].contains(id)) {
                            // Every unit of one line in each row, for the exact width, and every second one of the others.
                            let across_row = |py: i32| (0..rect.w).step_by(if py % 46 < 6 { 1 } else { 2 }).map(move |px| (px, py));
                            for (px, py) in (0..rect.h).step_by(6).flat_map(across_row) {
                                let hit = if id == duel {
                                    ui.keys.duel.view.row_at(px, py).map(|member| member.object_id)
                                } else {
                                    match ui.party_cache.hit(px, py, rect.w) {
                                        Some(PartyHit::Member(index)) => Some(ui.party_cache.members[index].object_id),
                                        _ => None,
                                    }
                                };
                                let Some(hit) = hit else { continue };
                                let (at_x, at_y) = (rect.x + px, rect.y + py);
                                let p = pos2(at_x as f32, at_y as f32) / units;
                                let free = layout.hit(p, false, false).is_none() && p.distance(layout.stick()) > STICK_REACH;
                                let covered = rects.iter().find(|(other, r)| *other != id && r.contains(at_x, at_y));
                                assert!(layout.safe.contains(p) && free && covered.is_none() && !layout.target_card(&ui).contains(p), "{case} {rect:?} {p} {covered:?}");
                                assert!(!icons_shown || !icons.contains(at_x, at_y), "{case} {rect:?} under the buffs of the pet");
                                let from_middle = p - layout.safe.center();
                                let middle = from_middle.x.abs() < 20. && (!layout.portrait() || from_middle.y.abs() < 55.);
                                assert!(crowded || !middle, "{case} {rect:?} covers the own character");
                                over_middle |= middle;
                                let across = found.entry(hit).or_insert((p.x, p.x));
                                *across = (across.0.min(p.x), across.1.max(p.x));
                            }
                        }
                        assert!(chat || over_middle == crowded, "{case}: the exception is no longer needed");
                        assert_eq!(found.len() as i32, own + count, "{case}");
                        let narrowest = found.values().map(|(from, to)| to - from).fold(f32::MAX, f32::min);
                        assert!(narrowest >= 28., "{case}: {narrowest} points are too narrow for a finger");
                    }
                }
            }
        }
    }

    #[test]
    fn hp_uses_the_server_values_and_distinguishes_zero_from_unknown() {
        assert_eq!(health(Some((30, 80))), Some((30, 80, 0.375)));
        assert_eq!(health(Some((0, 80))), Some((0, 80, 0.)));
        assert_eq!(health(Some((91, 80))), Some((80, 80, 1.)));
        assert_eq!(health(Some((30, 0))), None);
        assert_eq!(health(None), None);
    }

    #[test]
    fn clear_button_is_only_active_when_a_target_is_visible() {
        let l = phone();
        let p = l.target().right_center() - vec2(22., 0.);
        let mut m = Mobile::default();
        let ui = fixture_ui((940, 420));
        for (visible, busy, expected) in [(false, false, None), (true, true, None), (true, false, Some(ClearTarget))] {
            m.target_visible = visible;
            m.control(l, touch(p, TouchPhase::Started), busy, &ui);
            assert_eq!(m.control(l, touch(p, TouchPhase::Ended), busy, &ui).1, expected);
        }
        // Buffs moved the card down: the taps follow it.
        let mut ui = ui;
        ui.target_drop = 60.;
        m.target_visible = true;
        for (p, expected) in [(p, None), (p + vec2(0., 60.), Some(ClearTarget)), (l.target().center() + vec2(0., 60.), Some(TargetPanel))] {
            m.control(l, touch(p, TouchPhase::Started), false, &ui);
            assert_eq!(m.control(l, touch(p, TouchPhase::Ended), false, &ui).1, expected);
        }
        assert!(!l.on_stick(touch(pos2(300., 180.), TouchPhase::Started)));
        assert!(l.on_stick(touch(l.stick(), TouchPhase::Started)));
    }

    #[test]
    fn landscape_bar_tracks_the_surface_even_with_portrait_insets() {
        for (side, top, bottom) in [(62., 0., 21.), (0., 62., 34.), (62., 0., 96.)] {
            for right_clear in [0, 1] {
                let l = Layout::from_surface(874., 402., 3., WindowInsets { side, top, bottom, right_clear });
                assert_eq!(l.safe, phone().safe);
                assert_eq!(l.shortcuts().bottom(), 377.);
                assert_eq!(l.shortcuts().height(), CELL);
                let last = l.shortcuts().right_center() - vec2(CELL * 1.5, 0.);
                assert_eq!(l.hit(last, false, false), Some(Slot(11)));
                assert_eq!(l.hit(last - vec2(0., 75.), false, false).filter(|b| matches!(b, Slot(_))), None);
            }
        }
        let plain = Layout::from_surface(667., 375., 2., WindowInsets::default());
        assert_eq!(plain.shortcuts().bottom(), 371.);
    }

    #[test]
    fn portrait_controls_and_tutorial_fit_the_visible_phone() {
        for l in [
            Layout::browser((320, 568), 1., [0.; 4]),
            Layout::browser((1170, 2004), 3., [0.; 4]),
            Layout::browser((860, 1864), 2., [0., 59., 0., 34.]),
            Layout::from_surface(390., 844., 3., WindowInsets { top: 47., bottom: 34., ..Default::default() }),
        ] {
            let login = LoginLayout::new(l.safe, false);
            assert!(l.safe.contains_rect(login.panel) && l.safe.contains_rect(login.options()));
            assert!(!login.emblem.intersects(login.panel));
            assert!(l.safe.contains_rect(l.dock()) && l.safe.contains_rect(l.shortcuts()));
            assert!(!l.dock().intersects(l.shortcuts()));
            for (i, tab) in TABS.iter().enumerate() {
                assert_eq!(l.hit(l.tab(i).center(), false, true), Some(*tab));
            }
            for (control, rect) in l.shortcut_cells() {
                assert_eq!(l.hit(rect.center(), false, false), Some(control));
                assert!(rect.distance_to_pos(l.stick()) > STICK_REACH);
            }
            for button in Button::ALL {
                let (p, r) = l.action(button);
                assert_eq!(l.hit(p, false, false), Some(Action(button)));
                assert!(p.distance(l.stick()) > STICK_REACH + r + 4.);
                assert!(l.shortcuts().distance_to_pos(p) > r + 4.);
            }
            let mut ui = fixture_ui((720, 1280));
            l.arrange(&mut ui, l.density, false);
            ui.desktop.window_mut(Id::TUTORIAL_VIEWER).unwrap().visible = true;
            let scale = l.scale(Some(&ui), None);
            l.arrange(&mut ui, scale, false);
            let viewer = ui.desktop.window(Id::TUTORIAL_VIEWER).unwrap().rect;
            let radar = ui.desktop.window(Id::RADAR).unwrap().rect;
            assert!(viewer.y >= radar.y + radar.h);
            assert!((viewer.y + viewer.h) as f32 * scale / l.density < l.dock().top());
            assert!(viewer.w as f32 * scale / l.density > l.safe.width() * 0.8);
        }
    }

    #[test]
    fn all_twelve_slots_and_seven_tabs_are_reachable_in_landscape() {
        for (width, height, inset) in [
            (568., 320., 0.),
            (667., 375., 0.),
            (812., 354., 44.),
            (874., 306., 0.),
            (874., 381., 62.),
            (956., 419., 62.),
        ] {
            for right_clear in [false, true] {
                let l = Layout {
                    right_clear,
                    density: 3.,
                    safe: Rect::from_min_max(pos2(inset, 0.), pos2(width - inset, height)),
                };
                let screen = Rect::from_min_size(Pos2::ZERO, vec2(width, height));
                assert!(screen.contains_rect(l.dock()));
                if width >= 874. {
                    assert_eq!(l.shortcuts().height(), CELL);
                }
                assert!(l.dock().left() > width * 0.8);
                if !right_clear {
                    assert!(l.dock().right() <= l.safe.right());
                }
                for (i, tab) in TABS.iter().enumerate() {
                    let rect = l.tab(i);
                    assert_eq!(rect.width(), CELL);
                    assert!(rect.height() >= 42. && rect.height() <= CELL);
                    assert!(l.dock().expand(0.01).contains_rect(rect));
                    assert_eq!(l.hit(rect.center(), false, false), Some(*tab));
                }
                let mut seen = [false; SLOTS];
                for (control, rect) in l.shortcut_cells() {
                    assert!(screen.contains_rect(rect));
                    assert!(!rect.intersects(l.dock()));
                    assert_eq!(rect.size(), vec2(44., 44.));
                    assert_eq!(l.hit(rect.center(), false, false), Some(control));
                    assert_eq!(l.hit(rect.center(), false, true), None);
                    for button in Button::ALL {
                        let (center, radius) = l.action(button);
                        assert!(rect.distance_to_pos(center) >= radius + 4.);
                    }
                    if let Slot(i) = control {
                        seen[i] = true;
                    }
                }
                assert!(seen.into_iter().all(|visible| visible));
            }
        }
    }

    #[test]
    fn target_taps_cycle_in_giran_and_send_only_online() {
        check_target_taps(phone());
        check_target_taps(Layout::browser((1170, 2004), 3., [0.; 4]));
    }

    fn check_target_taps(l: Layout) {
        let mut m = Mobile::default();
        let mut ui = fixture_ui((940, 420));
        let mut world = crate::characters::demo_world(glam::Vec3::ZERO, 0, 0);
        let point = l.action(Button::Target).0;
        let mut tap = |ui: &mut GameUi, world: &mut World, demo| {
            for phase in [TouchPhase::Started, TouchPhase::Ended] {
                assert!(m.handle(l, touch(point, phase), ui, world, demo));
            }
        };
        let initial = world.target;
        tap(&mut ui, &mut world, true);
        assert!(world.target.is_some() && world.target != initial);
        assert!(ui.keys.take_commands().is_empty());

        world.entities.retain(|id, _| matches!(*id, 2 | 3 | 4));
        for (id, x) in [(2, 450.), (3, 850.), (4, 901.)] {
            world.entities.get_mut(&id).unwrap().position = glam::Vec3::X * x;
        }
        world.target = None;
        world.object_cycle.set(Default::default());
        for expected in [2, 3, 2] {
            tap(&mut ui, &mut world, false);
            assert_eq!(world.target, Some(expected));
            assert!(matches!(ui.keys.take_commands().as_slice(),
                [crate::ui_keys::UiCommand::Net(killer_world::NetCommand::Action { object_id, .. })]
                if *object_id == expected));
        }
        world.entities.get_mut(&3).unwrap().dead = true;
        tap(&mut ui, &mut world, false);
        assert_eq!(world.target, Some(2));
        assert!(ui.keys.take_commands().is_empty());
    }

    #[test]
    fn former_loot_and_zoom_areas_pass_touches_to_the_world() {
        let l = phone();
        let attack = l.action(Button::Attack).0;
        let zoom_y = l.safe.top() + 36. + 102. * l.scale(None, None) / l.density;
        for point in [
            attack - vec2(0., 75.),
            pos2(l.dock().left() - GAP - 66., zoom_y),
            pos2(l.dock().left() - GAP - 22., zoom_y),
        ] {
            assert_eq!(l.hit(point, false, false), None);
        }
        assert_eq!(Button::ALL.map(Button::command), ["/attack", "/targetnext"]);
    }

    #[test]
    fn controls_are_separate_and_tappable_in_landscape() {
        for (width, height) in [(568., 320.), (620., 340.), (667., 375.), (710., 375.), (750., 381.), (1024., 748.)] {
            let l =
                Layout { right_clear: true, safe: Rect::from_min_size(Pos2::ZERO, vec2(width, height)), density: 2. };
            assert!(l.safe.contains_rect(l.dock()));
            for (i, b) in TABS.into_iter().enumerate() {
                let p = l.tab(i).center();
                assert_eq!(l.hit(p, false, true), Some(b));
            }
            for b in Button::ALL {
                let (p, r) = l.action(b);
                assert!(l.safe.contains_rect(Rect::from_center_size(p, vec2(2. * r, 2. * r))));
                assert!(l.dock().distance_to_pos(p) >= r && l.shortcuts().distance_to_pos(p) >= r);
                assert_eq!(l.hit(p, false, false), Some(Action(b)));
                assert_eq!(l.hit(p, false, true), None);
                for other in Button::ALL.into_iter().filter(|o| *o != b) {
                    let (q, s) = l.action(other);
                    assert!(p.distance(q) > r + s);
                }
            }
            let login = LoginLayout::new(l.safe, true);
            assert!(login.panel.bottom() < height * 0.58);
            for row in login.rows {
                assert!(row.height() >= 44. && l.safe.contains_rect(row));
            }
        }
    }

    #[test]
    fn buttons_consume_canceled_and_sliding_touches_without_firing() {
        let l = phone();
        let mut m = Mobile::default();
        let ui = fixture_ui((940, 420));
        let p = l.action(Button::Attack).0;
        for (phase, q, fire) in [
            (TouchPhase::Cancelled, p, None),
            (TouchPhase::Ended, l.safe.center(), None),
            (TouchPhase::Ended, p, Some(Action(Button::Attack))),
        ] {
            assert_eq!(m.control(l, touch(p, TouchPhase::Started), false, &ui), (true, None));
            assert_eq!(m.control(l, touch(q, phase), false, &ui), (true, fire));
        }
    }

    #[test]
    fn android_login_keys_edit_without_submitting_or_leaking_canceled_taps() {
        let l = phone();
        let mut m = Mobile { editing: true, ..Default::default() };
        let mut login = LoginScreen::new((1200, 560), Default::default());
        login.focus = Field::Password;
        for (key, end) in [('a', TouchPhase::Cancelled), ('⇧', TouchPhase::Ended), ('x', TouchPhase::Ended),
            ('b', TouchPhase::Ended), ('⌫', TouchPhase::Ended), ('§', TouchPhase::Ended), ('@', TouchPhase::Ended)] {
            let p = login_keys(l.safe, m.shifted, m.symbols)
                .find(|(_, ch)| ch.eq_ignore_ascii_case(&key)).unwrap().0.center();
            assert!(l.safe.contains(p));
            for phase in [TouchPhase::Started, end] {
                assert!(m.login_touch(l, touch(p, phase), &mut login).is_none());
            }
        }
        assert_eq!(login.password.text, "X@");
        assert!(login.id.text.is_empty());
    }

    #[test]
    fn login_switches_fields_and_submits_through_the_game() {
        use killer_ui::lobby_login::LoginAction;
        let l = phone();
        let mut m = Mobile::default();
        let mut login = LoginScreen::new((1200, 560), Default::default());
        let mut tap = |index: usize, login: &mut LoginScreen| {
            let p = LoginLayout::new(l.safe, m.editing).rows[index].center();
            assert!(m.login_touch(l, touch(p, TouchPhase::Started), login).is_none());
            m.login_touch(l, touch(p, TouchPhase::Ended), login)
        };
        tap(0, &mut login);
        assert_eq!(login.focus, Field::Id);
        login.key(killer_ui::chat::InputKey::Char('a'), false);
        tap(1, &mut login);
        assert_eq!(login.focus, Field::Password);
        login.key(killer_ui::chat::InputKey::Char('b'), false);
        assert!(
            matches!(tap(2,&mut login),Some(LoginAction::Login{account,password}) if account=="a" && password=="b")
        );
        assert!(!m.editing);
    }

    #[test]
    fn the_server_status_stays_clear_of_the_options_button_whichever_way_up() {
        for size in [vec2(390., 760.), vec2(320., 568.), vec2(750., 380.), vec2(568., 320.)] {
            let login = LoginLayout::new(Rect::from_min_size(pos2(0., 0.), size), false);
            // The longest text at 12 points, "Check Wi-Fi and Local Network access", is under 220 points wide.
            let status = Rect::from_center_size(login.status(), vec2(220., 24.));
            assert!(!status.intersects(login.options().shrink2(vec2(6., 7.))), "{size:?}");
        }
    }

    #[test]
    fn tabs_fit_and_restore_controls_when_closed() {
        let l = phone();
        let mut m = Mobile::default();
        let mut ui = fixture_ui((940, 420));
        let world = World::default();
        l.arrange(&mut ui, 2.7, false);
        for (b, id) in [
            (Bag, Id::INVENTORY),
            (Skills, Id::MAIN),
            (Menu, Id::SYSTEM_MENU),
            (Map, Id::MAP_COVER),
            (Board, Id::BOARD),
        ] {
            m.activate(b, &mut ui, &world, true);
            let scale = l.scale(Some(&ui), None);
            l.arrange(&mut ui, scale, false);
            assert!(b.active(&ui) && m.busy(&ui), "{b:?}");
            let r = ui.desktop.window(id).unwrap().rect;
            let unit = scale / l.density;
            assert!(r.x as f32 * unit >= l.safe.left() && (r.x + r.w) as f32 * unit <= l.safe.right());
            assert!(r.y >= 0 && (r.y + r.h) as f32 * unit <= l.panel_area(id).bottom() + unit);
            assert!((r.x + r.w) as f32 * unit < l.dock().left());
            assert_eq!(TABS.iter().filter(|tab| tab.active(&ui)).count(), 1);
            let editing = matches!(b, Bag | Skills);
            assert_eq!(m.editing_bar(&ui), editing);
            if editing {
                assert!((r.y + r.h) as f32 * unit < l.shortcuts().top());
                let p = l.shortcuts().right_center() - vec2(CELL / 2., 0.);
                m.control(l, touch(p, TouchPhase::Started), true, &ui);
                assert_eq!(m.control(l, touch(p, TouchPhase::Ended), true, &ui).1, Some(Next));
            }
        }
        m.activate(Board, &mut ui, &world, true);
        assert!(!m.busy(&ui));
        m.activate(Chat, &mut ui, &world, true);
        assert!(ui.chat_focused() && m.chat);
        m.activate(Chat, &mut ui, &world, true);
        assert!(!ui.chat_focused() && !m.chat);
    }

    #[test]
    fn dragging_to_the_last_slot_registers_it_on_the_current_page() {
        let l = phone();
        let mut m = Mobile::default();
        let mut ui = fixture_ui((940, 420));
        let world = World::default();
        m.activate(Bag, &mut ui, &world, true);
        ui.shortcut.set_page(1);
        ui.keys.inventory.items.push(killer_ui::inventory::InventoryItemView {
            object_id: 5,
            item_id: 1060,
            count: 1,
            name: "Potion".into(),
            icons: vec!["icon.etc_potion_red_i00".to_owned()],
            ..Default::default()
        });
        let cell = killer_ui::inventory::GRID_RECT;
        assert!(ui.keys.mouse_down(Id::INVENTORY, cell.x + 4, cell.y + 4, &mut ui.desktop));
        ui.keys.hover(None, &ui.shortcut);
        let point = l.shortcut_cells().find(|(b, _)| *b == Slot(11)).unwrap().1.center();
        let slot = m.drop_slot(l, &ui, (point.x, point.y), l.density);
        assert_eq!(slot, Some(11));
        ui.release_over(&world, slot);
        assert!(ui.keys.take_commands().iter().any(|c| matches!(
            c,
            crate::ui_keys::UiCommand::Net(killer_world::NetCommand::ShortcutReg { slot: 23, id: 5, .. })
        )));
    }

    #[test]
    fn shot_tap_uses_once_and_holding_toggles_once_per_gesture() {
        use crate::ui_keys::UiCommand;
        use killer_ui::shortcut::SlotKind;
        use killer_world::{NetCommand, WorldEvent};
        let mut m = Mobile::default();
        let mut ui = fixture_ui((940, 420));
        let mut world = World::default();
        world.inventory.items.push(l2_net::game::InventoryItem {
            object_id: 555,
            item_id: 1463,
            count: 40,
            ..Default::default()
        });
        ui.shortcut.set_page(0);
        ui.shortcut.slots[0].kind = Some(SlotKind::Item { object_id: 555 });
        ui.shortcut.slots[0].item_id = 1463;
        world.shortcuts.push(l2_net::game::Shortcut {
            slot: 0,
            kind: l2_net::game::ShortcutKind::Item { object_id: 555 },
            character_type: 1,
        });
        let l = phone();
        let p = l.shortcuts().left_center() + vec2(66., 0.);
        let start = touch(p, TouchPhase::Started);
        let release = touch(p, TouchPhase::Ended);
        m.control(l, start, false, &ui);
        let tap = m.control(l, release, false, &ui).1.unwrap();
        m.activate(tap, &mut ui, &world, false);
        assert!(matches!(
            ui.keys.take_commands().as_slice(),
            [UiCommand::Net(NetCommand::UseItem { object_id: 555, .. })]
        ));
        for expected in [true, false] {
            m.control(l, start, false, &ui);
            let time = m.shot_hold.unwrap().1;
            m.tick_shot(&mut ui, &world, time + SHOT_HOLD - Duration::from_millis(1));
            assert!(ui.keys.take_commands().is_empty());
            m.tick_shot(&mut ui, &world, time + SHOT_HOLD);
            m.tick_shot(&mut ui, &world, time + SHOT_HOLD * 2);
            assert_eq!(m.control(l, release, false, &ui), (true, None));
            assert!(
                matches!(ui.keys.take_commands().as_slice(), [UiCommand::Net(NetCommand::AutoSoulShot { item_id: 1463, enable })] if *enable == expected)
            );
            assert_ne!(shot_on(&world, 1463), expected);
            world.apply_world(&WorldEvent::AutoSoulShot(l2_net::game::AutoSoulShot {
                values: [1463, i32::from(expected)],
            }));
        }
        m.control(l, start, false, &ui);
        m.control(l, touch(l.safe.center(), TouchPhase::Moved), false, &ui);
        m.tick_shot(&mut ui, &world, Instant::now() + SHOT_HOLD);
        assert_eq!(m.control(l, release, false, &ui), (true, None));
        assert!(ui.keys.take_commands().is_empty());
    }

    #[test]
    fn landscape_corners_use_the_screen_beyond_the_camera_inset() {
        let l = phone();
        let mut ui = fixture_ui((940, 420));
        let scale = l.scale(None, None);
        l.arrange(&mut ui, scale, false);
        let unit = scale / l.density;
        let status = ui.desktop.window(Id::STATUS).unwrap().rect;
        let radar = ui.desktop.window(Id::RADAR).unwrap().rect;
        assert!((status.x as f32 * unit - GAP - 14.).abs() <= 1.);
        assert!(((radar.x + radar.w) as f32 * unit - (l.dock().left() - GAP)).abs() <= 1.);
        assert!(l.stick().x < 100.);
        assert!(l.action(Button::Attack).0.x > 750.);
    }

    #[test]
    fn arrows_switch_full_pages_and_wrap() {
        let mut m = Mobile::default();
        let mut ui = fixture_ui((940, 420));
        let world = World::default();
        ui.shortcut.set_page(0);
        for (button, index) in [(Next, 12), (Next, 24), (Previous, 12), (Previous, 0), (Previous, 108), (Next, 0)] {
            m.activate(button, &mut ui, &world, false);
            assert_eq!(m.first_slot(&ui), index);
        }
    }
}
