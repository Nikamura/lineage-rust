//! The windows made of [`Form`]s: who waits for a party room, and those of a clan. Each is made when it is first opened.

use crate::ui_keys::KeyWindows;
use killer_ui::chat::InputKey;
use killer_ui::draw::DrawList;
use killer_ui::font::BitmapFont;
use killer_ui::form::{Form, FormEvent};
use killer_ui::window::{Desktop, Rect, Window, WindowId};
use killer_world::World;

pub const WAITING: WindowId = WindowId(0x30000);
pub const CLAN_MEMBER: WindowId = WindowId(0x30001);
pub const CLAN_RIGHTS: WindowId = WindowId(0x30002);
pub const CLAN_RANKS: WindowId = WindowId(0x30003);
pub const CLAN_INFO: WindowId = WindowId(0x30004);
pub const CLAN_WARS: WindowId = WindowId(0x30005);
pub const CLAN_CREST: WindowId = WindowId(0x30006);

#[derive(Default)]
pub struct FormWindows {
    forms: Vec<(WindowId, Form)>,
    pub waiting: crate::ui_party_waiting::Waiting,
    pub clan: crate::ui_clan::Clan,
}

impl FormWindows {
    pub fn owns(&self, id: WindowId) -> bool {
        self.form(id).is_some()
    }

    pub fn form(&self, id: WindowId) -> Option<&Form> {
        self.forms.iter().find(|(form, _)| *form == id).map(|(_, form)| form)
    }

    pub fn form_mut(&mut self, id: WindowId) -> Option<&mut Form> {
        self.forms.iter_mut().find(|(form, _)| *form == id).map(|(_, form)| form)
    }

    pub fn is_open(&self, id: WindowId, desktop: &Desktop) -> bool {
        self.owns(id) && desktop.window(id).is_some_and(|window| window.visible)
    }

    /// Shows the form in front, where its window last was.
    pub fn open(&mut self, id: WindowId, form: Form, desktop: &mut Desktop) {
        let (w, h) = form.size;
        if desktop.window(id).is_none() {
            let (x, y) = ((desktop.size.0 - w) / 2, (desktop.size.1 - h) / 2);
            desktop.windows.push(Window::new(id, Rect::new(x.max(0), y.max(0), w, h), form.grip()));
        }
        if let Some(window) = desktop.window_mut(id) {
            window.visible = true;
            (window.rect.w, window.rect.h) = (w, h);
        }
        desktop.bring_to_front(id);
        self.forms.retain(|(other, _)| *other != id);
        self.forms.push((id, form));
    }

    pub fn close(&mut self, id: WindowId, desktop: &mut Desktop) {
        if let Some(form) = self.form_mut(id) {
            form.blur();
        }
        if let Some(window) = desktop.window_mut(id) {
            window.visible = false;
        }
    }

    /// Closes the form and forgets what is in it.
    pub fn discard(&mut self, id: WindowId, desktop: &mut Desktop) {
        self.close(id, desktop);
        self.forms.retain(|(other, _)| *other != id);
    }

    /// The character has left the world: nothing that was open or asked is for the next one.
    pub fn reset(&mut self, desktop: &mut Desktop) {
        for id in self.forms.iter().map(|(id, _)| *id).collect::<Vec<_>>() {
            self.close(id, desktop);
        }
        *self = Self::default();
    }

    pub fn paint(&self, id: WindowId, list: &mut DrawList, (x, y): (i32, i32), font: &BitmapFont, alpha: f32) {
        if let Some(form) = self.form(id) {
            form.paint(list, x, y, font, alpha);
        }
    }

    pub fn wheel(&mut self, id: WindowId, x: i32, y: i32, delta: i32) -> bool {
        self.form_mut(id).is_some_and(|form| form.wheel(x, y, delta))
    }

    pub fn mouse_move(&mut self, x: i32, y: i32, desktop: &Desktop) {
        for (id, form) in &mut self.forms {
            if let Some(window) = desktop.window(*id).filter(|window| window.visible) {
                form.mouse_move(x - window.rect.x, y - window.rect.y);
            }
        }
    }

    pub fn mouse_up(&mut self, over: Option<(WindowId, i32, i32)>) -> Option<(WindowId, FormEvent)> {
        let mut event = None;
        for (id, form) in &mut self.forms {
            let (x, y) = over.filter(|(over, _, _)| over == id).map_or((i32::MIN / 2, i32::MIN / 2), |(_, x, y)| (x, y));
            if let Some(found) = form.mouse_up(x, y) {
                event = Some((*id, found));
            }
        }
        event
    }

    /// `None` when no form has the keyboard.
    pub fn key(&mut self, key: InputKey, desktop: &Desktop) -> Option<Option<(WindowId, FormEvent)>> {
        self.forms.iter_mut().filter(|(id, _)| desktop.window(*id).is_some_and(|window| window.visible)).find_map(|(id, form)| Some(form.key(key)?.map(|event| (*id, event))))
    }

    pub fn blur_outside(&mut self, over: Option<WindowId>) {
        for (id, form) in &mut self.forms {
            if over != Some(*id) {
                form.blur();
            }
        }
    }
}

impl KeyWindows {
    pub fn sysstring(&self, id: u32) -> String {
        self.sysstrings.get(&id).cloned().unwrap_or_default()
    }

    pub fn form_event(&mut self, id: WindowId, event: FormEvent, world: &World, desktop: &mut Desktop) {
        if event == FormEvent::Close {
            self.forms.close(id, desktop);
        } else if id == WAITING {
            self.waiting_event(event, world, desktop);
        } else {
            self.clan_event(id, event, world, desktop);
        }
    }

    pub fn forms_world_event(&mut self, event: &killer_world::WorldEvent, world: &World, desktop: &mut Desktop) {
        self.waiting_world_event(event, desktop);
        self.clan_world_event(event, world, desktop);
    }
}
