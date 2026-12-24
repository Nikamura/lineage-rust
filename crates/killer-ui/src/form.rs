//! A window put together from the usual parts: texts, buttons, check boxes, fields for a number, combo boxes and lists.
//!
//! For the windows Interlude added, which C4 has no counterpart of. Every part has a tag, and the window's owner acts on
//! the events the form reports. Coordinates are those of the installed client's `Interface.xdat`.

use crate::button::{CheckBox, TextButton};
use crate::chat::{InputKey, TextInput};
use crate::color::{Argb, TEXT};
use crate::combo::ComboBox;
use crate::draw::DrawList;
use crate::font::BitmapFont;
use crate::frame::FrameCtrl;
use crate::frame_contract::{FrameContract, FrameHit, FrameTitle};
use crate::list_ctrl::{ColumnContract, ListContract, ListCtrl, ListRow, TAB_TEXTURES};
use crate::window::Rect;

/// Captions, values and headings in the installed client's windows.
pub const CAPTION: Argb = Argb(0xFFBB_B3BB);
pub const VALUE: Argb = Argb(0xFFB0_9B78);
pub const PLAIN: Argb = Argb(0xFFDC_DCDC);
const FIELD_BACK: Argb = Argb(0xC000_0000);
const FIELD_EDGE: Argb = Argb(0xFF6B_6455);
const WIDE_BUTTON: [&str; 2] = ["L2UI_CH3.Button.Btn1_normal", "L2UI_CH3.Button.Btn1_normalOn"];
const SMALL_BUTTON: [&str; 2] = ["L2UI_CH3.Button.SmallButton2", "L2UI_CH3.Button.SmallButton2_down"];
const NARROW_BUTTON: [&str; 2] = ["L2UI_CH3.Button.SmallButton1", "L2UI_CH3.Button.SmallButton1_down"];
const ROW_HEIGHT: i32 = 17;
const HEADER_HEIGHT: i32 = 19;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub tag: u32,
    pub at: (i32, i32),
    pub text: String,
    pub color: Argb,
    pub align: Align,
}

#[derive(Debug, Clone)]
pub struct Field {
    pub tag: u32,
    pub rect: Rect,
    pub input: TextInput,
    pub max_len: usize,
    pub digits: bool,
}

#[derive(Debug, Clone)]
pub struct List {
    pub tag: u32,
    pub ctrl: ListCtrl,
    labels: Vec<String>,
}

/// What a picture of the window shows, with its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Back {
    pub texture: &'static str,
    pub rect: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormEvent {
    Close,
    Button(u32),
    Check(u32),
    Combo(u32),
    /// A row was chosen, or none.
    Row(u32),
    DoubleClick(u32),
    Enter(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Close,
    Button(usize),
    Check(usize),
    Field(usize),
    Combo(usize),
    List(usize),
}

#[derive(Debug, Clone)]
pub struct Form {
    pub size: (i32, i32),
    pub back: Back,
    pub frame: FrameCtrl,
    contract: FrameContract,
    pub texts: Vec<Text>,
    pub buttons: Vec<(u32, TextButton)>,
    pub checks: Vec<(u32, CheckBox)>,
    pub fields: Vec<Field>,
    pub combos: Vec<(u32, ComboBox)>,
    pub lists: Vec<List>,
    pub focus: Option<usize>,
    pressed: Option<Part>,
}

pub const fn column(width: i32, sysstring: i32, numeric: bool) -> ColumnContract {
    ColumnContract { width, height: HEADER_HEIGHT, sysstring, flag_c: 1, flag_10: numeric as u32, textures: TAB_TEXTURES }
}

impl Form {
    pub fn new(title: &str, size: (i32, i32), back: Back) -> Form {
        let contract = FrameContract {
            rect: Rect::new(0, 0, size.0, 20),
            id: 0,
            mode: crate::frame::FrameMode::Title,
            title: FrameTitle::None,
            close_button: true,
            minimize_button: false,
        };
        Form {
            size,
            back,
            frame: FrameCtrl::titled(title, true),
            contract,
            texts: Vec::new(),
            buttons: Vec::new(),
            checks: Vec::new(),
            fields: Vec::new(),
            combos: Vec::new(),
            lists: Vec::new(),
            focus: None,
            pressed: None,
        }
    }

    pub fn grip(&self) -> Rect {
        Rect::new(0, 0, self.size.0, 20)
    }

    pub fn text(&mut self, tag: u32, at: (i32, i32), text: &str, color: Argb) {
        self.texts.push(Text { tag, at, text: text.into(), color, align: Align::Left });
    }

    pub fn centered(&mut self, tag: u32, at: (i32, i32), text: &str, color: Argb) {
        self.texts.push(Text { tag, at, text: text.into(), color, align: Align::Center });
    }

    /// The width picks the picture: the client has buttons 47, 66 and 76 wide.
    pub fn button(&mut self, tag: u32, rect: Rect, label: &str) {
        let [normal, down] = match rect.w {
            ..=50 => NARROW_BUTTON,
            51..=66 => SMALL_BUTTON,
            _ => WIDE_BUTTON,
        };
        self.buttons.push((tag, TextButton::new(rect, normal, down, label)));
    }

    pub fn check(&mut self, tag: u32, rect: Rect, label: &str) {
        self.checks.push((tag, CheckBox::new(rect, label)));
    }

    pub fn number(&mut self, tag: u32, rect: Rect, value: i32) {
        self.fields.push(Field { tag, rect, input: TextInput::new(&value.to_string()), max_len: 2, digits: true });
    }

    pub fn combo(&mut self, tag: u32, rect: Rect, entries: Vec<String>) {
        self.combos.push((tag, ComboBox::new(rect, entries, 13)));
    }

    pub fn list(&mut self, tag: u32, rect: Rect, capacity: i32, columns: &'static [ColumnContract], text: impl Fn(u32) -> String) {
        let mut child = crate::party_room::ROOM_LIST_CHILD;
        child.rect = rect;
        let mut ctrl = ListCtrl::from_contract(&ListContract { child, columns });
        ctrl.rows_visible = (rect.h - HEADER_HEIGHT) / ROW_HEIGHT;
        ctrl.capacity = capacity;
        ctrl.max_columns = columns.len() as i32;
        let labels = columns.iter().map(|column| u32::try_from(column.sysstring).map(&text).unwrap_or_default()).collect();
        self.lists.push(List { tag, ctrl, labels });
    }

    pub fn set_text(&mut self, tag: u32, text: &str) {
        if let Some(found) = self.texts.iter_mut().find(|t| t.tag == tag) {
            found.text = text.into();
        }
    }

    pub fn shown_text(&self, tag: u32) -> &str {
        self.texts.iter().find(|t| t.tag == tag).map_or("", |t| t.text.as_str())
    }

    pub fn enable(&mut self, tag: u32, enabled: bool) {
        for (_, button) in self.buttons.iter_mut().filter(|(t, _)| *t == tag) {
            button.enabled = enabled;
        }
    }

    pub fn is_enabled(&self, tag: u32) -> bool {
        self.buttons.iter().any(|(t, button)| *t == tag && button.enabled)
    }

    pub fn checked(&self, tag: u32) -> bool {
        self.checks.iter().any(|(t, check)| *t == tag && check.checked)
    }

    pub fn set_check(&mut self, tag: u32, checked: bool) {
        for (_, check) in self.checks.iter_mut().filter(|(t, _)| *t == tag) {
            check.checked = checked;
        }
    }

    pub fn enable_check(&mut self, tag: u32, enabled: bool) {
        for (_, check) in self.checks.iter_mut().filter(|(t, _)| *t == tag) {
            check.enabled = enabled;
        }
    }

    pub fn number_of(&self, tag: u32) -> Option<i32> {
        self.fields.iter().find(|field| field.tag == tag)?.input.text.parse().ok()
    }

    pub fn set_number(&mut self, tag: u32, value: i32) {
        if let Some(field) = self.fields.iter_mut().find(|field| field.tag == tag) {
            field.input = TextInput::new(&value.to_string());
        }
    }

    pub fn combo_choice(&self, tag: u32) -> Option<usize> {
        self.combos.iter().find(|(t, _)| *t == tag).and_then(|(_, combo)| usize::try_from(combo.selected).ok())
    }

    pub fn set_combo(&mut self, tag: u32, entries: Vec<String>, selected: i32) {
        if let Some((_, combo)) = self.combos.iter_mut().find(|(t, _)| *t == tag) {
            combo.lose_focus();
            combo.entries = entries;
            combo.selected = selected;
        }
    }

    fn list_of(&self, tag: u32) -> Option<&ListCtrl> {
        self.lists.iter().find(|list| list.tag == tag).map(|list| &list.ctrl)
    }

    /// The new rows from the top, with nothing chosen.
    pub fn set_rows(&mut self, tag: u32, rows: Vec<ListRow>) {
        if let Some(list) = self.lists.iter_mut().find(|list| list.tag == tag) {
            list.ctrl.clear();
            for row in rows {
                list.ctrl.add_item(row);
            }
        }
    }

    pub fn select_row(&mut self, tag: u32, index: usize) {
        if let Some(list) = self.lists.iter_mut().find(|list| list.tag == tag) {
            list.ctrl.select(index as i32);
        }
    }

    /// Which of the rows given to `set_rows` is chosen, wherever sorting has put it.
    pub fn chosen(&self, tag: u32) -> Option<usize> {
        self.list_of(tag)?.selected_origin()
    }

    fn part_at(&self, x: i32, y: i32) -> Option<Part> {
        if let Some(open) = self.combos.iter().position(|(_, combo)| combo.open && combo.expanded_rect().contains(x, y)) {
            return Some(Part::Combo(open));
        }
        if self.contract.hit(&self.frame, (0, 0), (x, y)) == Some(FrameHit::Close) {
            return Some(Part::Close);
        }
        let button = self.buttons.iter().position(|(_, button)| button.enabled && button.contains(x, y)).map(Part::Button);
        let check = || self.checks.iter().position(|(_, check)| check.enabled && check.contains(x, y)).map(Part::Check);
        let field = || self.fields.iter().position(|field| field.rect.contains(x, y)).map(Part::Field);
        let combo = || self.combos.iter().position(|(_, combo)| combo.enabled && combo.rect.contains(x, y)).map(Part::Combo);
        let list = || self.lists.iter().position(|list| list.ctrl.rect.contains(x, y)).map(Part::List);
        button.or_else(check).or_else(field).or_else(combo).or_else(list)
    }

    /// True when the press is on nothing in particular, so the window may be dragged by it.
    pub fn mouse_down(&mut self, x: i32, y: i32) -> bool {
        let part = self.part_at(x, y);
        self.pressed = part;
        self.focus = None;
        for (index, (_, combo)) in self.combos.iter_mut().enumerate() {
            if part != Some(Part::Combo(index)) {
                combo.lose_focus();
            }
        }
        match part {
            Some(Part::Field(index)) => {
                self.focus = Some(index);
                let input = &mut self.fields[index].input;
                input.anchor = None;
                input.cursor = input.text.chars().count();
            }
            Some(Part::List(index)) => {
                self.lists[index].ctrl.mouse_down(x, y);
            }
            Some(Part::Combo(index)) => self.combos[index].1.mouse_move(x, y),
            _ => {}
        }
        part.is_none()
    }

    pub fn mouse_move(&mut self, x: i32, y: i32) {
        for (_, combo) in &mut self.combos {
            combo.mouse_move(x, y);
        }
        for list in &mut self.lists {
            list.ctrl.mouse_move(x, y);
        }
    }

    pub fn mouse_up(&mut self, x: i32, y: i32) -> Option<FormEvent> {
        let pressed = self.pressed.take()?;
        if let Part::List(index) = pressed {
            let list = &mut self.lists[index];
            let on_header = list.ctrl.child_at(x, y).is_some();
            list.ctrl.mouse_up(x, y);
            return (!on_header).then_some(FormEvent::Row(list.tag));
        }
        if self.part_at(x, y) != Some(pressed) {
            return None;
        }
        Some(match pressed {
            Part::Close => FormEvent::Close,
            Part::Button(index) => FormEvent::Button(self.buttons[index].0),
            Part::Check(index) => {
                self.checks[index].1.mouse_down();
                FormEvent::Check(self.checks[index].0)
            }
            Part::Combo(index) => {
                let (tag, combo) = &mut self.combos[index];
                combo.mouse_move(x, y);
                combo.mouse_down()?;
                FormEvent::Combo(*tag)
            }
            Part::Field(_) | Part::List(_) => return None,
        })
    }

    pub fn double_click(&mut self, x: i32, y: i32) -> Option<FormEvent> {
        let list = self.lists.iter_mut().find(|list| list.ctrl.hit(x, y) >= 0)?;
        list.ctrl.double_click(x, y);
        list.ctrl.left_held = false;
        Some(FormEvent::DoubleClick(list.tag))
    }

    pub fn wheel(&mut self, x: i32, y: i32, delta: i32) -> bool {
        let Some(list) = self.lists.iter_mut().find(|list| list.ctrl.rect.contains(x, y)) else { return false };
        list.ctrl.wheel(delta as i16);
        true
    }

    /// `None` when no field of the form has the keyboard.
    pub fn key(&mut self, key: InputKey) -> Option<Option<FormEvent>> {
        let field = &mut self.fields[self.focus?];
        match key {
            InputKey::Escape => self.focus = None,
            InputKey::Enter => return Some(Some(FormEvent::Enter(field.tag))),
            InputKey::Char(c) if field.digits && !c.is_ascii_digit() || field.input.text.chars().count() >= field.max_len && !c.is_control() => {}
            key => {
                field.input.key(key);
            }
        }
        Some(None)
    }

    pub fn blur(&mut self) {
        self.focus = None;
        for (_, combo) in &mut self.combos {
            combo.lose_focus();
        }
    }

    pub fn paint(&self, list: &mut DrawList, x: i32, y: i32, font: &BitmapFont, alpha: f32) {
        let Back { texture, rect } = self.back;
        list.draw_texture(x + rect.x, y + rect.y, rect.w, rect.h, 0, 0, rect.w, rect.h, texture, alpha);
        self.contract.paint(&self.frame, list, (x, y), font, alpha);
        for text in &self.texts {
            let left = match text.align {
                Align::Left => text.at.0,
                Align::Center => text.at.0 - font.measure(&text.text) as i32 / 2,
            };
            list.draw_text_clipped(x + left, y + text.at.1, self.size.0 - 8 - left, text.color, &text.text, font);
        }
        for part in &self.lists {
            let rect = part.ctrl.rect;
            let mut body = DrawList { capture_text: list.capture_text, transparent: list.transparent, ..Default::default() };
            part.ctrl.paint(&mut body, (x, y), font);
            part.ctrl.paint_header(&mut body, (x, y), font, &|id| {
                part.ctrl.columns.iter().position(|column| column.sysstring == id).map(|index| part.labels[index].clone())
            });
            list.append_clipped(body, rect.offset(x, y));
        }
        for (_, check) in &self.checks {
            check.paint(list, x, y, font);
        }
        for (index, field) in self.fields.iter().enumerate() {
            let Rect { x: fx, y: fy, w, h } = field.rect.offset(x, y);
            list.draw_fill(fx, fy, w, h, FIELD_EDGE);
            list.draw_fill(fx + 1, fy + 1, w - 2, h - 2, FIELD_BACK);
            list.draw_text_clipped(fx + 4, fy + 3, w - 5, TEXT, &field.input.text, font);
            if self.focus == Some(index) {
                let before: String = field.input.text.chars().take(field.input.cursor).collect();
                list.draw_vline(fx + 4 + font.measure(&before) as i32, fy + 3, h - 6, TEXT);
            }
        }
        for (index, (_, button)) in self.buttons.iter().enumerate() {
            button.paint(list, x, y, self.pressed == Some(Part::Button(index)), font);
        }
        // An open list of a combo box lies over everything below it.
        for (index, (_, combo)) in self.combos.iter().enumerate() {
            combo.paint(list, (x, y), font, combo.open, self.pressed == Some(Part::Combo(index)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::list_ctrl::ListCell;

    const COLUMNS: &[ColumnContract] = &[column(100, 393, false), column(60, 392, true)];

    fn form() -> Form {
        let mut form = Form::new("Form", (240, 400), Back { texture: "back", rect: Rect::new(0, 20, 240, 380) });
        form.button(1, Rect::new(10, 40, 76, 23), "Go");
        form.check(2, Rect::new(10, 70, 100, 14), "Right");
        form.number(3, Rect::new(10, 90, 26, 17), 5);
        form.combo(4, Rect::new(10, 110, 100, 19), vec!["a".into(), "b".into()]);
        form.list(5, Rect::new(10, 140, 200, 100), 50, COLUMNS, |id| format!("s{id}"));
        let row = |name: &str| ListRow { cells: vec![ListCell::text(name), ListCell::text("1")] };
        form.set_rows(5, vec![row("Zoe"), row("Ana")]);
        form
    }

    fn click(form: &mut Form, x: i32, y: i32) -> Option<FormEvent> {
        form.mouse_down(x, y);
        form.mouse_up(x, y)
    }

    #[test]
    fn every_part_reports_its_tag() {
        let mut form = form();
        assert_eq!(click(&mut form, 20, 50), Some(FormEvent::Button(1)));
        assert_eq!(click(&mut form, 20, 75), Some(FormEvent::Check(2)));
        assert!(form.checked(2));
        assert_eq!(click(&mut form, 240 - 18, 8), Some(FormEvent::Close));
        assert!(form.mouse_down(150, 55), "an empty place drags the window");
        assert_eq!(form.mouse_up(20, 50), None);
        form.mouse_down(20, 50);
        assert_eq!(form.mouse_up(150, 55), None, "released elsewhere");
        form.enable(1, false);
        assert_eq!(click(&mut form, 20, 50), None);
    }

    #[test]
    fn the_chosen_row_is_known_after_sorting() {
        let mut form = form();
        assert_eq!(form.chosen(5), None);
        assert_eq!(click(&mut form, 30, 140 + 19 + 5), Some(FormEvent::Row(5)));
        assert_eq!(form.chosen(5), Some(0));
        click(&mut form, 30, 145);
        assert_eq!(click(&mut form, 30, 140 + 19 + 5), Some(FormEvent::Row(5)));
        assert_eq!(form.chosen(5), Some(1), "Ana stands first now");
        click(&mut form, 30, 230);
        assert_eq!(form.chosen(5), None);
    }

    #[test]
    fn a_number_field_takes_two_digits_while_it_has_the_keyboard() {
        let mut form = form();
        assert!(form.key(InputKey::Char('7')).is_none());
        click(&mut form, 20, 95);
        for key in [InputKey::Char('x'), InputKey::Char('4'), InputKey::Char('9')] {
            assert_eq!(form.key(key), Some(None));
        }
        assert_eq!(form.number_of(3), Some(54));
        assert_eq!(form.key(InputKey::Enter), Some(Some(FormEvent::Enter(3))));
        form.key(InputKey::Escape);
        assert!(form.key(InputKey::Char('1')).is_none());
    }

    #[test]
    fn a_combo_opens_and_picks() {
        let mut form = form();
        form.set_combo(4, vec!["a".into(), "b".into()], 0);
        assert_eq!(click(&mut form, 20, 115), None);
        assert!(form.combos[0].1.open);
        let list = form.combos[0].1.expanded_rect();
        assert_eq!(click(&mut form, 20, list.y + list.h - 4), Some(FormEvent::Combo(4)));
        assert_eq!(form.combo_choice(4), Some(1));
    }
}
