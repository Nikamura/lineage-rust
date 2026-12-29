//! Interlude (protocol 746) as spoken by L2J Mobius CT0.
//!
//! Interlude keeps the C4 opcode numbering; only some packet layouts changed.
//! Every reader here returns the C4 structure the rest of the client consumes.

use super::packets::{
    self as c4, CharInfo, CharSelectEntry, InventoryItem, InventoryUpdate, ItemChange, ItemList, PetInfo,
    PetStatusUpdate, ShortCutInit, Shortcut, ShortcutKind, SkillEntry, SkillList, SystemMessage, SystemMessageArg,
    UserInfoHead, counted,
};
use crate::wire::{Reader, Result, WireError, Writer};

pub const PROTOCOL_VERSION: i32 = 746;
pub const KEY_PACKET_LEN: usize = 23;

const PAPERDOLL_SLOTS: usize = 17;
const USER_AUGMENTATION_BLOCK: usize = 68;
const CHAR_AUGMENTATION_BLOCK: usize = 48;
const ITEM_SIZE: usize = 36;
const WAREHOUSE_ITEM_SIZE: usize = 32;

const SHORTCUT_ITEM: i32 = 1;
const SHORTCUT_SKILL: i32 = 2;
const SHORTCUT_ACTION: i32 = 3;
const SHORTCUT_MACRO: i32 = 4;
const SHORTCUT_RECIPE: i32 = 5;

pub fn protocol_version() -> Vec<u8> {
    let mut w = Writer::new();
    w.write_c(c4::OP_PROTOCOL_VERSION);
    w.write_d(PROTOCOL_VERSION);
    w.into_bytes()
}

/// Servers read 104 bytes after the opcode and ignore their content, except ours: see [`interlude_target::OUR_CLIENT`].
///
/// [`interlude_target::OUR_CLIENT`]: super::interlude_target::OUR_CLIENT
pub fn enter_world() -> Vec<u8> {
    use super::interlude_target::{OUR_CLIENT, SHOWS_TARGET_EFFECTS};
    let mut body = vec![0u8; 105];
    body[0] = c4::OP_ENTER_WORLD;
    body[1..=OUR_CLIENT.len()].copy_from_slice(OUR_CLIENT);
    body[1 + OUR_CLIENT.len()] = SHOWS_TARGET_EFFECTS;
    body
}

/// Interlude appends the "moved with the mouse" flag to the C4 layout.
pub fn move_backward_to_location(target: [i32; 3], origin: [i32; 3]) -> Vec<u8> {
    let mut body = c4::move_backward_to_location(target, origin);
    body.extend_from_slice(&1i32.to_le_bytes());
    body
}

pub fn key_packet_is_protocol_refusal(body: &[u8]) -> bool {
    body.first() == Some(&c4::OP_KEY_PACKET) && body.get(1) == Some(&0)
}

/// Mobius CT0 `RestartResponse` writes the result only, without the C4 message string.
pub fn read_restart_response(body: &[u8]) -> Result<c4::RestartResponse> {
    let mut r = Reader::new(body);
    r.read_c()?;
    let result = r.read_d()?;
    let message = if r.remaining() > 0 { r.read_s()? } else { String::new() };
    Ok(c4::RestartResponse { result, message })
}

fn clamp_exp(exp: i64) -> i32 {
    exp.clamp(0, i64::from(i32::MAX)) as i32
}

pub fn read_char_select_info(body: &[u8]) -> Result<Vec<CharSelectEntry>> {
    let mut r = Reader::new(body);
    r.read_c()?;
    let count = r.read_d()?.clamp(0, 32) as usize;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let name = r.read_s()?;
        let char_id = r.read_d()?;
        let login = r.read_s()?;
        r.read_d()?;
        let clan_id = r.read_d()?;
        r.read_d()?;
        let sex = r.read_d()?;
        let race = r.read_d()?;
        let base_class_id = r.read_d()?;
        let active = r.read_d()?;
        let x = r.read_d()?;
        let y = r.read_d()?;
        let z = r.read_d()?;
        let hp = r.read_f()?;
        let mp = r.read_f()?;
        let sp = r.read_d()?;
        let exp = r.read_q()?;
        let level = r.read_d()?;
        let karma = r.read_d()?;
        for _ in 0..9 {
            r.read_d()?;
        }
        let mut paperdoll_objects = [0i32; 16];
        for slot in 0..PAPERDOLL_SLOTS {
            let value = r.read_d()?;
            if let Some(target) = paperdoll_objects.get_mut(slot) {
                *target = value;
            }
        }
        let mut paperdoll_items = [0i32; 16];
        for slot in 0..PAPERDOLL_SLOTS {
            let value = r.read_d()?;
            if let Some(target) = paperdoll_items.get_mut(slot) {
                *target = value;
            }
        }
        let hair_style = r.read_d()?;
        let hair_color = r.read_d()?;
        let face = r.read_d()?;
        let max_hp = r.read_f()?;
        let max_mp = r.read_f()?;
        let delete_days = r.read_d()?;
        let class_id = r.read_d()?;
        let last_used = r.read_d()?;
        let enchant_effect = r.read_c()?;
        r.read_d()?;
        entries.push(CharSelectEntry {
            name,
            char_id,
            login,
            clan_id,
            sex,
            race,
            base_class_id,
            active,
            x,
            y,
            z,
            hp,
            mp,
            sp,
            exp,
            level,
            karma,
            paperdoll_objects,
            paperdoll_items,
            hair_style,
            hair_color,
            face,
            max_hp,
            max_mp,
            delete_days,
            class_id,
            last_used,
            enchant_effect,
        });
    }
    Ok(entries)
}

struct Splice<'a> {
    source: &'a [u8],
    at: usize,
    out: Vec<u8>,
}

impl<'a> Splice<'a> {
    fn new(source: &'a [u8]) -> Self {
        Self { source, at: 0, out: Vec::with_capacity(source.len() + 32) }
    }

    fn keep(&mut self, n: usize) -> Result<()> {
        let end = self.at.checked_add(n).filter(|end| *end <= self.source.len()).ok_or(WireError::Short)?;
        self.out.extend_from_slice(&self.source[self.at..end]);
        self.at = end;
        Ok(())
    }

    fn skip(&mut self, n: usize) -> Result<()> {
        self.at = self.at.checked_add(n).filter(|end| *end <= self.source.len()).ok_or(WireError::Short)?;
        Ok(())
    }

    fn keep_string(&mut self) -> Result<()> {
        let mut end = self.at;
        loop {
            let pair = self.source.get(end..end + 2).ok_or(WireError::Short)?;
            end += 2;
            if pair == [0, 0] {
                break;
            }
        }
        self.keep(end - self.at)
    }

    fn peek_h(&self) -> Result<usize> {
        let pair = self.source.get(self.at..self.at + 2).ok_or(WireError::Short)?;
        Ok(usize::from(u16::from_le_bytes([pair[0], pair[1]])))
    }

    fn peek_d_at(&self, offset: usize) -> Result<i32> {
        let quad = self.source.get(offset..offset + 4).ok_or(WireError::Short)?;
        Ok(i32::from_le_bytes([quad[0], quad[1], quad[2], quad[3]]))
    }

    fn keep_rest(&mut self) {
        self.out.extend_from_slice(&self.source[self.at..]);
        self.at = self.source.len();
    }
}

pub fn read_user_info(body: &[u8]) -> Result<UserInfoHead> {
    let mut s = Splice::new(body);
    s.keep(1 + 5 * 4)?;
    s.keep_string()?;
    s.keep(4 * 4)?;
    let exp = i64::from(s.peek_d_at(s.at)? as u32) | (i64::from(s.peek_d_at(s.at + 4)?) << 32);
    s.skip(8)?;
    s.out.extend_from_slice(&clamp_exp(exp).to_le_bytes());
    s.keep(14 * 4)?;
    for _ in 0..2 {
        s.keep(16 * 4)?;
        s.skip(4)?;
    }
    s.skip(USER_AUGMENTATION_BLOCK)?;
    s.keep(10 * 4 + 2 * 4 + 8 * 4 + 4 * 8 + 4 * 4)?;
    s.keep_string()?;
    s.keep(5 * 4 + 3 + 2 * 4)?;
    let cubics = s.peek_h()?;
    s.keep(2 + cubics * 2)?;
    s.keep(1 + 4 + 1)?;
    let clan_rights = s.peek_d_at(s.at)?;
    s.keep(4)?;
    s.out.extend_from_slice(&[0u8; 28]);
    s.keep_rest();
    let mut head = c4::read_user_info_head(&s.out)?;
    if head.social.clan_id > 0 {
        head.social.clan_rights = clan_rights;
        head.social.pledge_rights = super::interlude_clan::pledge_rights(clan_rights);
    }
    Ok(head)
}

pub fn read_char_info(body: &[u8]) -> Result<CharInfo> {
    let mut s = Splice::new(body);
    s.keep(1 + 5 * 4)?;
    s.keep_string()?;
    s.keep(3 * 4 + 11 * 4)?;
    s.skip(4 + CHAR_AUGMENTATION_BLOCK)?;
    s.keep_rest();
    let mut r = Reader::new(&s.out);
    let mut info = c4::char_info(&mut r)?;
    // Interlude appends heading, pledge class, pledge type, title colour and cursed weapon level to the C4 tail.
    let tail = 5 * 4;
    // where C4 has the heading, Interlude has the vehicle
    info.vehicle_id = Some(info.heading);
    info.heading = if r.remaining() >= tail { r.read_d()? } else { 0 };
    // the three ints are class id, max CP and CP here; C4 reads the first as the mount
    info.active_class_id = info.mount_npc_id;
    info.mount_npc_id = 0;
    Ok(info)
}

impl Splice<'_> {
    fn narrow_q(&mut self, count: usize) -> Result<()> {
        for _ in 0..count {
            let low = i64::from(self.peek_d_at(self.at)? as u32);
            let high = i64::from(self.peek_d_at(self.at + 4)?);
            self.skip(8)?;
            self.out.extend_from_slice(&clamp_exp(low | (high << 32)).to_le_bytes());
        }
        Ok(())
    }
}

/// The three experience fields are 64-bit in Interlude.
pub fn read_pet_info(body: &[u8]) -> Result<PetInfo> {
    let mut s = Splice::new(body);
    s.keep(1 + 19 * 4 + 4 * 8 + 3 * 4 + 5)?;
    s.keep_string()?;
    s.keep_string()?;
    s.keep(11 * 4)?;
    s.narrow_q(3)?;
    s.keep_rest();
    c4::read_pet_info(&s.out)
}

pub fn read_pet_status_update(body: &[u8]) -> Result<PetStatusUpdate> {
    let mut s = Splice::new(body);
    s.keep(1 + 5 * 4)?;
    s.keep_string()?;
    s.keep(7 * 4)?;
    s.narrow_q(3)?;
    s.keep_rest();
    c4::read_pet_status_update(&s.out)
}

const ARGUMENT_LONG_NUMBER: i32 = 6;
const ARGUMENT_ZONE_NAME: i32 = 7;
const ARGUMENT_PLAYER_NAME: i32 = 12;

/// Interlude adds 64-bit numbers, zone names and several id-only argument kinds.
pub fn read_system_message(body: &[u8]) -> Result<SystemMessage> {
    let mut r = Reader::new(body);
    r.read_c()?;
    let id = r.read_d()?;
    let declared = r.read_d()?;
    let count = counted(&r, declared, 6)?;
    let mut args = Vec::with_capacity(count);
    for _ in 0..count {
        let kind = r.read_d()?;
        let arg = match kind {
            c4::ARGUMENT_TEXT | ARGUMENT_PLAYER_NAME => SystemMessageArg::Text(r.read_s()?),
            c4::ARGUMENT_NUMBER => SystemMessageArg::Number(r.read_d()?),
            c4::ARGUMENT_NPC_NAME => SystemMessageArg::NpcName(r.read_d()?),
            c4::ARGUMENT_ITEM_NAME => SystemMessageArg::ItemName(r.read_d()?),
            c4::ARGUMENT_CASTLE_NAME => SystemMessageArg::CastleName(r.read_d()?),
            c4::ARGUMENT_SKILL_NAME => {
                let id = r.read_d()?;
                let level = r.read_d()?;
                SystemMessageArg::SkillName { id, level }
            }
            ARGUMENT_LONG_NUMBER => {
                SystemMessageArg::Number(r.read_q()?.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
            }
            ARGUMENT_ZONE_NAME => {
                r.read_d()?;
                r.read_d()?;
                r.read_d()?;
                SystemMessageArg::Unknown { kind }
            }
            _ => {
                r.read_d()?;
                SystemMessageArg::Unknown { kind }
            }
        };
        args.push(arg);
    }
    Ok(SystemMessage { id, args })
}

pub const EX_GET_BOSS_RECORD: u16 = 0x33;
pub const EX_CURSED_WEAPON_LIST: u16 = 0x45;
pub const EX_CURSED_WEAPON_LOCATION: u16 = 0x46;

/// My raid points. The one argument is always 0.
pub fn request_get_boss_record() -> Vec<u8> {
    vec![0xd0, 0x18, 0x00, 0, 0, 0, 0]
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BossRecord {
    /// 0 without points.
    pub rank: i32,
    pub points: i32,
    pub bosses: Vec<BossPoints>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BossPoints {
    pub npc_id: i32,
    /// The two numbers the packet has per boss. Our server fills only the first.
    pub points: i32,
    pub total: i32,
}

pub fn read_ex_get_boss_record(body: &[u8]) -> Result<BossRecord> {
    let mut r = Reader::new(body);
    r.read_c()?;
    r.read_h()?;
    let (rank, points) = (r.read_d()?, r.read_d()?);
    let count = usize::try_from(r.read_d()?).map_err(|_| WireError::Short)?;
    if count > r.remaining() / 12 {
        return Err(WireError::Short);
    }
    let bosses = (0..count).map(|_| Ok(BossPoints { npc_id: r.read_d()?, points: r.read_d()?, total: r.read_d()? })).collect::<Result<_>>()?;
    Ok(BossRecord { rank, points, bosses })
}

pub fn request_cursed_weapon_list() -> Vec<u8> {
    vec![0xd0, 0x22, 0x00]
}

pub fn request_cursed_weapon_location() -> Vec<u8> {
    vec![0xd0, 0x23, 0x00]
}

pub fn read_ex_cursed_weapon_list(body: &[u8]) -> Result<Vec<i32>> {
    let mut r = Reader::new(body);
    r.read_c()?;
    r.read_h()?;
    let count = usize::try_from(r.read_d()?).map_err(|_| WireError::Short)?;
    if count > r.remaining() / 4 {
        return Err(WireError::Short);
    }
    (0..count).map(|_| r.read_d()).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursedWeaponLocation {
    pub item_id: i32,
    /// 1 while a player wields it, 0 while it lies on the ground.
    pub activated: i32,
    pub position: [i32; 3],
}

pub fn read_ex_cursed_weapon_location(body: &[u8]) -> Result<Vec<CursedWeaponLocation>> {
    let mut r = Reader::new(body);
    r.read_c()?;
    r.read_h()?;
    let count = usize::try_from(r.read_d()?).map_err(|_| WireError::Short)?;
    if count > r.remaining() / 20 {
        return Err(WireError::Short);
    }
    (0..count)
        .map(|_| {
            Ok(CursedWeaponLocation {
                item_id: r.read_d()?,
                activated: r.read_d()?,
                position: [r.read_d()?, r.read_d()?, r.read_d()?],
            })
        })
        .collect()
}

/// A system message followed by the timeout and the id of whoever asked, which the answer carries back.
pub fn read_confirm_dlg(body: &[u8]) -> Result<(SystemMessage, i32)> {
    let message = read_system_message(body)?;
    let tail = body.len().checked_sub(4).ok_or(WireError::Short)?;
    let requester = i32::from_le_bytes([body[tail], body[tail + 1], body[tail + 2], body[tail + 3]]);
    Ok((message, requester))
}

pub fn dlg_answer(message_id: i32, answer: i32, requester: i32) -> Vec<u8> {
    let mut body = c4::dlg_answer(message_id, answer);
    body.extend_from_slice(&requester.to_le_bytes());
    body
}

/// The kind of clan unit the invited joins follows the target; 0 is the clan itself.
pub fn request_join_pledge(object_id: i32) -> Vec<u8> {
    let mut body = c4::request_join_pledge(object_id);
    body.extend_from_slice(&0i32.to_le_bytes());
    body
}

/// Three ints follow the room where C4 sent one.
pub fn request_join_party_room(room_id: i32, unknown: i32) -> Vec<u8> {
    let mut body = c4::request_join_party_room(room_id, unknown);
    body.extend_from_slice(&[0; 8]);
    body
}

/// Every item ends with its augmentation.
pub fn read_warehouse_list(body: &[u8]) -> Result<c4::WarehouseList> {
    let mut s = Splice::new(body);
    s.keep(1 + 2 + 4)?;
    let count = s.peek_h()?;
    s.keep(2)?;
    for _ in 0..count {
        s.keep(WAREHOUSE_ITEM_SIZE)?;
        s.skip(8)?;
    }
    c4::read_warehouse_deposit_list(&s.out)
}

/// The clan's id stands between the unit's list (0 is the clan itself) and the unit's kind, and every member ends
/// with whether they have a sponsor.
pub fn read_pledge_show_member_list_all(body: &[u8]) -> Result<c4::PledgeShowMemberListAll> {
    let mut s = Splice::new(body);
    s.keep(1)?;
    s.skip(4)?;
    s.keep(4)?;
    s.skip(4)?;
    s.keep_string()?;
    s.keep_string()?;
    s.keep(9 * 4)?;
    s.keep_string()?;
    s.keep(2 * 4)?;
    let count = s.peek_d_at(s.at)?;
    s.keep(4)?;
    for _ in 0..count {
        s.keep_string()?;
        s.keep(5 * 4)?;
        s.skip(4)?;
    }
    c4::read_pledge_show_member_list_all(&s.out)
}

/// Three ints and three bytes where C4 sent five ints; the heading is gone.
pub fn read_observer_start(body: &[u8]) -> Result<c4::ObserverStart> {
    let mut r = Reader::new(body);
    r.read_c()?;
    let (x, y, z) = (r.read_d()?, r.read_d()?, r.read_d()?);
    for _ in 0..3 {
        r.read_c()?;
    }
    Ok(c4::ObserverStart { values: [x, y, z, 0, 0] })
}

/// Each entry gains a "disabled" byte.
pub fn read_gm_view_skill_info(body: &[u8]) -> Result<c4::GmViewSkillInfo> {
    let mut s = Splice::new(body);
    s.keep(1)?;
    s.keep_string()?;
    let count = usize::try_from(s.peek_d_at(s.at)?).map_err(|_| WireError::Short)?;
    s.keep(4)?;
    for _ in 0..count {
        s.keep(12)?;
        s.skip(1)?;
    }
    c4::read_gm_view_skill_info(&s.out)
}

/// Against C4 the experience is 64-bit, the paper doll has seventeen slots (hair and face, with the two-handed slot
/// repeated), 34 shorts follow it, a word sits between the class and the CP, and the noblesse and hero flags close
/// it. The values land where the C4 reader puts them.
pub fn read_gm_view_character_info(body: &[u8]) -> Result<c4::GmViewCharacterInfo> {
    let mut r = Reader::new(body);
    r.read_c()?;
    let header = [r.read_d()?, r.read_d()?, r.read_d()?, r.read_d()?, r.read_d()?];
    let name = r.read_s()?;
    let mut values = [0i32; 71];
    for value in &mut values[..4] {
        *value = r.read_d()?;
    }
    let exp = r.read_q()?;
    values[4] = i32::try_from(exp).unwrap_or(i32::MAX);
    // STR..MEN, HP, MP, SP, load, max load and the PK count.
    for value in &mut values[5..19] {
        *value = r.read_d()?;
    }
    // Object ids then item ids of the paper doll: C4 keeps sixteen of each, without the face.
    let mut doll = [0i32; 34];
    for value in &mut doll {
        *value = r.read_d()?;
    }
    values[19..35].copy_from_slice(&doll[..16]);
    values[35..51].copy_from_slice(&doll[17..33]);
    for _ in 0..34 {
        r.read_h()?;
    }
    // P. Atk to M. Def, PvP flag, karma and the eight speeds.
    for value in &mut values[51..71] {
        *value = r.read_d()?;
    }
    let floats = [r.read_f()?, r.read_f()?, r.read_f()?, r.read_f()?];
    let post_values = [r.read_d()?, r.read_d()?, r.read_d()?, r.read_d()?];
    let title = r.read_s()?;
    let tail_values = [r.read_d()?, r.read_d()?, r.read_d()?];
    let flags = [r.read_c()?, r.read_c()?, r.read_c()?];
    let kills = [r.read_d()?, r.read_d()?];
    let short_values = [r.read_h()?, r.read_h()?];
    let class_id = r.read_d()?;
    r.read_d()?;
    let final_values = [class_id, r.read_d()?, r.read_d()?];
    r.read_c()?;
    r.read_c()?;
    r.read_d()?;
    let noble = r.read_c()? != 0;
    let hero = r.read_c()? != 0;
    Ok(c4::GmViewCharacterInfo {
        header,
        name,
        values,
        floats,
        post_values,
        title,
        tail_values,
        flags,
        kills,
        short_values,
        final_values,
        exp,
        noble,
        hero,
    })
}

/// Items carry augmentation and mana.
pub fn read_gm_view_item_list(body: &[u8]) -> Result<c4::GmViewItemList> {
    let mut s = Splice::new(body);
    s.keep(1)?;
    s.keep_string()?;
    s.keep(4 + 2)?;
    let count = s.peek_h()?;
    s.keep(2)?;
    for _ in 0..count {
        s.keep(ITEM_SIZE - 8)?;
        s.skip(8)?;
    }
    c4::read_gm_view_item_list(&s.out)
}

fn read_item(r: &mut Reader) -> Result<InventoryItem> {
    let type1 = r.read_h()? as i16;
    let object_id = r.read_d()?;
    let item_id = r.read_d()?;
    let count = r.read_d()?;
    let type2 = r.read_h()? as i16;
    let custom_type1 = r.read_h()? as i16;
    let equipped = r.read_h()? != 0;
    let body_part = r.read_d()?;
    let enchant = r.read_h()? as i16;
    let custom_type2 = r.read_h()? as i16;
    let augmentation = r.read_d()?;
    r.read_d()?;
    Ok(InventoryItem {
        type1,
        object_id,
        item_id,
        count,
        type2,
        custom_type1,
        equipped,
        body_part,
        enchant,
        custom_type2,
        augmentation,
    })
}

pub fn read_item_list(body: &[u8]) -> Result<ItemList> {
    let mut r = Reader::new(body);
    r.read_c()?;
    let show_window = r.read_h()? != 0;
    let declared = r.read_h()?;
    let count = counted(&r, i32::from(declared), ITEM_SIZE)?;
    let mut items = Vec::with_capacity(count);
    for _ in 0..count {
        items.push(read_item(&mut r)?);
    }
    Ok(ItemList { show_window, items })
}

pub fn read_inventory_update(body: &[u8]) -> Result<InventoryUpdate> {
    let mut r = Reader::new(body);
    r.read_c()?;
    let declared = r.read_h()?;
    let count = counted(&r, i32::from(declared), 2 + ITEM_SIZE)?;
    let mut changes = Vec::with_capacity(count);
    for _ in 0..count {
        let change = r.read_h()?;
        let item = read_item(&mut r)?;
        changes.push(ItemChange { change, item });
    }
    Ok(InventoryUpdate { changes })
}

pub fn read_skill_list(body: &[u8]) -> Result<SkillList> {
    let mut r = Reader::new(body);
    r.read_c()?;
    let declared = r.read_d()?;
    let count = counted(&r, declared, 13)?;
    let mut skills = Vec::with_capacity(count);
    for _ in 0..count {
        let passive = r.read_d()? != 0;
        let level = r.read_d()?;
        let id = r.read_d()?;
        r.read_c()?;
        skills.push(SkillEntry { passive, level, id });
    }
    Ok(SkillList { skills })
}

fn read_shortcut(r: &mut Reader, registering: bool) -> Result<Shortcut> {
    let kind = r.read_d()?;
    let slot = r.read_d()?;
    let mut character_type = 1;
    let kind = match kind {
        SHORTCUT_ITEM => {
            let object_id = r.read_d()?;
            if !registering {
                character_type = r.read_d()?;
                r.read_d()?;
                r.read_d()?;
                r.read_d()?;
                r.read_h()?;
                r.read_h()?;
            }
            ShortcutKind::Item { object_id }
        }
        SHORTCUT_SKILL => {
            let skill_id = r.read_d()?;
            let level = r.read_d()?;
            r.read_c()?;
            if !registering {
                character_type = r.read_d()?;
            }
            ShortcutKind::Skill { skill_id, level }
        }
        SHORTCUT_ACTION | SHORTCUT_MACRO | SHORTCUT_RECIPE => {
            let id = r.read_d()?;
            if !registering {
                character_type = r.read_d()?;
            }
            match kind {
                SHORTCUT_ACTION => ShortcutKind::Action { id },
                SHORTCUT_MACRO => ShortcutKind::Macro { id },
                _ => ShortcutKind::Recipe { id },
            }
        }
        kind => ShortcutKind::Other { kind },
    };
    if registering && r.remaining() >= 4 {
        character_type = r.read_d()?;
    }
    Ok(Shortcut { slot, kind, character_type })
}

pub fn read_short_cut_init(body: &[u8]) -> Result<ShortCutInit> {
    let mut r = Reader::new(body);
    r.read_c()?;
    let declared = r.read_d()?;
    let count = counted(&r, declared, 12)?;
    let mut shortcuts = Vec::with_capacity(count);
    for _ in 0..count {
        shortcuts.push(read_shortcut(&mut r, false)?);
    }
    Ok(ShortCutInit { shortcuts })
}

pub fn read_short_cut_register(body: &[u8]) -> Result<Shortcut> {
    let mut r = Reader::new(body);
    r.read_c()?;
    read_shortcut(&mut r, true)
}

/// Interlude adds two unused ints after each entry id and an augmentation id
/// and mana int after every product and ingredient.
pub fn read_multi_sell_list(body: &[u8]) -> Result<c4::MultiSellList> {
    const ENTRY_SIZE: usize = 17;
    const PRODUCT_SIZE: usize = 22;
    const INGREDIENT_SIZE: usize = 18;
    let mut r = Reader::new(body);
    r.read_c()?;
    let list_id = r.read_d()?;
    let page = r.read_d()?;
    let finished = r.read_d()? == 1;
    let page_size = r.read_d()?;
    let declared = r.read_d()?;
    let count = counted(&r, declared, ENTRY_SIZE)?;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let entry_id = r.read_d()?;
        r.read_d()?;
        r.read_d()?;
        let stackable = r.read_c()?;
        let product_count = r.read_h()?;
        let ingredient_count = r.read_h()?;
        let product_count = counted(&r, i32::from(product_count), PRODUCT_SIZE)?;
        let mut products = Vec::with_capacity(product_count);
        for _ in 0..product_count {
            let item_id = r.read_h()? as i16;
            let body_part = r.read_d()?;
            let type2 = r.read_h()? as i16;
            let count = r.read_d()?;
            let enchant = r.read_h()? as i16;
            r.read_d()?;
            r.read_d()?;
            products.push(c4::MultiSellProduct { item_id, body_part, type2, count, enchant });
        }
        let ingredient_count = counted(&r, i32::from(ingredient_count), INGREDIENT_SIZE)?;
        let mut ingredients = Vec::with_capacity(ingredient_count);
        for _ in 0..ingredient_count {
            let item_id = r.read_h()? as i16;
            let type2 = r.read_h()? as i16;
            let count = r.read_d()?;
            let enchant = r.read_h()? as i16;
            r.read_d()?;
            r.read_d()?;
            ingredients.push(c4::MultiSellIngredient { item_id, type2, count, enchant });
        }
        entries.push(c4::MultiSellEntry { entry_id, stackable, products, ingredients });
    }
    Ok(c4::MultiSellList { list_id, page, finished, page_size, entries })
}

/// Each member ends with the number of instances they may not enter yet, and that many ints. Mobius always sends 0.
pub fn read_ex_party_room_member(body: &[u8]) -> Result<c4::PartyRoomMember> {
    let mut r = Reader::new(body);
    r.read_c()?;
    r.read_h()?;
    let header = [r.read_d()?, r.read_d()?];
    let count = counted(&r, header[1], 26)?;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let id = r.read_d()?;
        let name = r.read_s()?;
        let values = [r.read_d()?, r.read_d()?, r.read_d()?, r.read_d()?];
        let instances = r.read_d()?;
        for _ in 0..counted(&r, instances, 4)? {
            r.read_d()?;
        }
        entries.push(c4::PartyRoomMemberEntry { id, name, values });
    }
    Ok(c4::PartyRoomMember { header, entries })
}

/// Interlude starts with the owner and their adena; C4 has the owner's MP there.
pub fn read_recipe_shop_manage_list(body: &[u8]) -> Result<c4::RecipeShopManageList> {
    let mut list = c4::read_recipe_shop_manage_list(body)?;
    list.common = list.max_mp != 0;
    (list.mp, list.max_mp) = (0, 0);
    Ok(list)
}

/// C4 repeats the price at the end. Interlude doesn't, and the server takes it from the shop.
pub fn read_recipe_shop_item_info(body: &[u8]) -> Result<c4::RecipeShopItemInfo> {
    let mut body = body.to_vec();
    body.extend([0; 4]);
    c4::read_recipe_shop_item_info(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As `UserInfo.java` writes it, with the rights of the player's rank given.
    fn user_info(clan_id: i32, rights: i32) -> Vec<u8> {
        let mut body = vec![0x04];
        let string = |body: &mut Vec<u8>, text: &str| text.encode_utf16().chain([0]).for_each(|c| body.extend(c.to_le_bytes()));
        let numbers = |body: &mut Vec<u8>, count: usize| body.extend(vec![0; 4 * count]);
        numbers(&mut body, 5);
        string(&mut body, "Anna");
        numbers(&mut body, 4 + 2 + 14 + 17 + 17 + 17 + 10 + 2 + 8 + 4 * 2 + 4);
        string(&mut body, "Title");
        body.extend(clan_id.to_le_bytes());
        numbers(&mut body, 4);
        body.extend([0; 3 + 2 * 4]);
        body.extend([1, 0, 7, 0]);
        body.extend([0; 1 + 4 + 1]);
        body.extend(rights.to_le_bytes());
        body.extend([20, 0, 30, 0]);
        body.extend([0; 4 + 2 + 5 * 4 - 4 + 2 + 4 + 3 + 3 * 4 + 4 + 1 + 4 * 4]);
        body
    }

    #[test]
    fn user_info_has_the_rights_of_the_rank() {
        let rights = 1 << 1 | 1 << 3 | 1 << 5;
        let social = read_user_info(&user_info(9, rights)).unwrap().social;
        assert_eq!((social.clan_id, social.recom_left, social.recom_have), (9, 20, 30));
        assert_eq!((social.clan_rights, social.pledge_rights), (rights, [true, false, false, true]));
        let social = read_user_info(&user_info(0, rights)).unwrap().social;
        assert_eq!((social.clan_rights, social.pledge_rights), (0, [false; 4]));
    }

    #[test]
    fn observer_start_is_three_ints_and_three_bytes() {
        let mut w = Writer::new();
        w.write_c(0xdf);
        for v in [-52750, 138120, -2920] {
            w.write_d(v);
        }
        for v in [0, 0xc0, 0] {
            w.write_c(v);
        }
        let body = w.into_bytes();
        assert_eq!(body.len(), 16);
        assert_eq!(read_observer_start(&body).unwrap().values, [-52750, 138120, -2920, 0, 0]);
        assert!(read_observer_start(&body[..15]).is_err());
        assert!(c4::read_observer_start(&body).is_err());
    }

    #[test]
    fn a_clan_invitation_and_a_party_room_carry_the_extra_ints() {
        assert_eq!(request_join_pledge(9), [0x24, 9, 0, 0, 0, 0, 0, 0, 0]);
        let mut room = vec![0x71, 3, 0, 0, 0];
        room.extend([0; 12]);
        assert_eq!(request_join_party_room(3, 0), room);
    }

    #[test]
    fn party_room_members_after_the_first_are_read_past_the_instances() {
        for waits in [&[][..], &[7, 8][..]] {
            let mut w = Writer::new();
            w.write_c(0xfe);
            w.write_h(0x0e);
            w.write_d(0);
            w.write_d(2);
            for (id, name, values) in [(11, "Anna", [2, 60, 5, 1]), (12, "Boris", [14, 60, 5, 0])] {
                w.write_d(id);
                w.write_s(name);
                for value in values {
                    w.write_d(value);
                }
                w.write_d(waits.len() as i32);
                for wait in waits {
                    w.write_d(*wait);
                }
            }
            let room = read_ex_party_room_member(&w.into_bytes()).unwrap();
            let read: Vec<_> = room.entries.iter().map(|e| (e.id, e.name.as_str(), e.values)).collect();
            assert_eq!(read, [(11, "Anna", [2, 60, 5, 1]), (12, "Boris", [14, 60, 5, 0])]);
        }
    }

    #[test]
    fn a_workshop_says_its_kind_and_shows_a_recipe_to_the_customer() {
        let ints = |opcode: u8, values: &[i32]| {
            let mut w = Writer::new();
            w.write_c(opcode);
            values.iter().for_each(|value| w.write_d(*value));
            w.into_bytes()
        };
        for kind in [0, 1] {
            let shop = read_recipe_shop_manage_list(&ints(0xd8, &[268435461, 100000, kind, 1, 1, 1, 1, 1, 0, 500])).unwrap();
            assert_eq!((shop.common, shop.recipes, shop.items[0].cost), (kind == 1, vec![(1, 1)], 500));
        }
        let info = read_recipe_shop_item_info(&ints(0xda, &[268435461, 1, 900, 1018, -1])).unwrap();
        assert_eq!((info.manufacturer_id, info.recipe_id, info.mp, info.max_mp, info.status), (268435461, 1, 900, 1018, -1));
        assert!(read_recipe_shop_item_info(&ints(0xda, &[268435461, 1, 900, 1018])).is_err());
    }

    #[test]
    fn warehouse_items_after_the_first_are_read_past_the_augmentation() {
        let mut w = Writer::new();
        w.write_c(c4::OP_WAREHOUSE_WITHDRAW_LIST);
        w.write_h(1);
        w.write_d(500);
        w.write_h(2);
        for (object_id, item_id, count) in [(11, 57, 1000), (12, 1835, 7)] {
            w.write_h(4);
            for v in [object_id, item_id, count] {
                w.write_d(v);
            }
            w.write_h(3);
            w.write_h(0);
            w.write_d(0);
            for v in [5, 0, 0] {
                w.write_h(v);
            }
            w.write_d(object_id);
            w.write_d(0x1234);
            w.write_d(0x5678);
        }
        let body = w.into_bytes();
        let list = read_warehouse_list(&body).unwrap();
        assert_eq!((list.warehouse_type, list.adena), (1, 500));
        let read: Vec<_> = list.items.iter().map(|i| (i.warehouse_id, i.item.item_id, i.item.count, i.item.enchant)).collect();
        assert_eq!(read, [(11, 57, 1000, 5), (12, 1835, 7, 5)]);
        assert!(read_warehouse_list(&body[..body.len() - 1]).is_err());
    }

    #[test]
    fn the_clan_list_has_a_unit_and_every_member_a_sponsor() {
        let mut w = Writer::new();
        w.write_c(c4::OP_PLEDGE_SHOW_MEMBER_LIST_ALL);
        for v in [0, 77, 0] {
            w.write_d(v);
        }
        w.write_s("Wolves");
        w.write_s("Ana");
        // Crest, level, castle, hideout, rank, reputation, two zeros, alliance.
        for v in [6, 5, 0, 9, 2, 300, 0, 0, 0] {
            w.write_d(v);
        }
        w.write_s("");
        for v in [0, 1, 2] {
            w.write_d(v);
        }
        for (name, online) in [("Ana", 268), ("Bo", 0)] {
            w.write_s(name);
            for v in [60, 2, 1, 0, online, 1] {
                w.write_d(v);
            }
        }
        let clan = read_pledge_show_member_list_all(&w.into_bytes()).unwrap();
        assert_eq!((clan.pledge_id, clan.name.as_str(), clan.leader_name.as_str()), (77, "Wolves", "Ana"));
        assert_eq!((clan.crest_id, clan.level, clan.castle_id, clan.hideout_id, clan.at_war), (6, 5, 0, 9, true));
        let members: Vec<_> = clan.members.iter().map(|m| (m.name.as_str(), m.level, m.class_id, m.online_object_id)).collect();
        assert_eq!(members, [("Ana", 60, 2, 268), ("Bo", 60, 2, 0)]);
    }

    #[test]
    fn protocol_version_is_five_bytes_of_746() {
        assert_eq!(protocol_version(), [0x00, 0xea, 0x02, 0, 0]);
    }

    #[test]
    fn char_info_drops_the_twelfth_slot_and_the_augmentation_block() {
        let mut w = Writer::new();
        w.write_c(0x03);
        for v in [10, 20, 30, 0, 777] {
            w.write_d(v);
        }
        w.write_s("Bot");
        for v in [1, 0, 12] {
            w.write_d(v);
        }
        for slot in 0..12 {
            w.write_d(100 + slot);
        }
        w.write_b(&[0xee; CHAR_AUGMENTATION_BLOCK]);
        for v in [0, 0, 333, 444, 0, 0, 120, 80, 50, 50, 0, 0, 0, 0] {
            w.write_d(v);
        }
        for v in [1.0f64, 1.0, 8.0, 23.0] {
            w.write_f(v);
        }
        for v in [1, 2, 3] {
            w.write_d(v);
        }
        w.write_s("Title");
        for v in [5, 6, 7, 8, 0] {
            w.write_d(v);
        }
        w.write_b(&[1, 1, 0, 0, 0, 0, 0]);
        w.write_h(0);
        w.write_c(0);
        w.write_d(0);
        w.write_c(0);
        w.write_h(0);
        for v in [12, 900, 800] {
            w.write_d(v);
        }
        w.write_b(&[3, 0]);
        w.write_d(0);
        w.write_b(&[0, 0, 0]);
        for v in [0, 0, 0, 0x00ff_ffff] {
            w.write_d(v);
        }
        for v in [4096, 0, 0, 0x00ff_ff77, 0] {
            w.write_d(v);
        }
        let body = w.into_bytes();
        let info = read_char_info(&body).unwrap();
        assert_eq!((info.object_id, info.name.as_str(), info.class_id), (777, "Bot", 12));
        assert_eq!(info.equipped, [100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110]);
        assert_eq!((info.m_atk_speed, info.p_atk_speed, info.run_speed, info.walk_speed), (333, 444, 120, 80));
        assert_eq!((info.title.as_str(), info.clan_id, info.heading), ("Title", 5, 4096));
        assert_eq!((info.active_class_id, info.mount_npc_id, info.enchant_effect), (12, 0, 3));
        assert_eq!((info.name_color, info.vehicle_id), (0x00ff_ffff, Some(0)));
        let mut aboard = body;
        aboard[13..17].copy_from_slice(&500i32.to_le_bytes());
        for (cut, heading) in [(0, 4096), (4, 0), (20, 0)] {
            let info = read_char_info(&aboard[..aboard.len() - cut]).unwrap();
            assert_eq!((info.name_color, info.vehicle_id, info.heading), (0x00ff_ffff, Some(500), heading), "{cut} bytes missing");
        }
    }

    #[test]
    fn the_boss_record_has_rank_points_and_three_ints_per_boss() {
        let packet = |values: &[i32]| {
            let mut w = Writer::new();
            w.write_c(0xfe);
            w.write_h(EX_GET_BOSS_RECORD);
            values.iter().for_each(|value| w.write_d(*value));
            w.into_bytes()
        };
        let record = read_ex_get_boss_record(&packet(&[3, 150, 2, 25325, 100, 0, 25001, 50, 0])).unwrap();
        assert_eq!((record.rank, record.points), (3, 150));
        assert_eq!(record.bosses, [BossPoints { npc_id: 25325, points: 100, total: 0 }, BossPoints { npc_id: 25001, points: 50, total: 0 }]);
        // without any points the server pads the empty list
        assert_eq!(read_ex_get_boss_record(&packet(&[0, 0, 0, 0, 0, 0])).unwrap(), BossRecord::default());
        assert!(read_ex_get_boss_record(&packet(&[1, 1, 2, 25325, 100, 0])).is_err());
    }

    #[test]
    fn multisell_entries_carry_two_c6_ints_and_augmentation_and_mana_per_item() {
        let mut w = Writer::new();
        w.write_c(0xd0);
        for v in [700001, 1, 1, 40, 2] {
            w.write_d(v);
        }
        for (entry, item) in [(0, 101), (1, 123)] {
            w.write_d(entry);
            w.write_d(0);
            w.write_d(0);
            w.write_c(1);
            w.write_h(1);
            w.write_h(1);
            w.write_h(item);
            w.write_d(0x80);
            w.write_h(0);
            w.write_d(1);
            w.write_h(0);
            w.write_d(0);
            w.write_d(0);
            w.write_h(57);
            w.write_h(4);
            w.write_d(204500);
            w.write_h(0);
            w.write_d(0);
            w.write_d(0);
        }
        let body = w.into_bytes();
        let list = read_multi_sell_list(&body).unwrap();
        assert_eq!((list.list_id, list.page, list.finished, list.page_size), (700001, 1, true, 40));
        assert_eq!(list.entries.iter().map(|e| e.products[0].item_id).collect::<Vec<_>>(), [101, 123]);
        assert_eq!(list.entries[1].ingredients[0].item_id, 57);
        assert_eq!(list.entries[1].ingredients[0].count, 204500);
        assert!(read_multi_sell_list(&body[..body.len() - 1]).is_err());
    }

    #[test]
    fn items_carry_augmentation_and_mana_after_the_c4_fields() {
        let mut w = Writer::new();
        w.write_c(0x1b);
        w.write_h(1);
        w.write_h(2);
        for id in [57, 1835] {
            w.write_h(4);
            w.write_d(1000 + id);
            w.write_d(id);
            w.write_d(5);
            w.write_h(5);
            w.write_h(0);
            w.write_h(0);
            w.write_d(0);
            w.write_h(0);
            w.write_h(0);
            w.write_d(if id == 57 { 0 } else { 0x38e1_0001 });
            w.write_d(-1);
        }
        let list = read_item_list(&w.into_bytes()).unwrap();
        assert!(list.show_window);
        assert_eq!(list.items.iter().map(|item| item.item_id).collect::<Vec<_>>(), [57, 1835]);
        assert_eq!(list.items.iter().map(|item| item.augmentation).collect::<Vec<_>>(), [0, 0x38e1_0001]);
    }

    #[test]
    fn system_message_reads_long_numbers_and_zone_names() {
        let mut w = Writer::new();
        w.write_c(0x64);
        w.write_d(95);
        w.write_d(4);
        w.write_d(6);
        w.write_q(5_000_000_000);
        w.write_d(7);
        for v in [1, 2, 3] {
            w.write_d(v);
        }
        w.write_d(12);
        w.write_s("Bot");
        w.write_d(1);
        w.write_d(42);
        let message = read_system_message(&w.into_bytes()).unwrap();
        assert_eq!(message.id, 95);
        assert_eq!(
            message.args,
            [
                SystemMessageArg::Number(i32::MAX),
                SystemMessageArg::Unknown { kind: 7 },
                SystemMessageArg::Text("Bot".into()),
                SystemMessageArg::Number(42),
            ]
        );
    }

    #[test]
    fn gm_view_character_info_follows_the_mobius_interlude_layout() {
        // the order of GMViewCharacterInfo.writeImpl of L2J Mobius CT0
        let mut w = Writer::new();
        w.write_c(0x8f);
        for value in [1, 2, 3, 4, 0x1000_0001] {
            w.write_d(value);
        }
        w.write_s("Ksorc13");
        for value in [0, 0, 0, 26] {
            w.write_d(value);
        }
        w.write_q(3_000_000_000);
        for value in [40, 30, 43, 21, 11, 25] {
            w.write_d(value);
        }
        for value in [580, 539, 295, 280, 337, 1200, 79_000, 2] {
            w.write_d(value);
        }
        for slot in 0..34 {
            w.write_d(100 + slot);
        }
        for _ in 0..34 {
            w.write_h(0);
        }
        for value in [120, 330, 96, 33, 33, 44, 58, 213, 330, 74, 0, 7, 126, 88, 50, 50, 0, 0, 0, 0] {
            w.write_d(value);
        }
        for value in [1.0, 1.1, 9.0, 23.0] {
            w.write_f(value);
        }
        for value in [1, 2, 0, 0] {
            w.write_d(value);
        }
        w.write_s("title");
        for value in [0, 0, 0] {
            w.write_d(value);
        }
        for value in [0, 0, 1] {
            w.write_c(value);
        }
        w.write_d(2);
        w.write_d(5);
        w.write_h(3);
        w.write_h(4);
        w.write_d(1);
        w.write_d(0);
        w.write_d(363);
        w.write_d(350);
        w.write_c(1);
        w.write_c(321u16 as u8);
        w.write_d(0);
        w.write_c(1);
        w.write_c(0);
        w.write_d(0xffffff);
        w.write_d(0xffff77);
        let info = read_gm_view_character_info(&w.into_bytes()).unwrap();
        let v = &info.values;
        assert_eq!((info.name.as_str(), v[3], info.exp), ("Ksorc13", 26, 3_000_000_000));
        assert_eq!([v[5], v[10]], [40, 25]);
        assert_eq!([v[11], v[12], v[13], v[14], v[15], v[16], v[17]], [580, 539, 295, 280, 337, 1200, 79_000]);
        assert_eq!([v[19], v[34], v[35], v[50]], [100, 115, 117, 132]);
        assert_eq!([v[51], v[52], v[53], v[60], v[62], v[63]], [120, 330, 96, 74, 7, 126]);
        assert_eq!(info.title, "title");
        assert_eq!((info.kills, info.short_values), ([2, 5], [3, 4]));
        assert_eq!(info.final_values, [1, 363, 350]);
        assert!(info.noble && !info.hero);
    }

    #[test]
    fn cursed_weapons_are_listed_and_located() {
        assert_eq!(request_cursed_weapon_list(), [0xd0, 0x22, 0x00]);
        assert_eq!(request_cursed_weapon_location(), [0xd0, 0x23, 0x00]);
        let mut w = Writer::new();
        w.write_c(0xfe);
        w.write_h(0x45);
        w.write_d(2);
        w.write_d(8190);
        w.write_d(8689);
        assert_eq!(read_ex_cursed_weapon_list(&w.into_bytes()).unwrap(), [8190, 8689]);
        let mut w = Writer::new();
        w.write_c(0xfe);
        w.write_h(0x46);
        w.write_d(1);
        for value in [8689, 1, 83_400, 148_000, -3_400] {
            w.write_d(value);
        }
        assert_eq!(
            read_ex_cursed_weapon_location(&w.into_bytes()).unwrap(),
            [CursedWeaponLocation { item_id: 8689, activated: 1, position: [83_400, 148_000, -3_400] }]
        );
        // with nothing out in the world the server still sends a count and one stray zero
        let mut w = Writer::new();
        w.write_c(0xfe);
        w.write_h(0x46);
        w.write_d(0);
        w.write_d(0);
        assert_eq!(read_ex_cursed_weapon_location(&w.into_bytes()).unwrap(), []);
    }

    #[test]
    fn confirm_dialog_keeps_the_requester_for_the_answer() {
        let mut w = Writer::new();
        w.write_c(0xed);
        w.write_d(1842);
        w.write_d(1);
        w.write_d(0);
        w.write_s("Observer");
        w.write_d(15000);
        w.write_d(268_480_001);
        let (message, requester) = read_confirm_dlg(&w.into_bytes()).unwrap();
        assert_eq!((message.id, requester), (1842, 268_480_001));
        assert_eq!(message.args, [SystemMessageArg::Text("Observer".into())]);
        let answer = dlg_answer(1842, 1, requester);
        assert_eq!(answer.len(), 13);
        assert_eq!(answer[9..], 268_480_001i32.to_le_bytes());
    }

    #[test]
    fn gm_view_of_skills_drops_the_disabled_byte_of_each_entry() {
        let mut w = Writer::new();
        w.write_c(0x91);
        w.write_s("Kelf07");
        w.write_d(2);
        for id in [1177, 1184] {
            w.write_d(0);
            w.write_d(2);
            w.write_d(id);
            w.write_c(0);
        }
        let info = read_gm_view_skill_info(&w.into_bytes()).unwrap();
        assert_eq!(info.name, "Kelf07");
        assert_eq!(info.entries, [[0, 2, 1177], [0, 2, 1184]]);
    }

    #[test]
    fn skills_have_a_disabled_byte() {
        let mut w = Writer::new();
        w.write_c(0x58);
        w.write_d(2);
        for id in [1177, 1184] {
            w.write_d(0);
            w.write_d(3);
            w.write_d(id);
            w.write_c(0);
        }
        let list = read_skill_list(&w.into_bytes()).unwrap();
        assert_eq!(list.skills.iter().map(|skill| skill.id).collect::<Vec<_>>(), [1177, 1184]);
    }
}
