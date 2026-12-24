//! Interlude's party matching beyond the room list C4 has: who waits for a room, and the invitation to one.

use super::packets::counted;
use crate::wire::{Reader, Result, Writer};

pub const EX_ASK_JOIN_PARTY_ROOM: u16 = 0x34;
pub const EX_LIST_PARTY_MATCHING_WAITING_ROOM: u16 = 0x35;

fn ex_request(sub: u16) -> Writer {
    let mut w = Writer::new();
    w.write_c(0xd0);
    w.write_h(sub);
    w
}

pub fn request_ask_join_party_room(name: &str) -> Vec<u8> {
    let mut w = ex_request(0x14);
    w.write_s(name);
    w.into_bytes()
}

pub fn answer_join_party_room(accept: bool) -> Vec<u8> {
    let mut w = ex_request(0x15);
    w.write_d(accept.into());
    w.into_bytes()
}

/// Our server puts everybody on one page, and answers a last number of 0 (the installed client's in a room) with an
/// empty list, so it is always 1.
pub fn request_list_party_matching_waiting_room(min_level: i32, max_level: i32) -> Vec<u8> {
    let mut w = ex_request(0x16);
    for v in [1, min_level, max_level, 1] {
        w.write_d(v);
    }
    w.into_bytes()
}

pub fn request_exit_party_matching_waiting_room() -> Vec<u8> {
    ex_request(0x17).into_bytes()
}

/// Who invites to the room.
pub fn read_ex_ask_join_party_room(body: &[u8]) -> Result<String> {
    let mut r = Reader::new(body);
    r.read_c()?;
    r.read_h()?;
    r.read_s()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingPlayer {
    pub name: String,
    pub class_id: i32,
    pub level: i32,
}

pub fn read_ex_list_party_matching_waiting_room(body: &[u8]) -> Result<Vec<WaitingPlayer>> {
    let mut r = Reader::new(body);
    r.read_c()?;
    r.read_h()?;
    r.read_d()?;
    let declared = r.read_d()?;
    let count = counted(&r, declared, 10)?;
    (0..count).map(|_| Ok(WaitingPlayer { name: r.read_s()?, class_id: r.read_d()?, level: r.read_d()? })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_written_as_the_server_reads_them() {
        assert_eq!(request_ask_join_party_room("Bo"), [0xd0, 0x14, 0, b'B', 0, b'o', 0, 0, 0]);
        assert_eq!(answer_join_party_room(true), [0xd0, 0x15, 0, 1, 0, 0, 0]);
        assert_eq!(answer_join_party_room(false), [0xd0, 0x15, 0, 0, 0, 0, 0]);
        assert_eq!(request_list_party_matching_waiting_room(5, 80), [0xd0, 0x16, 0, 1, 0, 0, 0, 5, 0, 0, 0, 80, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(request_exit_party_matching_waiting_room(), [0xd0, 0x17, 0]);
    }

    #[test]
    fn the_waiting_list_and_the_invitation_are_read() {
        let mut body = vec![0xfe, 0x35, 0, 1, 0, 0, 0, 2, 0, 0, 0];
        for (name, class_id, level) in [("Bo", 14, 60), ("Al", 57, 7)] {
            for c in name.encode_utf16().chain([0]) {
                body.extend(c.to_le_bytes());
            }
            body.extend(i32::to_le_bytes(class_id));
            body.extend(i32::to_le_bytes(level));
        }
        let list = read_ex_list_party_matching_waiting_room(&body).unwrap();
        let player = |name: &str, class_id, level| WaitingPlayer { name: name.into(), class_id, level };
        assert_eq!(list, [player("Bo", 14, 60), player("Al", 57, 7)]);
        assert!(read_ex_list_party_matching_waiting_room(&body[..body.len() - 1]).is_err());
        assert_eq!(read_ex_list_party_matching_waiting_room(&[0xfe, 0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0]), Ok(Vec::new()));
        assert_eq!(read_ex_ask_join_party_room(&[0xfe, 0x34, 0, b'A', 0, 0, 0]), Ok("A".into()));
    }
}
