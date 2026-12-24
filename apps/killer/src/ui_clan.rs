//! The clan windows Interlude added: ranks and their rights, one member, wars, units and skills, and the crests.

use crate::ui_forms::{CLAN_CREST, CLAN_INFO, CLAN_MEMBER, CLAN_RANKS, CLAN_RIGHTS, CLAN_WARS};
use crate::ui_keys::KeyWindows;
use killer_ui::form::{Back, CAPTION, Form, FormEvent, PLAIN, VALUE, column};
use killer_ui::list_ctrl::{ColumnContract, ListCell, ListRow};
use killer_ui::pledge::PledgeButton;
use killer_ui::window::{Desktop, Rect};
use killer_world::interlude_ex::InterludeCommand;
use killer_world::{Dialog, NetCommand, World, WorldEvent};
use l2_net::game::interlude_clan::{ClanEvent, MemberInfo, MemberPower, right};

const SIZE: (i32, i32) = (256, 404);
const CLOSE_RECT: Rect = Rect::new(90, 373, 76, 23);
const LEADER: u32 = 342;
const NONE: u32 = 27;
const RANKS: i32 = 9;
const ACADEMY_RANK: i32 = 9;
const ACADEMY: i32 = -1;
/// What an academy member may be allowed: the warehouse, and going through and using the clan hall and the castle.
const ACADEMY_RIGHTS: [u32; 5] = [3, 10, 11, 15, 18];
/// The boxes from bit 1 on, as the installed client has them: where, and the text.
const RIGHTS: [(i32, i32, u32); 22] = [
    (30, 59, 330), (30, 79, 1344), (30, 99, 1346), (30, 119, 1348), (30, 139, 1210),
    (150, 59, 338), (150, 79, 1326), (150, 99, 1347), (150, 119, 1349),
    (30, 185, 1352), (30, 205, 1354), (30, 225, 1356), (150, 185, 1353), (150, 205, 1355),
    (30, 269, 1352), (30, 289, 1358), (30, 309, 1360), (30, 329, 1354), (150, 269, 1353), (150, 289, 1359), (150, 309, 1361), (150, 329, 1355),
];
/// A box for a whole group: its place, its text, and its first and last bit.
const GROUPS: [(i32, i32, u32, u32, u32); 3] = [(16, 41, 1377, 1, 9), (16, 165, 1351, 10, 14), (16, 252, 1357, 15, 22)];
const GROUP: u32 = 100;
const RANK_COLUMNS: &[ColumnContract] = &[column(153, 1328, false), column(60, 346, true)];
const WAR_COLUMNS: &[ColumnContract] = &[column(145, 1210, false), column(91, 1432, false)];
const UNIT_COLUMNS: &[ColumnContract] = &[column(128, 393, false), column(110, LEADER as i32, false)];
const SKILL_COLUMNS: &[ColumnContract] = &[column(188, 1370, false), column(50, 88, true)];

const CLOSE: u32 = 200;
const APPLY: u32 = 201;
const CHANGE_RANK: u32 = 202;
const RANK: u32 = 203;
const INVITE: u32 = 204;
const TITLE: u32 = 205;
const DISMISS: u32 = 206;
const LIST: u32 = 207;
const UNIT_LIST: u32 = 208;
const EDIT: u32 = 209;
const DECLARED: u32 = 210;
const UNDER_ATTACK: u32 = 211;
const DECLARE_WAR: u32 = 212;
const END_WAR: u32 = 213;
const SKILLS: u32 = 214;
const HEADING: u32 = 215;
const SET_CREST: u32 = 216;
const DELETE_CREST: u32 = 217;
const SET_INSIGNIA: u32 = 218;
const DELETE_INSIGNIA: u32 = 219;

#[derive(Default)]
pub struct Clan {
    /// Whose rank and rights are shown.
    member: Option<MemberInfo>,
    /// Waits for the answer before its window opens.
    asked_rights: Option<String>,
    asked_member: Option<String>,
    /// The rank the server was asked about. Its answer doesn't name the rank, so there is one request at a time.
    asked_rank: Option<i32>,
    /// The rank chosen last while that answer is on its way.
    next_rank: Option<i32>,
    /// The rank whose rights are being changed, and those the server has for it.
    rank: i32,
    rights: i32,
    /// The open page of the wars, and its clans.
    under_attack: bool,
    wars: Vec<String>,
    /// The player and the clan all of this belongs to.
    owner: Option<(i32, i32)>,
}

const fn back(texture: &'static str) -> Back {
    Back { texture, rect: Rect::new(0, 20, SIZE.0, SIZE.1 - 20) }
}

fn rank_of_unit(unit: i32) -> i32 {
    match unit {
        ACADEMY => ACADEMY_RANK,
        0 => 6,
        ..1000 => 7,
        _ => 8,
    }
}

fn unit_sysstring(unit: i32) -> u32 {
    match unit {
        0 => 1399,
        100 => 1400,
        200 => 1401,
        1001 => 1402,
        1002 => 1403,
        2001 => 1404,
        2002 => 1405,
        ACADEMY => 1419,
        _ => 1415,
    }
}

impl KeyWindows {
    fn rank_name(&self, rank: i32) -> String {
        if (1..=RANKS).contains(&rank) { self.sysstring(1405 + rank as u32) } else { rank.to_string() }
    }

    fn clan_leader(&self, world: &World) -> bool {
        world.me.as_ref().is_some_and(|me| killer_ui::empower::may_authorize(me.relation))
    }

    fn clan_right(&self, bit: u32, world: &World) -> bool {
        self.clan_leader(world) || world.social.clan_rights & right(bit) != 0
    }

    fn clan(&mut self, command: InterludeCommand) {
        self.send(NetCommand::Interlude(command));
    }

    fn clan_form(&self, title: &str, texture: &'static str) -> Form {
        Form::new(title, SIZE, back(texture))
    }

    /// What was opened or asked in another clan, or by another character, is of no use in this one.
    pub fn sync_clan_forms(&mut self, world: &World, desktop: &mut Desktop) {
        let owner = world.me.as_ref().map(|me| (me.object_id, world.social.clan_id));
        if self.forms.clan.owner != owner {
            for id in [CLAN_MEMBER, CLAN_RIGHTS, CLAN_RANKS, CLAN_INFO, CLAN_WARS, CLAN_CREST] {
                self.forms.discard(id, desktop);
            }
            self.forms.clan = Clan { owner, ..Clan::default() };
        }
    }

    /// The buttons of the clan page that C4 doesn't have, or that do something else here. False for the others.
    pub fn clan_button(&mut self, button: PledgeButton, world: &World, desktop: &mut Desktop) -> bool {
        if !self.pledge.interlude {
            return false;
        }
        self.sync_clan_forms(world, desktop);
        let me = || world.me.as_ref().map(|me| me.name.clone());
        let selected = self.pledge.selected.and_then(|index| self.pledge.members.get(index)).map(|member| member.name.clone());
        match button {
            PledgeButton::MemberInfo => {
                if let Some(name) = selected.or_else(me) {
                    self.ask_member(name);
                }
            }
            PledgeButton::Privileges => {
                if let Some(name) = selected.or_else(me) {
                    self.forms.clan.asked_rights = Some(name.clone());
                    self.clan(InterludeCommand::ClanMemberRights { name });
                }
            }
            PledgeButton::Authorize => {
                self.open_ranks(&[], desktop);
                self.clan(InterludeCommand::ClanRanks);
            }
            PledgeButton::ClanInfo => self.open_clan_info(world, desktop),
            PledgeButton::WarInfo => self.open_wars(false, world, desktop),
            PledgeButton::Crest => self.open_crests(world, desktop),
            _ => return false,
        }
        true
    }

    fn ask_member(&mut self, name: String) {
        self.forms.clan.asked_member = Some(name.clone());
        self.clan(InterludeCommand::ClanMember { name });
    }

    fn open_member(&mut self, edit: bool, world: &World, desktop: &mut Desktop) {
        let Some(member) = self.forms.clan.member.clone() else { return };
        let text = |id| self.sysstring(id);
        let leads = self.pledge.leader.eq_ignore_ascii_case(&member.name);
        let mine = world.me.as_ref().is_some_and(|me| me.name.eq_ignore_ascii_case(&member.name));
        let mut form = self.clan_form(&text(1322), "L2UI_CH3.BloodHoodWnd.BloodHoodsub1_Back");
        form.text(0, (15, 35), &member.name, PLAIN);
        let rank = if leads { text(LEADER) } else { self.rank_name(member.rank) };
        let unit = format!("{} - {}", text(unit_sysstring(member.unit)), member.unit_name);
        for (y, id, value) in [(55, 1327, &member.title), (70, 1328, &rank), (85, 1450, &unit)] {
            form.text(0, (16, y), &text(id), CAPTION);
            form.text(0, (72, y), value, VALUE);
        }
        form.text(0, (16, 138), &text(if member.unit == ACADEMY { 1332 } else { 1431 }), CAPTION);
        form.text(0, (76, 138), if member.partner.is_empty() { text(NONE) } else { member.partner.clone() }.as_str(), VALUE);
        for (tag, x, y, id) in [(INVITE, 170, 32, 396), (TITLE, 12, 104, 1330), (CHANGE_RANK, 92, 104, 1331), (DISMISS, 171, 104, 338)] {
            form.button(tag, Rect::new(x, y, 76, 23), &text(id));
        }
        let noble = mine && (world.social.noble || world.social.hero);
        let may_rank = !leads && !mine && member.unit != ACADEMY && self.clan_right(right::RANKS, world);
        form.enable(INVITE, !mine);
        form.enable(TITLE, noble || self.clan_right(right::TITLES, world));
        form.enable(CHANGE_RANK, may_rank);
        form.enable(DISMISS, !leads && !mine && self.clan_right(right::DISMISS, world));
        if edit && may_rank {
            let own = rank_of_unit(member.unit);
            form.text(0, (31, 223), &text(1331), PLAIN);
            form.combo(RANK, Rect::new(63, 252, 131, 19), (1..=5).chain([own]).map(|rank| self.rank_name(rank)).collect());
            let entries = form.combos[0].1.entries.clone();
            form.set_combo(RANK, entries, if (1..=5).contains(&member.rank) { member.rank - 1 } else { 5 });
            form.button(APPLY, Rect::new(90, 290, 76, 23), &text(1077));
        }
        form.button(CLOSE, CLOSE_RECT, &text(1364));
        self.forms.open(CLAN_MEMBER, form, desktop);
    }

    fn rights_form(&self, heading: &str, rights: i32, allowed: impl Fn(u32) -> bool) -> Form {
        let mut form = self.clan_form(&self.sysstring(1323), "L2UI_CH3.BloodHoodWnd.BloodHoodsub2_Back");
        form.text(HEADING, (15, 34), heading, PLAIN);
        for (group, (x, y, id, first, last)) in GROUPS.into_iter().enumerate() {
            form.check(GROUP + group as u32, Rect::new(x, y + 20, 230, 14), &self.sysstring(id));
            form.enable_check(GROUP + group as u32, (first..=last).all(&allowed));
        }
        for (bit, (x, y, id)) in (1..).zip(RIGHTS) {
            form.check(bit, Rect::new(x, y + 20, if x < 100 { 120 } else { 104 }, 14), &self.sysstring(id));
            form.set_check(bit, rights & right(bit) != 0);
            form.enable_check(bit, allowed(bit));
        }
        tick_groups(&mut form);
        form
    }

    fn open_rights(&mut self, power: &MemberPower, desktop: &mut Desktop) {
        let leads = self.pledge.leader.eq_ignore_ascii_case(&power.name);
        let rank = if leads { self.sysstring(LEADER) } else { self.rank_name(power.rank) };
        let mut form = self.rights_form(&format!("{} - {rank}", power.name), if leads { -1 } else { power.rights }, |_| false);
        form.button(CLOSE, CLOSE_RECT, &self.sysstring(1364));
        self.forms.open(CLAN_RIGHTS, form, desktop);
    }

    fn open_rank_rights(&mut self, rank: i32, rights: i32, desktop: &mut Desktop) {
        (self.forms.clan.rank, self.forms.clan.rights) = (rank, rights);
        let mut form = self.rights_form(&format!("{} {}", self.rank_name(rank), self.sysstring(1376)), rights, |bit| rank != ACADEMY_RANK || ACADEMY_RIGHTS.contains(&bit));
        form.button(APPLY, Rect::new(40, 373, 76, 23), &self.sysstring(1077));
        form.button(CLOSE, Rect::new(150, 373, 76, 23), &self.sysstring(1342));
        self.forms.open(CLAN_RIGHTS, form, desktop);
    }

    fn open_ranks(&mut self, ranks: &[(i32, i32)], desktop: &mut Desktop) {
        let text = |id| self.sysstring(id);
        let mut form = self.clan_form(&text(1325), "L2UI_CH3.BloodHoodWnd.BloodHoodsub7_Back");
        for (list, button, y, h, id, range) in [(LIST, EDIT, 40, 114, 1453, 1..=5), (UNIT_LIST, EDIT + 100, 220, 95, 1451, 6..=RANKS)] {
            form.text(0, (22, y), &text(id), CAPTION);
            form.list(list, Rect::new(22, y + 15, 213, h), RANKS, RANK_COLUMNS, text);
            let row = |rank: i32| {
                let members = ranks.iter().find(|(id, _)| *id == rank).map(|(_, members)| members.to_string()).unwrap_or_default();
                ListRow { cells: vec![ListCell::text(&self.rank_name(rank)), ListCell::text(&members)] }
            };
            form.set_rows(list, range.map(row).collect());
            form.select_row(list, 0);
            form.button(button, Rect::new(160, y + 18 + h, 76, 23), &text(1325));
        }
        form.button(CLOSE, Rect::new(22, 367, 76, 23), &text(1364));
        self.forms.open(CLAN_RANKS, form, desktop);
    }

    fn open_clan_info(&mut self, world: &World, desktop: &mut Desktop) {
        let text = |id| self.sysstring(id);
        let pledge = &world.pledge_window;
        let info = pledge.info.as_ref();
        // The client's own back has a slot drawn for each unit and skill; the names are in lists here.
        let mut form = self.clan_form(&text(201), "L2UI_CH3.BloodHoodWnd.BloodHoodsub7_Back");
        form.text(0, (22, 36), info.map_or("", |info| &info.name), PLAIN);
        let standing = info.map_or(0, |info| info.rank);
        let standing = if (1..=100).contains(&standing) { format!("{} {standing}", text(1375)) } else { text(1374) };
        let points = format!("{} {}", info.map_or(0, |info| info.my_level), text(1442));
        for (y, id, value) in [(52, 1372, points), (67, 1373, standing)] {
            form.text(0, (22, y), &text(id), CAPTION);
            form.text(0, (147, y), &value, VALUE);
        }
        form.text(0, (22, 87), &text(1371), CAPTION);
        form.list(UNIT_LIST, Rect::new(8, 103, 238, 98), 10, UNIT_COLUMNS, text);
        let row = |name: &str, unit: i32, leader: &str| {
            let name = if name.is_empty() { text(unit_sysstring(unit)) } else { name.to_owned() };
            ListRow { cells: vec![ListCell::text(&name), ListCell::text(leader)] }
        };
        let main = info.map(|info| row(&info.name, 0, &info.leader_name));
        form.set_rows(UNIT_LIST, main.into_iter().chain(pledge.units.iter().map(|unit| row(&unit.name, unit.id, &unit.leader))).collect());
        form.text(0, (22, 216), &text(1370), CAPTION);
        form.list(SKILLS, Rect::new(8, 232, 238, 130), 64, SKILL_COLUMNS, text);
        let skill = |&(id, level): &(i32, i32)| {
            let key = (id as u32, level as u32);
            let name = self.skillname.get(&key).map(|skill| skill.name.clone());
            ListRow { cells: vec![ListCell::text(&name.unwrap_or_else(|| id.to_string())), ListCell::text(&level.to_string())] }
        };
        form.set_rows(SKILLS, pledge.skills.iter().map(skill).collect());
        form.button(CLOSE, CLOSE_RECT, &text(1364));
        self.forms.open(CLAN_INFO, form, desktop);
    }

    fn open_wars(&mut self, under_attack: bool, world: &World, desktop: &mut Desktop) {
        let text = |id| self.sysstring(id);
        let may = self.clan_right(right::WAR, world);
        let mut form = self.clan_form(&text(1324), "L2UI_CH3.BloodHoodWnd.BloodHoodsub4_Back");
        for (tag, x, id, open) in [(DECLARED, 10, 1429, !under_attack), (UNDER_ATTACK, 88, 1430, under_attack)] {
            form.button(tag, Rect::new(x, 34, 76, 23), &text(id));
            form.enable(tag, !open);
        }
        form.list(LIST, Rect::new(10, 60, 236, 270), 500, WAR_COLUMNS, text);
        let (tag, id) = if under_attack { (DECLARE_WAR, 1367) } else { (END_WAR, 1206) };
        form.button(tag, Rect::new(90, 340, 76, 23), &text(id));
        form.enable(tag, may);
        form.button(CLOSE, CLOSE_RECT, &text(1364));
        self.forms.clan.under_attack = under_attack;
        self.forms.clan.wars.clear();
        self.forms.open(CLAN_WARS, form, desktop);
        self.clan(InterludeCommand::ClanWars { under_attack });
    }

    fn open_crests(&mut self, world: &World, desktop: &mut Desktop) {
        let text = |id| self.sysstring(id);
        let may = self.clan_right(right::CREST, world);
        let mut form = self.clan_form(&text(1326), "L2UI_CH3.BloodHoodWnd.BloodHoodsub5_Back");
        for (y, id) in [(55, 1338), (163, 1340)] {
            form.text(0, (15, y), &text(id), CAPTION);
        }
        for (tag, x, y, id) in [(SET_CREST, 52, 116, 332), (DELETE_CREST, 132, 116, 843), (SET_INSIGNIA, 52, 218, 1208), (DELETE_INSIGNIA, 132, 218, 1209)] {
            form.button(tag, Rect::new(x, y, 76, 23), &text(id));
            form.enable(tag, may);
        }
        form.button(CLOSE, Rect::new(91, 353, 76, 23), &text(1364));
        self.forms.open(CLAN_CREST, form, desktop);
    }

    fn edit_rank(&mut self, list: u32) {
        let first = if list == LIST { 1 } else { 6 };
        if let Some(row) = self.forms.form(CLAN_RANKS).and_then(|form| form.chosen(list)) {
            let rank = first + row as i32;
            // The rights still shown are another rank's.
            if let Some(form) = self.forms.form_mut(CLAN_RIGHTS) {
                form.enable(APPLY, false);
            }
            if self.forms.clan.asked_rank.is_some() {
                self.forms.clan.next_rank = Some(rank);
            } else {
                self.ask_rank(rank);
            }
        }
    }

    fn ask_rank(&mut self, rank: i32) {
        self.forms.clan.asked_rank = Some(rank);
        self.clan(InterludeCommand::ClanRankRights { rank });
    }

    fn rank_answered(&mut self, rights: i32, desktop: &mut Desktop) {
        let Some(rank) = self.forms.clan.asked_rank.take() else { return };
        let next = self.forms.clan.next_rank.take();
        if !self.forms.is_open(CLAN_RANKS, desktop) {
            return;
        }
        match next.filter(|next| *next != rank) {
            Some(next) => self.ask_rank(next),
            None => self.open_rank_rights(rank, rights, desktop),
        }
    }

    pub fn clan_event(&mut self, id: killer_ui::window::WindowId, event: FormEvent, world: &World, desktop: &mut Desktop) {
        if event == FormEvent::Button(CLOSE) {
            return self.forms.close(id, desktop);
        }
        match id {
            CLAN_MEMBER => self.member_event(event, world, desktop),
            CLAN_RIGHTS => self.rights_event(event, desktop),
            CLAN_RANKS => match event {
                FormEvent::Button(EDIT) | FormEvent::DoubleClick(LIST) => self.edit_rank(LIST),
                FormEvent::Button(_) | FormEvent::DoubleClick(UNIT_LIST) => self.edit_rank(UNIT_LIST),
                _ => {}
            },
            CLAN_WARS => match event {
                FormEvent::Button(DECLARED) => self.open_wars(false, world, desktop),
                FormEvent::Button(UNDER_ATTACK) => self.open_wars(true, world, desktop),
                FormEvent::Button(tag @ (DECLARE_WAR | END_WAR)) => {
                    let chosen = self.forms.form(CLAN_WARS).and_then(|form| form.chosen(LIST));
                    let Some(pledge_name) = chosen.and_then(|index| self.forms.clan.wars.get(index)).cloned() else { return };
                    self.send(if tag == DECLARE_WAR { NetCommand::StartPledgeWar { pledge_name } } else { NetCommand::StopPledgeWar { pledge_name } });
                    self.clan(InterludeCommand::ClanWars { under_attack: tag == DECLARE_WAR });
                }
                _ => {}
            },
            CLAN_CREST => {
                let button = match event {
                    FormEvent::Button(SET_CREST) => PledgeButton::SetCrest,
                    FormEvent::Button(DELETE_CREST) => PledgeButton::DeleteCrest,
                    FormEvent::Button(SET_INSIGNIA) => PledgeButton::SetInsignia,
                    FormEvent::Button(DELETE_INSIGNIA) => PledgeButton::DeleteInsignia,
                    _ => return,
                };
                self.pledge_action(button, world, desktop);
            }
            _ => {}
        }
    }

    fn member_event(&mut self, event: FormEvent, world: &World, desktop: &mut Desktop) {
        let Some(MemberInfo { name, unit, .. }) = self.forms.clan.member.clone() else { return };
        match event {
            FormEvent::Button(INVITE) => self.send(NetCommand::JoinParty { name, item_distribution: self.party_looting }),
            FormEvent::Button(TITLE) => self.dialogs.push(Dialog::GiveTitle { target: name }),
            FormEvent::Button(DISMISS) => self.dialogs.push(Dialog::OustPledgeMember { name }),
            FormEvent::Button(CHANGE_RANK) => self.open_member(true, world, desktop),
            FormEvent::Button(APPLY) => {
                let Some(choice) = self.forms.form(CLAN_MEMBER).and_then(|form| form.combo_choice(RANK)) else { return };
                let rank = if choice < 5 { choice as i32 + 1 } else { rank_of_unit(unit) };
                self.clan(InterludeCommand::SetClanMemberRank { name: name.clone(), rank });
                self.ask_member(name);
            }
            _ => {}
        }
    }

    fn rights_event(&mut self, event: FormEvent, desktop: &mut Desktop) {
        let Some(form) = self.forms.form_mut(CLAN_RIGHTS) else { return };
        match event {
            FormEvent::Check(tag) => {
                if let Some((_, _, _, first, last)) = tag.checked_sub(GROUP).and_then(|group| GROUPS.get(group as usize)).copied() {
                    let on = form.checked(tag);
                    (first..=last).for_each(|bit| form.set_check(bit, on));
                }
                tick_groups(form);
            }
            FormEvent::Button(APPLY) if form.is_enabled(APPLY) => {
                let rights = (1..=RIGHTS.len() as u32).fold(self.forms.clan.rights, |rights, bit| {
                    let on = self.forms.form(CLAN_RIGHTS).is_some_and(|form| form.checked(bit));
                    if on { rights | right(bit) } else { rights & !right(bit) }
                });
                self.clan(InterludeCommand::SetClanRankRights { rank: self.forms.clan.rank, rights });
                self.forms.close(CLAN_RIGHTS, desktop);
            }
            _ => {}
        }
    }

    pub fn clan_world_event(&mut self, event: &WorldEvent, world: &World, desktop: &mut Desktop) {
        let WorldEvent::Clan(event) = event else { return };
        self.sync_clan_forms(world, desktop);
        match event {
            ClanEvent::Member(member) => {
                if self.forms.clan.asked_member.take_if(|name| name.eq_ignore_ascii_case(&member.name)).is_some() {
                    self.forms.clan.member = Some(member.clone());
                    self.open_member(false, world, desktop);
                }
            }
            ClanEvent::MemberPower(power) => {
                if self.forms.clan.asked_rights.take_if(|name| name.eq_ignore_ascii_case(&power.name)).is_some() {
                    self.open_rights(power, desktop);
                }
            }
            ClanEvent::Ranks(ranks) if self.forms.is_open(CLAN_RANKS, desktop) => self.open_ranks(ranks, desktop),
            ClanEvent::RankRights(rights) => self.rank_answered(*rights, desktop),
            // The answer for the page that was open before may still come.
            ClanEvent::Wars { under_attack, clans } if *under_attack == self.forms.clan.under_attack => {
                let state = self.sysstring(if *under_attack { 1430 } else { 1429 });
                self.forms.clan.wars = clans.clone();
                if let Some(form) = self.forms.form_mut(CLAN_WARS) {
                    form.set_rows(LIST, clans.iter().map(|clan| ListRow { cells: vec![ListCell::text(clan), ListCell::text(&state)] }).collect());
                }
            }
            ClanEvent::Skills(_) | ClanEvent::Skill(..) | ClanEvent::Unit(_) if self.forms.is_open(CLAN_INFO, desktop) => self.open_clan_info(world, desktop),
            _ => {}
        }
    }
}

/// A group is ticked while all of its rights are.
fn tick_groups(form: &mut Form) {
    for (group, (_, _, _, first, last)) in (GROUP..).zip(GROUPS) {
        let all = (first..=last).all(|bit| form.checked(bit));
        form.set_check(group, all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_keys::UiCommand;

    fn sent(keys: &mut KeyWindows) -> Vec<InterludeCommand> {
        let net = |command| match command {
            UiCommand::Net(NetCommand::Interlude(command)) => Some(command),
            _ => None,
        };
        keys.take_commands().into_iter().filter_map(net).collect()
    }

    fn setup() -> (KeyWindows, Desktop, World) {
        let mut keys = KeyWindows::new(&std::collections::HashMap::new(), false);
        keys.pledge.interlude = true;
        keys.pledge.leader = "Anna".into();
        let (mut desktop, world) = (Desktop::new((1280, 800)), World { me: Some(crate::ui2d::tests::me()), ..World::default() });
        keys.sync_clan_forms(&world, &mut desktop);
        (keys, desktop, world)
    }

    fn member() -> WorldEvent {
        WorldEvent::Clan(ClanEvent::Member(MemberInfo { unit: 0, name: "Dora".into(), title: String::new(), rank: 6, unit_name: "Clan".into(), partner: String::new() }))
    }

    #[test]
    fn a_leader_gives_a_rank_the_warehouse_and_a_member_that_rank() {
        let (mut keys, mut desktop, mut world) = setup();
        world.me.as_mut().unwrap().relation = 0x40;
        assert!(keys.clan_button(PledgeButton::Authorize, &world, &mut desktop));
        assert_eq!(sent(&mut keys), [InterludeCommand::ClanRanks]);
        keys.clan_world_event(&WorldEvent::Clan(ClanEvent::Ranks(vec![(5, 1), (6, 2)])), &world, &mut desktop);
        keys.forms.form_mut(CLAN_RANKS).unwrap().select_row(LIST, 4);
        keys.clan_event(CLAN_RANKS, FormEvent::Button(EDIT), &world, &mut desktop);
        assert_eq!(sent(&mut keys), [InterludeCommand::ClanRankRights { rank: 5 }]);
        keys.clan_world_event(&WorldEvent::Clan(ClanEvent::RankRights(right(right::INVITE))), &world, &mut desktop);
        let form = keys.forms.form_mut(CLAN_RIGHTS).unwrap();
        assert!(form.checked(right::INVITE) && !form.checked(right::WAREHOUSE));
        form.set_check(right::WAREHOUSE, true);
        keys.clan_event(CLAN_RIGHTS, FormEvent::Button(APPLY), &world, &mut desktop);
        assert_eq!(sent(&mut keys), [InterludeCommand::SetClanRankRights { rank: 5, rights: 0b1010 }]);

        keys.forms.clan.asked_member = Some("Dora".into());
        keys.clan_world_event(&member(), &world, &mut desktop);
        keys.clan_event(CLAN_MEMBER, FormEvent::Button(CHANGE_RANK), &world, &mut desktop);
        let form = keys.forms.form_mut(CLAN_MEMBER).unwrap();
        assert_eq!(form.combo_choice(RANK), Some(5), "the rank of the main clan");
        let entries = form.combos[0].1.entries.clone();
        form.set_combo(RANK, entries, 4);
        keys.clan_event(CLAN_MEMBER, FormEvent::Button(APPLY), &world, &mut desktop);
        assert_eq!(sent(&mut keys), [InterludeCommand::SetClanMemberRank { name: "Dora".into(), rank: 5 }, InterludeCommand::ClanMember { name: "Dora".into() }]);
    }

    #[test]
    fn a_member_sees_rights_without_changing_them() {
        let (mut keys, mut desktop, world) = setup();
        assert!(keys.clan_button(PledgeButton::Privileges, &world, &mut desktop));
        let name = world.me.as_ref().unwrap().name.clone();
        assert_eq!(sent(&mut keys), [InterludeCommand::ClanMemberRights { name: name.clone() }]);
        keys.clan_world_event(&WorldEvent::Clan(ClanEvent::MemberPower(MemberPower { rank: 5, name, rights: right(right::WAREHOUSE) })), &world, &mut desktop);
        let form = keys.forms.form(CLAN_RIGHTS).unwrap();
        assert!(form.checked(right::WAREHOUSE) && !form.checked(right::INVITE));
        assert!(!form.is_enabled(APPLY));
        keys.forms.clan.asked_member = Some("Dora".into());
        keys.clan_world_event(&member(), &world, &mut desktop);
        assert!([CHANGE_RANK, TITLE, DISMISS].iter().all(|tag| !keys.forms.form(CLAN_MEMBER).unwrap().is_enabled(*tag)));
    }

    #[test]
    fn a_group_ticks_all_its_rights_and_an_academy_rank_only_takes_some() {
        let (mut keys, mut desktop, _) = setup();
        keys.open_rank_rights(ACADEMY_RANK, 0, &mut desktop);
        keys.forms.form_mut(CLAN_RIGHTS).unwrap().set_check(GROUP + 1, true);
        keys.rights_event(FormEvent::Check(GROUP + 1), &mut desktop);
        let form = keys.forms.form(CLAN_RIGHTS).unwrap();
        assert!((10..=14).all(|bit| form.checked(bit)) && !form.checked(9) && !form.checked(15));
    }

    #[test]
    fn wars_are_ended_from_the_list_and_the_c4_page_keeps_its_buttons() {
        let (mut keys, mut desktop, mut world) = setup();
        world.social.clan_rights = right(right::WAR);
        keys.open_wars(false, &world, &mut desktop);
        assert_eq!(sent(&mut keys), [InterludeCommand::ClanWars { under_attack: false }]);
        keys.clan_world_event(&WorldEvent::Clan(ClanEvent::Wars { under_attack: false, clans: vec!["Foes".into()] }), &world, &mut desktop);
        keys.forms.form_mut(CLAN_WARS).unwrap().select_row(LIST, 0);
        keys.clan_event(CLAN_WARS, FormEvent::Button(END_WAR), &world, &mut desktop);
        assert!(keys.take_commands().contains(&UiCommand::Net(NetCommand::StopPledgeWar { pledge_name: "Foes".into() })));
        keys.pledge.interlude = false;
        assert!(!keys.clan_button(PledgeButton::Privileges, &world, &mut desktop));
    }

    fn choose_rank(keys: &mut KeyWindows, rank: i32, world: &World, desktop: &mut Desktop) {
        keys.forms.form_mut(CLAN_RANKS).unwrap().select_row(LIST, rank as usize - 1);
        keys.clan_event(CLAN_RANKS, FormEvent::Button(EDIT), world, desktop);
    }

    fn rank_rights(keys: &mut KeyWindows, bit: u32, world: &World, desktop: &mut Desktop) {
        keys.clan_world_event(&WorldEvent::Clan(ClanEvent::RankRights(right(bit))), world, desktop);
    }

    #[test]
    fn the_rights_of_one_rank_are_never_shown_or_saved_for_another() {
        let (mut keys, mut desktop, world) = setup();
        keys.clan_button(PledgeButton::Authorize, &world, &mut desktop);
        sent(&mut keys);
        for rank in [1, 3, 5] {
            choose_rank(&mut keys, rank, &world, &mut desktop);
        }
        assert_eq!(sent(&mut keys), [InterludeCommand::ClanRankRights { rank: 1 }], "one at a time");
        rank_rights(&mut keys, right::WAR, &world, &mut desktop);
        assert!(!keys.forms.is_open(CLAN_RIGHTS, &desktop), "rank 1 is no longer wanted");
        assert_eq!(sent(&mut keys), [InterludeCommand::ClanRankRights { rank: 5 }], "only the last choice");
        rank_rights(&mut keys, right::INVITE, &world, &mut desktop);
        assert!(keys.forms.form(CLAN_RIGHTS).unwrap().is_enabled(APPLY));

        choose_rank(&mut keys, 2, &world, &mut desktop);
        assert!(!keys.forms.form(CLAN_RIGHTS).unwrap().is_enabled(APPLY), "rank 5 is still shown");
        sent(&mut keys);
        keys.clan_event(CLAN_RIGHTS, FormEvent::Button(APPLY), &world, &mut desktop);
        assert_eq!(sent(&mut keys), []);
        rank_rights(&mut keys, right::CREST, &world, &mut desktop);
        keys.clan_event(CLAN_RIGHTS, FormEvent::Button(APPLY), &world, &mut desktop);
        assert_eq!(sent(&mut keys), [InterludeCommand::SetClanRankRights { rank: 2, rights: right(right::CREST) }]);
    }

    #[test]
    fn an_answer_after_the_ranks_were_closed_opens_nothing_and_doesnt_block_the_next() {
        let (mut keys, mut desktop, world) = setup();
        keys.clan_button(PledgeButton::Authorize, &world, &mut desktop);
        choose_rank(&mut keys, 1, &world, &mut desktop);
        keys.clan_event(CLAN_RANKS, FormEvent::Button(CLOSE), &world, &mut desktop);
        rank_rights(&mut keys, right::WAR, &world, &mut desktop);
        assert!(!keys.forms.is_open(CLAN_RIGHTS, &desktop));
        keys.clan_button(PledgeButton::Authorize, &world, &mut desktop);
        sent(&mut keys);
        choose_rank(&mut keys, 2, &world, &mut desktop);
        assert_eq!(sent(&mut keys), [InterludeCommand::ClanRankRights { rank: 2 }]);
    }

    #[test]
    fn another_clan_or_character_starts_without_the_old_windows_and_requests() {
        let change_clan = |world: &mut World| world.social.clan_id = 34;
        let change_character = |world: &mut World| world.me.as_mut().unwrap().object_id += 1;
        for change in [change_clan as fn(&mut World), change_character] {
            let (mut keys, mut desktop, mut world) = setup();
            keys.clan_button(PledgeButton::Authorize, &world, &mut desktop);
            choose_rank(&mut keys, 1, &world, &mut desktop);
            rank_rights(&mut keys, right::WAR, &world, &mut desktop);
            choose_rank(&mut keys, 5, &world, &mut desktop);
            keys.forms.clan.asked_member = Some("Dora".into());
            sent(&mut keys);
            change(&mut world);
            keys.sync_clan_forms(&world, &mut desktop);
            assert!(!keys.forms.is_open(CLAN_RIGHTS, &desktop) && !keys.forms.is_open(CLAN_RANKS, &desktop));
            keys.clan_event(CLAN_RIGHTS, FormEvent::Button(APPLY), &world, &mut desktop);
            assert_eq!(sent(&mut keys), []);
            keys.clan_world_event(&member(), &world, &mut desktop);
            assert!(!keys.forms.is_open(CLAN_MEMBER, &desktop));
            keys.clan_button(PledgeButton::Authorize, &world, &mut desktop);
            sent(&mut keys);
            choose_rank(&mut keys, 2, &world, &mut desktop);
            assert_eq!(sent(&mut keys), [InterludeCommand::ClanRankRights { rank: 2 }], "the old request doesn't hold it up");
        }
    }

    #[test]
    fn a_war_page_only_takes_its_own_clans() {
        let (mut keys, mut desktop, mut world) = setup();
        world.social.clan_rights = right(right::WAR);
        keys.open_wars(false, &world, &mut desktop);
        keys.clan_event(CLAN_WARS, FormEvent::Button(UNDER_ATTACK), &world, &mut desktop);
        let wars = |under_attack, name: &str| WorldEvent::Clan(ClanEvent::Wars { under_attack, clans: vec![name.into()] });
        keys.clan_world_event(&wars(false, "Declared"), &world, &mut desktop);
        assert!(keys.forms.clan.wars.is_empty(), "the page before this one");
        keys.clan_world_event(&wars(true, "Attacker"), &world, &mut desktop);
        assert_eq!(keys.forms.clan.wars, ["Attacker"]);
        keys.clan_world_event(&wars(false, "Declared"), &world, &mut desktop);
        assert_eq!(keys.forms.clan.wars, ["Attacker"]);
    }
}
