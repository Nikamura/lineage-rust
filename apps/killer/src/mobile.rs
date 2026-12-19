//! Landscape touch layer. Geometry here is in UIKit points, independent of the
//! resolution used for 3D rendering and of the original client's bitmap windows.
use crate::{joystick::Joystick, lobby::LobbyScreen, touch_hud::Button, ui2d::GameUi};
use egui::{Align2, Color32 as Color, Context, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2};
use killer_ui::{
    draw::DrawList,
    keys::{Effect, Hooked, MainTab},
    lobby_login::{Field, LoginScreen},
    target::{TargetKind, TargetView},
    window::WindowId as Id,
};
use killer_world::World;
use std::time::{Duration, Instant};
use winit::{
    event::{Touch, TouchPhase},
    window::Window,
};

const INK: Color = Color::from_rgba_premultiplied(11, 19, 26, 235);
const GOLD: Color = Color::from_rgb(229, 198, 139);
const IVORY: Color = Color::from_rgb(253, 244, 215);
const EDGE: Color = Color::from_rgb(149, 123, 80);
const DOCK: f32 = 44.;
const ON: Color = Color::from_rgb(112, 242, 174);
const SHOT_HOLD: Duration = Duration::from_millis(450);
const GAP: f32 = 8.;

#[derive(Clone, Copy)]
pub struct Layout {
    pub safe: Rect,
    pub density: f32,
}

impl Layout {
    pub fn from_window(window: &Window) -> Self {
        let density = window.scale_factor() as f32;
        // winit exposes the safe frame as inner_size on iOS. The full Metal
        // surface stays edge-to-edge behind it. Landscape side insets match.
        let full = window.outer_size();
        let inner = window.inner_size();
        let inset = full.width.saturating_sub(inner.width) as f32 / (2. * density);
        Self {
            safe: Rect::from_min_max(
                pos2(inset, 0.),
                pos2(full.width as f32 / density - inset, inner.height as f32 / density),
            ),
            density,
        }
    }

    pub fn scale(self, ui: Option<&GameUi>, lobby: Option<LobbyScreen>) -> f32 {
        let width = self.safe.width() - 2. * GAP;
        let height = self.safe.height() - 2. * GAP;
        let world = lobby.is_none();
        let mut scale = match lobby {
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
                let room = if world { height - DOCK - GAP } else { height };
                scale = scale.min(width / w.rect.w.max(1) as f32).min(room / w.rect.h.max(1) as f32);
            }
        }
        self.density * scale.max(0.1)
    }

    fn dock(self) -> Rect {
        let width = 44. * TABS.len() as f32;
        Rect::from_center_size(pos2(self.safe.center().x, self.safe.bottom() - DOCK / 2. - 4.), vec2(width, DOCK))
    }

    // Half a twelve-slot game page fits at 44 points per thumb target.
    fn shortcuts(self) -> Rect {
        Rect::from_center_size(self.dock().center_top() - vec2(0., 26.), vec2(352., 44.))
    }

    fn action(self, b: Button) -> (Pos2, f32) {
        let compact = self.safe.width() < 710.;
        let outset = self.safe.left().min(38.);
        let base = self.safe.right_bottom() - vec2(if compact { 42. } else { 54. } - outset, 55.);
        match b {
            Button::Attack => (base, 37.),
            Button::Target => (base - if compact { vec2(34., 75.) } else { vec2(79., 0.) }, 27.),
            Button::Pickup => (base - vec2(outset, if compact { 138. } else { 78. }), 27.),
        }
    }

    fn stick(self) -> Pos2 {
        pos2(if self.safe.width() < 680. { 60. } else { 82. }, self.safe.bottom() - 72.)
    }

    pub fn on_stick(self, touch: Touch) -> bool {
        let p = pos2(touch.location.x as f32, touch.location.y as f32) / self.density;
        p.distance(self.stick()) <= 70.
    }

    fn target(self) -> Rect {
        let w = (self.safe.width() - 330.).clamp(212., 274.);
        Rect::from_center_size(self.safe.center_top() + vec2(0., 38.), vec2(w, 60.))
    }

    fn zoom(self) -> Rect {
        let y = 14. + 102. * self.scale(None, None) / self.density;
        let x = if self.safe.width() < 710. { 170. } else { 96. - self.safe.left().min(18.) };
        Rect::from_min_size(self.safe.right_top() + vec2(-x, y), vec2(88., 44.))
    }

    fn chat_close(self) -> Rect {
        Rect::from_min_size(self.safe.right_top() + vec2(-52., 8.), vec2(44., 44.))
    }

    fn hit(self, p: Pos2, chat: bool, busy: bool) -> Option<Control> {
        if chat {
            return self.chat_close().contains(p).then_some(Control::Chat);
        }
        let dock = self.dock();
        if dock.contains(p) {
            let index = ((p.x - dock.left()) / (dock.width() / TABS.len() as f32)) as usize;
            return TABS.get(index.min(TABS.len() - 1)).copied();
        }
        if !busy {
            let zoom = self.zoom();
            if zoom.contains(p) {
                return Some(if p.x < zoom.center().x { ZoomOut } else { ZoomIn });
            }
            let strip = self.shortcuts();
            if strip.contains(p) {
                return Some(match ((p.x - strip.left()) / 44.) as usize {
                    0 => Previous,
                    1..=6 => Slot(((p.x - strip.left()) / 44.) as usize - 1),
                    _ => Next,
                });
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
        let far_corner = ((self.safe.right() + self.safe.left() - GAP) * units).floor() as i32;
        let bottom = ((self.dock().top() - GAP) * units).floor() as i32;
        let mid = (x + right) / 2;
        let drag = ui.desktop.dragging();

        let buff_h = ui.desktop.window(Id::ABNORMAL_STATUS).filter(|w| w.visible).map_or(0, |w| w.rect.h);
        let status_h = ui.desktop.window(Id::STATUS).map_or(0, |w| w.rect.h);
        for window in &mut ui.desktop.windows {
            let id = window.id;
            let r = &mut window.rect;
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
                Id::PARTY_STATUS => {
                    r.x = x;
                    r.y = y + status_h + buff_h + 9;
                }
                Id::SHORTCUT => window.visible = false,
                Id::INVENTORY | Id::MAIN | Id::BOARD | Id::SYSTEM_MENU | Id::MAP_COVER if window.visible => {
                    r.x = mid - r.w / 2;
                    r.y = y + (bottom - y - r.h).max(0) / 2;
                }
                _ if window.visible && drag != Some(id) => {
                    r.x = r.x.clamp(x, (right - r.w).max(x));
                    r.y = r.y.clamp(y, (bottom - r.h).max(y));
                }
                _ => {}
            }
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
    ZoomIn,
    ZoomOut,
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
            ToggleShot(_) | Consumed | Slot(_) | Previous | Next | ZoomIn | ZoomOut | ClearTarget | TargetPanel => "",
            Action(Button::Target) => "Target",
            Action(Button::Pickup) => "Loot",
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

#[derive(Default)]
pub struct Mobile {
    held: Option<(u64, Control)>,
    pub chat: bool,
    target_visible: bool,
    shot_hold: Option<(i32, Instant)>,
    second_half: bool,
    pub editing: bool,
    login_press: Option<(u64, LoginHit)>,
    login_check: Option<std::thread::JoinHandle<bool>>,
    login_ready: Option<bool>,
}

impl Mobile {
    pub fn busy(&self, ui: &GameUi) -> bool {
        self.chat || ui.desktop.windows.iter().any(|w| w.visible && panel(w.id) && w.rect.w > 60 && w.rect.h > 60)
    }

    pub fn control(&mut self, layout: Layout, t: Touch, busy: bool, ui: &GameUi) -> (bool, Option<Control>) {
        let p = pos2(t.location.x as f32, t.location.y as f32) / layout.density;
        let card = layout.target();
        let hit = if self.target_visible && !self.chat && !busy && card.contains(p) {
            Some(if p.x >= card.right() - 44. { ClearTarget } else { TargetPanel })
        } else {
            layout.hit(p, self.chat, busy)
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
        let valid = !self.busy(ui) && !ui.keys.hidden && self.shot_item(ui, control) == Some(item);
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
                    ui.show_board(Some((
                        &[],
                        "<html><body>The Community Board requires a server connection.</body></html>",
                    )));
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
                if control == Previous && !self.second_half {
                    ui.shortcut.prev_page();
                }
                if control == Next && self.second_half {
                    ui.shortcut.next_page();
                }
                self.second_half = !self.second_half;
                ui.keys.drain_bar(&mut ui.shortcut, world);
                return;
            }
            ClearTarget => Effect::TargetCancel,
            ZoomIn | ZoomOut | TargetPanel => return,
            Action(button) => {
                ui.keys.run_macro_text_command(world, button.command());
                return;
            }
        };
        ui.apply_hooked(&Hooked { effects: vec![effect], handled: true }, world);
    }

    fn first_slot(&self, ui: &GameUi) -> usize {
        ui.shortcut.page as usize * killer_ui::shortcut::SLOTS + if self.second_half { 6 } else { 0 }
    }

    fn dragging(ui: &GameUi) -> bool {
        (Bag.active(ui) || Skills.active(ui) || Hero.active(ui)) && ui.keys.drag_icon(&ui.shortcut).is_some()
    }

    pub fn drop_slot(&self, l: Layout, ui: &GameUi, cursor: (f32, f32), scale: f32) -> Option<usize> {
        if !Self::dragging(ui) {
            return None;
        }
        let p = pos2(cursor.0, cursor.1) * (scale / l.density);
        let strip = Rect::from_center_size(l.dock().center(), l.shortcuts().size());
        if !strip.contains(p) {
            return None;
        }
        let cell = ((p.x - strip.left()) / 44.) as usize;
        (1..=6).contains(&cell).then(|| self.first_slot(ui) % 12 + cell - 1)
    }

    pub fn shortcuts(&self, ctx: &Context, l: Layout, scale: f32, ui: &GameUi, list: &mut DrawList) {
        let dragging = Self::dragging(ui);
        if (!dragging && self.busy(ui)) || ui.keys.hidden {
            return;
        }
        let p = painter(ctx);
        let strip =
            if dragging { Rect::from_center_size(l.dock().center(), l.shortcuts().size()) } else { l.shortcuts() };
        let unit = l.density / scale;
        for i in 0..8 {
            let c = strip.left_center() + vec2(22. + 44. * i as f32, 0.);
            let r = Rect::from_center_size(c, vec2(40., 40.));
            if i == 0 || i == 7 {
                let sign = if i == 0 { -1. } else { 1. };
                plate(&p, r, 10, INK, EDGE);
                let tip = c + vec2(sign * 4., -4.);
                p.add(Shape::line(
                    vec![tip - vec2(sign * 6., 6.), tip, tip - vec2(sign * 6., -6.)],
                    Stroke::new(1.7, GOLD),
                ));
                let page = format!("{}{}", ui.shortcut.page + 1, if self.second_half { "B" } else { "A" });
                label(&p, c + vec2(0., 10.), &page, 10., GOLD);
                continue;
            }
            let index = self.first_slot(ui) + i - 1;
            let held = self.held.is_some_and(|(_, h)| h == Slot(i - 1));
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
                label(&p, c, &(index % 12 + 1).to_string(), 12., Color::from_white_alpha(160));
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
        let card = l.target();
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
        let width = dock.width() / TABS.len() as f32;
        for (i, b) in TABS.into_iter().enumerate() {
            let c = pos2(dock.left() + (i as f32 + 0.5) * width, dock.center().y);
            let active = b.active(ui) || self.held.is_some_and(|(_, h)| h == b);
            if active {
                plate(&p, Rect::from_center_size(c, vec2(width - 6., DOCK - 6.)), 9, Color::from_rgb(86, 61, 34), GOLD);
            }
            icon(&p, c - vec2(0., 7.), b, if active { IVORY } else { GOLD }, 1.);
            label(&p, c + vec2(0., 11.), b.label(), 11., IVORY);
        }
        if self.busy(ui) {
            return;
        }
        let zoom = l.zoom();
        plate(&p, zoom, 12, INK, EDGE);
        p.line_segment([zoom.center_top() + vec2(0., 9.), zoom.center_bottom() - vec2(0., 9.)], Stroke::new(1., EDGE));
        for (button, offset) in [(ZoomOut, -22.), (ZoomIn, 22.)] {
            let at = zoom.center() + vec2(offset, 0.);
            let pen = Stroke::new(2., GOLD);
            if self.held.is_some_and(|(_, b)| b == button) {
                p.circle_filled(at, 17., Color::from_rgb(86, 61, 34));
            }
            p.line_segment([at - vec2(7., 0.), at + vec2(7., 0.)], pen);
            if button == ZoomIn {
                p.line_segment([at - vec2(0., 7.), at + vec2(0., 7.)], pen);
            }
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
        ToggleShot(_) | Consumed | Slot(_) | Previous | Next | ZoomIn | ZoomOut | ClearTarget | TargetPanel => {}
        Chat => {
            path(&[(-9., -7.), (9., -7.), (9., 5.), (0., 5.), (-5., 9.), (-5., 5.), (-9., 5.), (-9., -7.), (-8., -7.)])
        }
        Hero => {
            p.circle_stroke(at(0., -5.), 4., pen);
            path(&[(-8., 8.), (-7., 4.), (-3., 2.), (3., 2.), (7., 4.), (8., 8.), (-8., 8.)]);
        }
        Bag | Action(Button::Pickup) => {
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
        let top = if editing { 5. } else { (safe.height() - h) * 0.5 };
        let panel = Rect::from_min_size(pos2(safe.center().x + safe.width() * 0.03, top), vec2(w, h));
        let rh = ((h - 28.) / 3.).min(50.);
        let y = panel.center().y - rh * 1.5 - 6.;
        let rows = std::array::from_fn(|i| {
            Rect::from_min_size(pos2(panel.left() + 14., y + i as f32 * (rh + 6.)), vec2(w - 28., rh))
        });
        let side = (w * 0.8).min(if editing { h * 0.83 } else { h * 1.05 });
        let emblem = Rect::from_center_size(
            pos2(safe.left() + safe.width() * 0.27, panel.center().y - if editing { 4. } else { 17. }),
            vec2(side, side),
        );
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
}
impl Mobile {
    pub fn login_touch(
        &mut self,
        l: Layout,
        t: Touch,
        login: &mut LoginScreen,
    ) -> Option<killer_ui::lobby_login::LoginAction> {
        use killer_ui::lobby_login::LoginAction;
        let mut hit =
            LoginLayout::new(l.safe, self.editing).hit(pos2(t.location.x as f32, t.location.y as f32) / l.density);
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
    fn login_status(&mut self, p: &Painter, at: Pos2) {
        let Some(ip) = option_env!("KILLER_IOS_LOGIN_HOST")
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
            let focus = self.editing && login.focus == field;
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
        let pressed = self.login_press.is_some_and(|(_, h)| h == LoginHit::Submit);
        let submit = geometry.rows[2];
        plate(&p, submit, 6, if pressed { EDGE } else { GOLD }, IVORY);
        label(&p, submit.center(), if connecting { "Connecting…" } else { "Log in" }, 17., Color::from_rgb(33, 25, 18));
        if !self.editing {
            let options = geometry.options();
            self.login_status(&p, pos2(logo.center().x, options.center().y));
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
        Layout { safe: Rect::from_min_max(pos2(62., 0.), pos2(812., 381.)), density: 3. }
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
        assert!(!l.on_stick(touch(pos2(300., 180.), TouchPhase::Started)));
        assert!(l.on_stick(touch(l.stick(), TouchPhase::Started)));
    }

    #[test]
    fn controls_are_separate_and_tappable_in_landscape() {
        for (width, height) in [(568., 320.), (620., 340.), (667., 375.), (710., 375.), (750., 381.), (1024., 748.)] {
            let l = Layout { safe: Rect::from_min_size(Pos2::ZERO, vec2(width, height)), density: 2. };
            assert!(l.dock().width() / TABS.len() as f32 >= 44.);
            assert!(l.safe.contains_rect(l.zoom()) && !l.target().intersects(l.zoom()));
            for (dx, action) in [(-22., ZoomOut), (22., ZoomIn)] {
                let at = l.zoom().center() + vec2(dx, 0.);
                assert_eq!(l.hit(at, false, false), Some(action));
                assert_eq!(l.hit(at, false, true), None);
            }
            for (i, b) in TABS.into_iter().enumerate() {
                let p = l.dock().left_center() + vec2(l.dock().width() / TABS.len() as f32 * (i as f32 + 0.5), 0.);
                assert_eq!(l.hit(p, false, true), Some(b));
            }
            for b in Button::ALL {
                let (p, r) = l.action(b);
                assert!(l.safe.contains_rect(Rect::from_center_size(p, vec2(2. * r, 2. * r))));
                assert!(l.zoom().distance_to_pos(p) >= r + 4.);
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
            assert!(r.y >= 0 && (r.y + r.h) as f32 * unit < l.dock().top());
            assert_eq!(TABS.iter().filter(|tab| tab.active(&ui)).count(), 1);
        }
        m.activate(Board, &mut ui, &world, true);
        assert!(!m.busy(&ui));
        m.activate(Chat, &mut ui, &world, true);
        assert!(ui.chat_focused() && m.chat);
        m.activate(Chat, &mut ui, &world, true);
        assert!(!ui.chat_focused() && !m.chat);
    }

    #[test]
    fn dropping_an_item_on_the_second_half_registers_the_correct_game_slot() {
        let l = phone();
        let mut m = Mobile::default();
        let mut ui = fixture_ui((940, 420));
        let world = World::default();
        m.activate(Bag, &mut ui, &world, true);
        ui.shortcut.set_page(1);
        m.second_half = true;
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
        let point = l.dock().center() - vec2(110., 0.);
        let slot = m.drop_slot(l, &ui, (point.x, point.y), l.density);
        assert_eq!(slot, Some(6));
        ui.release_over(&world, slot);
        assert!(ui.keys.take_commands().iter().any(|c| matches!(
            c,
            crate::ui_keys::UiCommand::Net(killer_world::NetCommand::ShortcutReg { slot: 18, id: 5, .. })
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
        assert!(((radar.x + radar.w) as f32 * unit - (874. - GAP)).abs() <= 1.);
        assert!(l.stick().x < 100.);
        assert!(l.action(Button::Attack).0.x > 780.);
        assert!(l.action(Button::Pickup).0.x + 27. <= l.safe.right());
    }

    #[test]
    fn shortcuts_cover_both_halves_and_wrap() {
        let mut m = Mobile::default();
        let mut ui = fixture_ui((940, 420));
        let world = World::default();
        ui.shortcut.set_page(0);
        for (button, index) in [(Next, 6), (Next, 12), (Previous, 6), (Previous, 0), (Previous, 114), (Next, 0)] {
            m.activate(button, &mut ui, &world, false);
            assert_eq!(m.first_slot(&ui), index);
        }
    }
}
