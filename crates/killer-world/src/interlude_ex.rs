//! What Interlude has beyond C4 for messages on the screen and party matching: its packets in, its requests out.

use crate::world::WorldEvent;
use l2_net::game::{interlude_party as party, interlude_screen as screen};
use l2_net::wire::Result;

/// `None` for a packet that isn't read here.
pub fn read(body: &[u8]) -> Option<Result<WorldEvent>> {
    let sub = l2_net::game::read_ex_subopcode(body).ok()?;
    Some(match sub {
        screen::EX_SHOW_SCREEN_MESSAGE => screen::read_ex_show_screen_message(body).map(WorldEvent::ScreenMessage),
        party::EX_ASK_JOIN_PARTY_ROOM => party::read_ex_ask_join_party_room(body).map(WorldEvent::AskJoinPartyRoom),
        party::EX_LIST_PARTY_MATCHING_WAITING_ROOM => party::read_ex_list_party_matching_waiting_room(body).map(WorldEvent::PartyWaitingList),
        _ => return None,
    })
}

/// Requests an older or newer server doesn't know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InterludeCommand {
    PartyWaitingList { min_level: i32, max_level: i32 },
    LeavePartyWaiting,
    AskJoinPartyRoom { name: String },
    AnswerJoinPartyRoom { accept: bool },
}

pub fn encode(command: &InterludeCommand) -> Vec<u8> {
    match command {
        InterludeCommand::PartyWaitingList { min_level, max_level } => party::request_list_party_matching_waiting_room(*min_level, *max_level),
        InterludeCommand::LeavePartyWaiting => party::request_exit_party_matching_waiting_room(),
        InterludeCommand::AskJoinPartyRoom { name } => party::request_ask_join_party_room(name),
        InterludeCommand::AnswerJoinPartyRoom { accept } => party::answer_join_party_room(*accept),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_and_requests_have_their_numbers() {
        assert_eq!(read(&[0xfe, 0x34, 0, b'A', 0, 0, 0]), Some(Ok(WorldEvent::AskJoinPartyRoom("A".into()))));
        assert_eq!(read(&[0xfe, 0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0]), Some(Ok(WorldEvent::PartyWaitingList(Vec::new()))));
        assert!(read(&[0xfe, 0x35, 0, 1]).unwrap().is_err());
        assert_eq!(read(&[0xfe, 0x01, 0]), None);
        for (command, sub) in [
            (InterludeCommand::AskJoinPartyRoom { name: "A".into() }, 0x14),
            (InterludeCommand::AnswerJoinPartyRoom { accept: true }, 0x15),
            (InterludeCommand::PartyWaitingList { min_level: 1, max_level: 80 }, 0x16),
            (InterludeCommand::LeavePartyWaiting, 0x17),
        ] {
            assert_eq!(encode(&command)[..3], [0xd0, sub, 0]);
            let command = crate::NetCommand::Interlude(command);
            assert_eq!(crate::net::encode_for(l2_dat::Chronicle::Interlude, &command).unwrap()[1], sub);
            assert_eq!(crate::net::encode_for(l2_dat::Chronicle::C4, &command), None);
            assert_eq!(crate::net::encode_for(l2_dat::Chronicle::HighFive, &command), None);
        }
    }
}
