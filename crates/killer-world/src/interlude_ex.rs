//! What Interlude has beyond C4 for messages on the screen, party matching and clans: its packets in, its requests out.

use crate::world::WorldEvent;
use l2_net::game::{interlude_clan as clan, interlude_party as party, interlude_screen as screen, interlude_target as target};
use l2_net::wire::Result;

/// `None` for a packet that isn't read here.
pub fn read(body: &[u8]) -> Option<Result<WorldEvent>> {
    let sub = l2_net::game::read_ex_subopcode(body).ok()?;
    Some(match sub {
        screen::EX_SHOW_SCREEN_MESSAGE => screen::read_ex_show_screen_message(body).map(WorldEvent::ScreenMessage),
        party::EX_ASK_JOIN_PARTY_ROOM => party::read_ex_ask_join_party_room(body).map(WorldEvent::AskJoinPartyRoom),
        party::EX_LIST_PARTY_MATCHING_WAITING_ROOM => party::read_ex_list_party_matching_waiting_room(body).map(WorldEvent::PartyWaitingList),
        target::EX_TARGET_EFFECTS => target::read_ex_target_effects(body).map(WorldEvent::TargetEffects),
        _ => return clan::read(sub, body).map(|event| event.map(WorldEvent::Clan)),
    })
}

/// Requests an older or newer server doesn't know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InterludeCommand {
    PartyWaitingList { min_level: i32, max_level: i32 },
    LeavePartyWaiting,
    AskJoinPartyRoom { name: String },
    AnswerJoinPartyRoom { accept: bool },
    ClanRanks,
    ClanRankRights { rank: i32 },
    SetClanRankRights { rank: i32, rights: i32 },
    SetClanMemberRank { name: String, rank: i32 },
    ClanMember { name: String },
    ClanMemberRights { name: String },
    ClanWars { under_attack: bool },
}

pub fn encode(command: &InterludeCommand) -> Vec<u8> {
    match command {
        InterludeCommand::PartyWaitingList { min_level, max_level } => party::request_list_party_matching_waiting_room(*min_level, *max_level),
        InterludeCommand::LeavePartyWaiting => party::request_exit_party_matching_waiting_room(),
        InterludeCommand::AskJoinPartyRoom { name } => party::request_ask_join_party_room(name),
        InterludeCommand::AnswerJoinPartyRoom { accept } => party::answer_join_party_room(*accept),
        InterludeCommand::ClanRanks => clan::request_pledge_power_grade_list(),
        InterludeCommand::ClanRankRights { rank } => clan::request_pledge_power(*rank),
        InterludeCommand::SetClanRankRights { rank, rights } => clan::request_set_pledge_power(*rank, *rights),
        InterludeCommand::SetClanMemberRank { name, rank } => clan::request_pledge_set_member_power_grade(name, *rank),
        InterludeCommand::ClanMember { name } => clan::request_pledge_member_info(name),
        InterludeCommand::ClanMemberRights { name } => clan::request_pledge_member_power_info(name),
        InterludeCommand::ClanWars { under_attack } => clan::request_pledge_war_list(*under_attack),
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
            (InterludeCommand::ClanRanks, 0x1a),
            (InterludeCommand::ClanMemberRights { name: "A".into() }, 0x1b),
            (InterludeCommand::SetClanMemberRank { name: "A".into(), rank: 1 }, 0x1c),
            (InterludeCommand::ClanMember { name: "A".into() }, 0x1d),
            (InterludeCommand::ClanWars { under_attack: false }, 0x1e),
        ] {
            assert_eq!(encode(&command)[..3], [0xd0, sub, 0]);
            let command = crate::NetCommand::Interlude(command);
            assert_eq!(crate::net::encode_for(l2_dat::Chronicle::Interlude, &command).unwrap()[1], sub);
            assert_eq!(crate::net::encode_for(l2_dat::Chronicle::C4, &command), None);
            assert_eq!(crate::net::encode_for(l2_dat::Chronicle::HighFive, &command), None);
        }
    }

    #[test]
    fn a_clan_keeps_its_skills_when_the_server_sends_its_members_anew() {
        use l2_net::game::interlude_clan::{ClanEvent, Unit};
        let mut world = crate::World::default();
        let unit = Unit { id: -1, name: "Fledglings".into(), leader: String::new() };
        for event in [ClanEvent::Skills(vec![(370, 1), (371, 1)]), ClanEvent::Skill(371, 2), ClanEvent::Skill(373, 1), ClanEvent::Unit(unit.clone()), ClanEvent::Unit(unit)] {
            world.apply_world(&WorldEvent::Clan(event));
        }
        assert_eq!(world.pledge_window.units.len(), 1);
        world.pledge_window.clear_header();
        assert_eq!(world.pledge_window.skills, [(370, 1), (371, 2), (373, 1)]);
        assert!(world.pledge_window.units.is_empty());
    }
}
