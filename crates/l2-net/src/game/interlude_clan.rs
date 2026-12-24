//! Clans as Interlude has them: rights go with a rank, members have one, and there are skills, units and a list of wars.

use super::packets::counted;
use crate::wire::{Reader, Result, Writer};

pub const EX_PLEDGE_SKILL_LIST: u16 = 0x39;
pub const EX_PLEDGE_SKILL_LIST_ADD: u16 = 0x3a;
pub const EX_PLEDGE_POWER_GRADE_LIST: u16 = 0x3b;
pub const EX_PLEDGE_RECEIVE_POWER_INFO: u16 = 0x3c;
pub const EX_PLEDGE_RECEIVE_MEMBER_INFO: u16 = 0x3d;
pub const EX_PLEDGE_RECEIVE_WAR_LIST: u16 = 0x3e;
pub const EX_PLEDGE_RECEIVE_SUB_PLEDGE_CREATED: u16 = 0x3f;

/// The bit of a right in a rank's rights, counted as the installed client and its windows do.
pub const fn right(bit: u32) -> i32 {
    1 << bit
}

pub mod right {
    pub const INVITE: u32 = 1;
    pub const TITLES: u32 = 2;
    pub const WAREHOUSE: u32 = 3;
    pub const RANKS: u32 = 4;
    pub const WAR: u32 = 5;
    pub const DISMISS: u32 = 6;
    pub const CREST: u32 = 7;
}

/// In the order of `UserSocial::pledge_rights`.
pub fn pledge_rights(rights: i32) -> [bool; 4] {
    [right::INVITE, right::TITLES, right::CREST, right::WAR].map(|bit| rights & right(bit) != 0)
}

const POWER_READ: i32 = 1;
const POWER_WRITE: i32 = 2;

fn ex_request(sub: u16) -> Writer {
    let mut w = Writer::new();
    w.write_c(0xd0);
    w.write_h(sub);
    w
}

/// The rights of a rank. The answer doesn't say which rank it is for.
pub fn request_pledge_power(rank: i32) -> Vec<u8> {
    let mut w = Writer::new();
    w.write_c(0xc0);
    w.write_d(rank);
    w.write_d(POWER_READ);
    w.into_bytes()
}

pub fn request_set_pledge_power(rank: i32, rights: i32) -> Vec<u8> {
    let mut w = Writer::new();
    w.write_c(0xc0);
    for v in [rank, POWER_WRITE, rights] {
        w.write_d(v);
    }
    w.into_bytes()
}

pub fn request_pledge_power_grade_list() -> Vec<u8> {
    ex_request(0x1a).into_bytes()
}

pub fn request_pledge_member_power_info(name: &str) -> Vec<u8> {
    let mut w = ex_request(0x1b);
    w.write_d(0);
    w.write_s(name);
    w.into_bytes()
}

pub fn request_pledge_set_member_power_grade(name: &str, rank: i32) -> Vec<u8> {
    let mut w = ex_request(0x1c);
    w.write_s(name);
    w.write_d(rank);
    w.into_bytes()
}

pub fn request_pledge_member_info(name: &str) -> Vec<u8> {
    let mut w = ex_request(0x1d);
    w.write_d(0);
    w.write_s(name);
    w.into_bytes()
}

/// The clans this one has declared war on, or those that have declared war on it.
pub fn request_pledge_war_list(under_attack: bool) -> Vec<u8> {
    let mut w = ex_request(0x1e);
    w.write_d(0);
    w.write_d(under_attack.into());
    w.into_bytes()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberPower {
    pub rank: i32,
    pub name: String,
    pub rights: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberInfo {
    pub unit: i32,
    pub name: String,
    pub title: String,
    pub rank: i32,
    /// The unit's name, or the clan's for a member of the main clan.
    pub unit_name: String,
    /// The apprentice, or the sponsor of an academy member.
    pub partner: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub id: i32,
    pub name: String,
    pub leader: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClanEvent {
    /// Ids and levels.
    Skills(Vec<(i32, i32)>),
    Skill(i32, i32),
    /// Ranks, and how many members have each.
    Ranks(Vec<(i32, i32)>),
    /// The rights of the rank last asked for.
    RankRights(i32),
    MemberPower(MemberPower),
    Member(MemberInfo),
    Wars { under_attack: bool, clans: Vec<String> },
    Unit(Unit),
}

/// `ManagePledgePower`, which Interlude sends for a rank.
pub fn read_manage_pledge_power(body: &[u8]) -> Result<i32> {
    let mut r = Reader::new(body);
    r.read_c()?;
    r.read_d()?;
    r.read_d()?;
    r.read_d()
}

/// `None` for a packet that isn't about clans.
pub fn read(sub: u16, body: &[u8]) -> Option<Result<ClanEvent>> {
    let mut r = Reader::new(body);
    Some(match sub {
        EX_PLEDGE_SKILL_LIST => skip(&mut r).and_then(|_| pairs(&mut r)).map(ClanEvent::Skills),
        EX_PLEDGE_SKILL_LIST_ADD => skip(&mut r).and_then(|_| Ok(ClanEvent::Skill(r.read_d()?, r.read_d()?))),
        EX_PLEDGE_POWER_GRADE_LIST => skip(&mut r).and_then(|_| pairs(&mut r)).map(ClanEvent::Ranks),
        EX_PLEDGE_RECEIVE_POWER_INFO => {
            skip(&mut r).and_then(|_| Ok(ClanEvent::MemberPower(MemberPower { rank: r.read_d()?, name: r.read_s()?, rights: r.read_d()? })))
        }
        EX_PLEDGE_RECEIVE_MEMBER_INFO => skip(&mut r).and_then(|_| {
            Ok(ClanEvent::Member(MemberInfo {
                unit: r.read_d()?,
                name: r.read_s()?,
                title: r.read_s()?,
                rank: r.read_d()?,
                unit_name: r.read_s()?,
                partner: r.read_s()?,
            }))
        }),
        EX_PLEDGE_RECEIVE_WAR_LIST => skip(&mut r).and_then(|_| wars(&mut r)),
        EX_PLEDGE_RECEIVE_SUB_PLEDGE_CREATED => skip(&mut r).and_then(|_| {
            r.read_d()?;
            Ok(ClanEvent::Unit(Unit { id: r.read_d()?, name: r.read_s()?, leader: r.read_s()? }))
        }),
        _ => return None,
    })
}

fn skip(r: &mut Reader) -> Result<()> {
    r.read_c()?;
    r.read_h()?;
    Ok(())
}

fn pairs(r: &mut Reader) -> Result<Vec<(i32, i32)>> {
    let declared = r.read_d()?;
    let count = counted(r, declared, 8)?;
    (0..count).map(|_| Ok((r.read_d()?, r.read_d()?))).collect()
}

/// The server leaves out clans that are gone but counts them, so the list ends with the packet.
fn wars(r: &mut Reader) -> Result<ClanEvent> {
    let under_attack = r.read_d()? != 0;
    r.read_d()?;
    let count = r.read_d()?;
    let mut clans = Vec::new();
    for _ in 0..count {
        if r.remaining() == 0 {
            break;
        }
        clans.push(r.read_s()?);
        r.read_d()?;
        r.read_d()?;
    }
    Ok(ClanEvent::Wars { under_attack, clans })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A packet as the server writes it: its number, then numbers and strings.
    fn packet(sub: u16, parts: &[Part]) -> Vec<u8> {
        let mut body = vec![0xfe];
        body.extend(sub.to_le_bytes());
        for part in parts {
            match part {
                D(v) => body.extend(v.to_le_bytes()),
                S(text) => text.encode_utf16().chain([0]).for_each(|c| body.extend(c.to_le_bytes())),
            }
        }
        body
    }

    enum Part {
        D(i32),
        S(&'static str),
    }
    use Part::{D, S};

    fn event(sub: u16, parts: &[Part]) -> ClanEvent {
        let body = packet(sub, parts);
        assert!(matches!(read(sub, &body[..body.len() - 1]), Some(Err(_))), "cut short");
        read(sub, &body).unwrap().unwrap()
    }

    #[test]
    fn requests_are_written_as_the_server_reads_them() {
        assert_eq!(request_pledge_power(5), [0xc0, 5, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(request_set_pledge_power(5, 0x0108), [0xc0, 5, 0, 0, 0, 2, 0, 0, 0, 8, 1, 0, 0]);
        assert_eq!(request_pledge_power_grade_list(), [0xd0, 0x1a, 0]);
        assert_eq!(request_pledge_member_power_info("A"), [0xd0, 0x1b, 0, 0, 0, 0, 0, b'A', 0, 0, 0]);
        assert_eq!(request_pledge_set_member_power_grade("A", 3), [0xd0, 0x1c, 0, b'A', 0, 0, 0, 3, 0, 0, 0]);
        assert_eq!(request_pledge_member_info("A"), [0xd0, 0x1d, 0, 0, 0, 0, 0, b'A', 0, 0, 0]);
        assert_eq!(request_pledge_war_list(true), [0xd0, 0x1e, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
    }

    #[test]
    fn skills_ranks_and_rights_are_read() {
        assert_eq!(event(0x39, &[D(2), D(370), D(1), D(371), D(3)]), ClanEvent::Skills(vec![(370, 1), (371, 3)]));
        assert_eq!(event(0x3a, &[D(370), D(2)]), ClanEvent::Skill(370, 2));
        assert_eq!(event(0x3b, &[D(2), D(1), D(0), D(6), D(4)]), ClanEvent::Ranks(vec![(1, 0), (6, 4)]));
        assert_eq!(event(0x3c, &[D(5), S("Anna"), D(8)]), ClanEvent::MemberPower(MemberPower { rank: 5, name: "Anna".into(), rights: 8 }));
        assert_eq!(read_manage_pledge_power(&[0x30, 0, 0, 0, 0, 0, 0, 0, 0, 8, 1, 0, 0]), Ok(0x108));
    }

    #[test]
    fn members_units_and_wars_are_read() {
        let member = MemberInfo { unit: 100, name: "Anna".into(), title: "Boss".into(), rank: 7, unit_name: "Guard".into(), partner: String::new() };
        assert_eq!(event(0x3d, &[D(100), S("Anna"), S("Boss"), D(7), S("Guard"), S("")]), ClanEvent::Member(member));
        assert_eq!(event(0x3f, &[D(1), D(-1), S("School"), S("")]), ClanEvent::Unit(Unit { id: -1, name: "School".into(), leader: String::new() }));
        let wars = [D(1), D(0), D(2), S("Foes"), D(1), D(1)];
        assert_eq!(event(0x3e, &wars), ClanEvent::Wars { under_attack: true, clans: vec!["Foes".into()] }, "one of the two clans is gone");
        assert_eq!(event(0x3e, &[D(0), D(0), D(0)]), ClanEvent::Wars { under_attack: false, clans: Vec::new() });
    }
}
