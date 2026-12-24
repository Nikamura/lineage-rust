//! Who waits for a party room, and inviting them to one.

use crate::ui_forms::WAITING;
use crate::ui_keys::KeyWindows;
use killer_platform::time::{Duration, Instant};
use killer_ui::form::{Back, CAPTION, Form, FormEvent, PLAIN, column};
use killer_ui::list_ctrl::{BigIcon, ColumnContract, ListCell, ListRow};
use killer_ui::party_room::{CLASS_ICON_SIZE, ROLE_LEADER, level_band};
use killer_ui::window::{Desktop, Rect, WindowId};
use killer_world::interlude_ex::InterludeCommand;
use killer_world::{NetCommand, World, WorldEvent};
use l2_net::game::interlude_party::WaitingPlayer;

const SIZE: (i32, i32) = (246, 466);
const BACK: Back = Back { texture: "L2UI_CH3.PartyMatchWnd.PartyMatch4_Back", rect: Rect::new(0, 20, 246, 446) };
const COLUMNS: &[ColumnContract] = &[column(120, 393, false), column(41, 391, true), column(71, 392, true)];
const PLAYERS: i32 = 500;
const TOP_LEVEL: i32 = 80;
/// The first number of the member list the server sends to somebody who has just made a room.
const ROOM_MADE: i32 = 1;
/// The client lets one refresh the list this often.
const REFRESH: Duration = Duration::from_secs(5);

const LIST: u32 = 1;
const MIN: u32 = 2;
const MAX: u32 = 3;
const SEARCH: u32 = 4;
const WHISPER: u32 = 5;
const INVITE: u32 = 6;
const REFRESH_LIST: u32 = 7;
const CLOSE: u32 = 8;

#[derive(Default)]
pub struct Waiting {
    players: Vec<WaitingPlayer>,
    asked: Option<Instant>,
    /// Who is invited as soon as the room being made exists.
    pub invite_after: Option<String>,
    /// Whose name goes into the chat line.
    pub whisper: Option<String>,
}

impl KeyWindows {
    pub fn open_waiting(&mut self, world: &World, desktop: &mut Desktop) {
        let mut form = Form::new(&self.sysstring(389), SIZE, BACK);
        let text = |id| self.sysstring(id);
        form.text(0, (10, 23), &text(1440), PLAIN);
        for (x, id) in [(13, 1035), (70, 1043), (130, 1044)] {
            form.text(0, (x, 50), &text(id), CAPTION);
        }
        let (min, max) = match self.room_levels(desktop) {
            Some(levels) => levels,
            None => killer_ui::party_match::create_levels(world.me.as_ref().map(|me| me.level)),
        };
        form.number(MIN, Rect::new(95, 48, 26, 17), min);
        form.number(MAX, Rect::new(155, 48, 26, 17), max);
        form.button(SEARCH, Rect::new(188, 45, 47, 21), &text(1310));
        form.list(LIST, Rect::new(7, 78, 232, 272), PLAYERS, COLUMNS, text);
        for (tag, x, y, id) in [(WHISPER, 16, 382, 1379), (INVITE, 90, 382, 1381), (REFRESH_LIST, 164, 382, 1380)] {
            form.button(tag, Rect::new(x, y, 66, 21), &text(id));
        }
        form.button(CLOSE, Rect::new(85, 437, 76, 23), &text(1364));
        self.forms.open(WAITING, form, desktop);
        self.ask_waiting();
    }

    fn room_levels(&self, desktop: &Desktop) -> Option<(i32, i32)> {
        self.in_party_room(desktop).then_some((self.party_room.info.min_level, self.party_room.info.max_level))
    }

    fn in_party_room(&self, desktop: &Desktop) -> bool {
        self.party_room.info.room_id > 0 && (self.minimized.room_icon_visible() || desktop.window(WindowId::PARTY_ROOM).is_some_and(|window| window.visible))
    }

    pub fn search_waiting(&mut self) {
        if self.forms.waiting.asked.is_none() {
            self.ask_waiting();
        }
    }

    fn ask_waiting(&mut self) {
        let Some(form) = self.forms.form_mut(WAITING) else { return };
        let min_level = form.number_of(MIN).unwrap_or(1).clamp(1, TOP_LEVEL);
        let max_level = form.number_of(MAX).unwrap_or(TOP_LEVEL).clamp(min_level, TOP_LEVEL);
        form.set_number(MIN, min_level);
        form.set_number(MAX, max_level);
        for tag in [SEARCH, REFRESH_LIST] {
            form.enable(tag, false);
        }
        self.forms.waiting.asked = Some(Instant::now());
        self.send(NetCommand::Interlude(InterludeCommand::PartyWaitingList { min_level, max_level }));
    }

    pub fn tick_waiting(&mut self, now: Instant, desktop: &Desktop) {
        if self.forms.waiting.asked.is_some_and(|asked| now.saturating_duration_since(asked) >= REFRESH) {
            self.forms.waiting.asked = None;
            self.waiting_buttons(desktop);
        }
    }

    fn waiting_buttons(&mut self, desktop: &Desktop) {
        let member = self.in_party_room(desktop) && self.party_room.role != ROLE_LEADER;
        let ready = self.forms.waiting.asked.is_none();
        let Some(form) = self.forms.form_mut(WAITING) else { return };
        let chosen = form.chosen(LIST).is_some();
        for (tag, enabled) in [(WHISPER, chosen), (INVITE, chosen && !member), (SEARCH, ready), (REFRESH_LIST, ready)] {
            form.enable(tag, enabled);
        }
    }

    fn chosen_waiting(&self) -> Option<WaitingPlayer> {
        self.forms.waiting.players.get(self.forms.form(WAITING)?.chosen(LIST)?).cloned()
    }

    pub fn waiting_event(&mut self, event: FormEvent, world: &World, desktop: &mut Desktop) {
        match event {
            FormEvent::Button(SEARCH | REFRESH_LIST) => self.search_waiting(),
            FormEvent::Button(CLOSE) => self.forms.close(WAITING, desktop),
            FormEvent::Button(WHISPER) | FormEvent::DoubleClick(LIST) => {
                self.forms.waiting.whisper = self.chosen_waiting().map(|player| player.name);
            }
            FormEvent::Button(INVITE) => {
                if let Some(player) = self.chosen_waiting() {
                    self.invite_waiting(player, world, desktop);
                }
            }
            _ => self.waiting_buttons(desktop),
        }
    }

    /// Somebody without a room makes one first that both may enter.
    fn invite_waiting(&mut self, player: WaitingPlayer, world: &World, desktop: &mut Desktop) {
        if self.in_party_room(desktop) {
            self.send(NetCommand::Interlude(InterludeCommand::AskJoinPartyRoom { name: player.name }));
            return;
        }
        let mine = world.me.as_ref().map_or(player.level, |me| me.level);
        let min_level = killer_ui::party_match::create_levels(Some(mine.min(player.level))).0;
        let max_level = killer_ui::party_match::create_levels(Some(mine.max(player.level))).1.max(mine).max(player.level);
        self.open_room_making(min_level, max_level, desktop);
        self.party_room_making.invites = true;
        self.forms.waiting.invite_after = Some(player.name);
    }

    pub fn waiting_world_event(&mut self, event: &WorldEvent, desktop: &mut Desktop) {
        match event {
            WorldEvent::PartyWaitingList(players) => {
                self.forms.waiting.players = players.clone();
                let rows = players.iter().map(row).collect();
                if let Some(form) = self.forms.form_mut(WAITING) {
                    form.set_rows(LIST, rows);
                }
                self.waiting_buttons(desktop);
            }
            WorldEvent::PartyRoomMember(list) => {
                // The list of a room somebody else made has another number, and shows another leader.
                if list.header[0] == ROOM_MADE
                    && self.party_room.role == ROLE_LEADER
                    && let Some(name) = self.forms.waiting.invite_after.take() {
                    self.send(NetCommand::Interlude(InterludeCommand::AskJoinPartyRoom { name }));
                }
                self.waiting_buttons(desktop);
            }
            WorldEvent::PartyMatchDetail(_) | WorldEvent::ManagePartyRoomMember(_) | WorldEvent::ClosePartyRoom => self.waiting_buttons(desktop),
            _ => {}
        }
    }
}

fn row(player: &WaitingPlayer) -> ListRow {
    let icon = killer_ui::class_icon::texture(player.class_id).map(|texture| BigIcon { texture: texture.into(), w: CLASS_ICON_SIZE, h: CLASS_ICON_SIZE });
    let class = ListCell { text: player.class_id.to_string(), text_enabled: false, big_icon: icon, ..ListCell::default() };
    ListRow { cells: vec![ListCell::text(&player.name), class, ListCell::text(&level_band(player.level))] }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_keys::UiCommand;
    use l2_net::game::{PartyMatchDetail, PartyRoomMember, PartyRoomMemberEntry};

    fn sent(keys: &mut KeyWindows) -> Vec<InterludeCommand> {
        let net = |command| match command {
            UiCommand::Net(NetCommand::Interlude(command)) => Some(command),
            _ => None,
        };
        keys.take_commands().into_iter().filter_map(net).collect()
    }

    fn setup() -> (KeyWindows, Desktop, World) {
        let keys = KeyWindows::new(&std::collections::HashMap::new(), false);
        let mut desktop = Desktop::new((1280, 800));
        keys.install(&mut desktop, &killer_ui::ini::WindowsInfo::from_ini(&killer_ui::ini::parse_ini("")), (1280, 800));
        (keys, desktop, World { me: Some(crate::ui2d::tests::me()), ..World::default() })
    }

    fn room() -> WorldEvent {
        WorldEvent::PartyMatchDetail(PartyMatchDetail { id: 7, max_members: 12, min_level: 1, max_level: 80, loot_type: 0, location: 0, title: "Room".into() })
    }

    const JOINED: i32 = 0;
    const SHOWN_AGAIN: i32 = 2;

    /// The members the server lists: the player, and somebody who leads the room if the player doesn't.
    fn members(mode: i32, role: i32) -> WorldEvent {
        let me = PartyRoomMemberEntry { id: 1, name: "Me".into(), values: [0, 60, 0, role] };
        let other = PartyRoomMemberEntry { id: 2, name: "Other".into(), values: [0, 60, 0, ROLE_LEADER] };
        let entries: Vec<_> = if role == ROLE_LEADER { vec![me] } else { vec![other, me] };
        WorldEvent::PartyRoomMember(PartyRoomMember { header: [mode, entries.len() as i32], entries })
    }

    #[test]
    fn somebody_waiting_is_found_and_invited_to_the_room() {
        let (mut keys, mut desktop, world) = setup();
        keys.world_event(&room(), &mut desktop, &world);
        keys.world_event(&members(ROOM_MADE, ROLE_LEADER), &mut desktop, &world);
        keys.open_waiting(&world, &mut desktop);
        assert_eq!(sent(&mut keys), [InterludeCommand::PartyWaitingList { min_level: 1, max_level: 80 }]);
        keys.waiting_event(FormEvent::Button(SEARCH), &world, &mut desktop);
        assert_eq!(sent(&mut keys), [], "one request in five seconds");
        keys.tick_waiting(Instant::now() + REFRESH, &desktop);
        keys.waiting_event(FormEvent::Button(SEARCH), &world, &mut desktop);
        assert_eq!(sent(&mut keys).len(), 1);

        let players = ["Anna", "Boris"].map(|name| WaitingPlayer { name: name.into(), class_id: 0, level: 60 });
        keys.world_event(&WorldEvent::PartyWaitingList(players.to_vec()), &mut desktop, &world);
        assert!(!keys.forms.form(WAITING).unwrap().is_enabled(INVITE), "nobody is chosen");
        keys.forms.form_mut(WAITING).unwrap().select_row(LIST, 1);
        keys.waiting_event(FormEvent::Row(LIST), &world, &mut desktop);
        assert!(keys.forms.form(WAITING).unwrap().is_enabled(INVITE));
        keys.waiting_event(FormEvent::Button(INVITE), &world, &mut desktop);
        assert_eq!(sent(&mut keys), [InterludeCommand::AskJoinPartyRoom { name: "Boris".into() }]);
        keys.waiting_event(FormEvent::Button(WHISPER), &world, &mut desktop);
        assert_eq!(keys.forms.waiting.whisper.as_deref(), Some("Boris"));
    }

    #[test]
    fn who_has_no_room_makes_one_and_the_invitation_follows() {
        let (mut keys, mut desktop, world) = setup();
        keys.open_waiting(&world, &mut desktop);
        keys.world_event(&WorldEvent::PartyWaitingList(vec![WaitingPlayer { name: "Anna".into(), class_id: 0, level: 60 }]), &mut desktop, &world);
        sent(&mut keys);
        keys.forms.form_mut(WAITING).unwrap().select_row(LIST, 0);
        keys.waiting_event(FormEvent::Button(INVITE), &world, &mut desktop);
        assert!(desktop.window(WindowId::PARTY_ROOM_MAKING).unwrap().visible);
        let data = keys.party_room_making.data();
        assert!(data.min_level <= world.me.as_ref().unwrap().level && data.max_level >= 60, "both may enter: {data:?}");
        assert_eq!(sent(&mut keys), []);
        for event in [room(), members(JOINED, 0)] {
            keys.world_event(&event, &mut desktop, &world);
        }
        assert_eq!(sent(&mut keys), [], "somebody else's room, whose invitation came first");
        keys.world_event(&WorldEvent::ClosePartyRoom, &mut desktop, &world);
        for event in [room(), members(ROOM_MADE, ROLE_LEADER)] {
            keys.world_event(&event, &mut desktop, &world);
        }
        assert_eq!(sent(&mut keys), [InterludeCommand::AskJoinPartyRoom { name: "Anna".into() }]);
        keys.world_event(&members(ROOM_MADE, ROLE_LEADER), &mut desktop, &world);
        assert_eq!(sent(&mut keys), [], "only once");
    }

    #[test]
    fn a_leader_who_opens_the_room_again_may_still_invite() {
        let (mut keys, mut desktop, world) = setup();
        for (role, may) in [(ROLE_LEADER, true), (0, false), (2, false)] {
            for event in [room(), members(SHOWN_AGAIN, role)] {
                keys.world_event(&event, &mut desktop, &world);
            }
            assert_eq!(keys.party_room.role, role);
            keys.open_waiting(&world, &mut desktop);
            keys.world_event(&WorldEvent::PartyWaitingList(vec![WaitingPlayer { name: "Anna".into(), class_id: 0, level: 60 }]), &mut desktop, &world);
            keys.forms.form_mut(WAITING).unwrap().select_row(LIST, 0);
            keys.waiting_event(FormEvent::Row(LIST), &world, &mut desktop);
            assert_eq!(keys.forms.form(WAITING).unwrap().is_enabled(INVITE), may, "role {role}");
        }
    }

    #[test]
    fn leaving_the_world_forgets_the_forms() {
        let (mut keys, mut desktop, world) = setup();
        keys.open_waiting(&world, &mut desktop);
        keys.forms.waiting.invite_after = Some("Anna".into());
        keys.forms.reset(&mut desktop);
        assert!(!desktop.window(WAITING).unwrap().visible && !keys.forms.owns(WAITING));
        assert!(keys.forms.waiting.invite_after.is_none() && keys.forms.waiting.asked.is_none());
    }
}
