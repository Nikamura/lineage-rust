//! Duels, which came with Interlude: the packets of L2J Mobius CT0.

use super::{OP_EX_PACKET, read_ex_subopcode};
use crate::wire::{Reader, Result, Writer};

pub const EX_DUEL_ASK_START: u16 = 0x4b;
pub const EX_DUEL_READY: u16 = 0x4c;
pub const EX_DUEL_START: u16 = 0x4d;
pub const EX_DUEL_END: u16 = 0x4e;
pub const EX_DUEL_UPDATE_USER_INFO: u16 = 0x4f;

const OP_REQUEST_EX_PACKET: u8 = 0xd0;
const REQUEST_DUEL_START: u16 = 0x27;
const REQUEST_DUEL_ANSWER_START: u16 = 0x28;
const REQUEST_DUEL_SURRENDER: u16 = 0x30;

/// One opponent, as shown beside the world during a duel. The pairs hold the current and the highest value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DuelMember {
    pub name: String,
    pub object_id: i32,
    pub class_id: i32,
    pub level: i32,
    pub hp: (i32, i32),
    pub mp: (i32, i32),
    pub cp: (i32, i32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DuelEvent {
    /// Somebody asks the player, or the party the player leads, for a duel.
    Ask { name: String, party: bool },
    Ready { party: bool },
    Start { party: bool },
    End { party: bool },
    Opponent(DuelMember),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DuelRequest {
    Challenge { name: String, party: bool },
    Answer { party: bool, accept: bool },
    Surrender,
}

pub(super) fn extended(sub: u16) -> Writer {
    let mut w = Writer::new();
    w.write_c(OP_REQUEST_EX_PACKET);
    w.write_h(sub);
    w
}

impl DuelRequest {
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            DuelRequest::Challenge { name, party } => {
                let mut w = extended(REQUEST_DUEL_START);
                w.write_s(name);
                w.write_d(i32::from(*party));
                w.into_bytes()
            }
            // The int in the middle is the client's own "refuse every duel" option. The server leaves it alone.
            DuelRequest::Answer { party, accept } => {
                let mut w = extended(REQUEST_DUEL_ANSWER_START);
                w.write_d(i32::from(*party));
                w.write_d(0);
                w.write_d(i32::from(*accept));
                w.into_bytes()
            }
            DuelRequest::Surrender => extended(REQUEST_DUEL_SURRENDER).into_bytes(),
        }
    }
}

/// `None` for every packet that isn't about a duel.
pub fn read(body: &[u8]) -> Option<Result<DuelEvent>> {
    if body.first() != Some(&OP_EX_PACKET) {
        return None;
    }
    let sub = read_ex_subopcode(body).ok()?;
    (EX_DUEL_ASK_START..=EX_DUEL_UPDATE_USER_INFO).contains(&sub).then(|| read_event(sub, body))
}

fn read_event(sub: u16, body: &[u8]) -> Result<DuelEvent> {
    let mut r = Reader::new(body);
    r.read_c()?;
    r.read_h()?;
    Ok(match sub {
        EX_DUEL_ASK_START => DuelEvent::Ask { name: r.read_s()?, party: r.read_d()? != 0 },
        EX_DUEL_READY => DuelEvent::Ready { party: r.read_d()? != 0 },
        EX_DUEL_START => DuelEvent::Start { party: r.read_d()? != 0 },
        EX_DUEL_END => DuelEvent::End { party: r.read_d()? != 0 },
        _ => {
            let (name, object_id, class_id, level) = (r.read_s()?, r.read_d()?, r.read_d()?, r.read_d()?);
            let mut pair = || Ok((r.read_d()?, r.read_d()?));
            DuelEvent::Opponent(DuelMember { name, object_id, class_id, level, hp: pair()?, mp: pair()?, cp: pair()? })
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ServerPacket.writeString`: UTF-16, two zero bytes at the end.
    const ANNA: [u8; 10] = [b'A', 0, b'n', 0, b'n', 0, b'a', 0, 0, 0];

    fn packet(sub: u8, parts: &[&[u8]]) -> Vec<u8> {
        let mut body = vec![0xfe, sub, 0];
        parts.iter().for_each(|part| body.extend_from_slice(part));
        body
    }

    #[test]
    fn the_question_names_the_challenger_and_the_kind_of_duel() {
        assert_eq!(read(&packet(0x4b, &[&ANNA, &[0, 0, 0, 0]])), Some(Ok(DuelEvent::Ask { name: "Anna".into(), party: false })));
        assert_eq!(read(&packet(0x4b, &[&ANNA, &[1, 0, 0, 0]])), Some(Ok(DuelEvent::Ask { name: "Anna".into(), party: true })));
    }

    #[test]
    fn ready_start_and_end_say_whether_parties_fight() {
        assert_eq!(read(&packet(0x4c, &[&[0, 0, 0, 0]])), Some(Ok(DuelEvent::Ready { party: false })));
        assert_eq!(read(&packet(0x4d, &[&[1, 0, 0, 0]])), Some(Ok(DuelEvent::Start { party: true })));
        assert_eq!(read(&packet(0x4e, &[&[0, 0, 0, 0]])), Some(Ok(DuelEvent::End { party: false })));
    }

    #[test]
    fn an_opponent_comes_with_current_and_highest_values_in_the_order_hp_mp_cp() {
        let mut numbers = Vec::new();
        for value in [0x1000_0006i32, 88, 60, 2900, 3000, 1900, 2000, 0, 1000] {
            numbers.extend_from_slice(&value.to_le_bytes());
        }
        assert_eq!(
            read(&packet(0x4f, &[&ANNA, &numbers])),
            Some(Ok(DuelEvent::Opponent(DuelMember {
                name: "Anna".into(),
                object_id: 0x1000_0006,
                class_id: 88,
                level: 60,
                hp: (2900, 3000),
                mp: (1900, 2000),
                cp: (0, 1000),
            })))
        );
    }

    #[test]
    fn other_packets_are_left_alone_and_short_ones_reported() {
        assert_eq!(read(&[0xfe, 0x4a, 0, 0, 0, 0, 0]), None);
        assert_eq!(read(&[0xfe, 0x50, 0]), None);
        assert_eq!(read(&[0x4b, 0, 0]), None);
        assert_eq!(read(&[]), None);
        assert!(read(&packet(0x4f, &[&ANNA, &[1, 0, 0, 0]])).is_some_and(|result| result.is_err()));
        assert!(read(&packet(0x4c, &[])).is_some_and(|result| result.is_err()));
    }

    /// `RequestDuelStart`, `RequestDuelAnswerStart` and `RequestDuelSurrender` behind `0xD0`.
    #[test]
    fn the_requests_are_what_the_server_reads() {
        let mut challenge = vec![0xd0, 0x27, 0];
        challenge.extend_from_slice(&ANNA);
        challenge.extend_from_slice(&[1, 0, 0, 0]);
        assert_eq!(DuelRequest::Challenge { name: "Anna".into(), party: true }.to_bytes(), challenge);
        assert_eq!(DuelRequest::Answer { party: true, accept: true }.to_bytes(), [0xd0, 0x28, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(DuelRequest::Answer { party: false, accept: false }.to_bytes(), [0xd0, 0x28, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(DuelRequest::Surrender.to_bytes(), [0xd0, 0x30, 0]);
    }
}
