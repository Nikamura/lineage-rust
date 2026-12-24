//! The duel the player is in: who stands on the other side and how they are doing.

use l2_net::game::interlude_duel::{DuelEvent, DuelMember};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Duel {
    /// In the order the server named them, at most a party of nine.
    pub opponents: Vec<DuelMember>,
}

impl Duel {
    /// A party duel names the opponents before it says "ready" and "start", a duel of two after. So only the end clears them.
    pub fn apply(&mut self, event: &DuelEvent) {
        match event {
            DuelEvent::Opponent(member) => match self.opponents.iter_mut().find(|known| known.object_id == member.object_id) {
                Some(known) => known.clone_from(member),
                None => self.opponents.push(member.clone()),
            },
            DuelEvent::End { .. } => self.clear(),
            DuelEvent::Ask { .. } | DuelEvent::Ready { .. } | DuelEvent::Start { .. } => {}
        }
    }

    /// The server takes everybody away from the arena without a word about the end when a party's leader is gone.
    pub fn clear(&mut self) {
        self.opponents.clear();
    }

    pub fn is_opponent(&self, object_id: i32) -> bool {
        self.opponents.iter().any(|member| member.object_id == object_id)
    }
}

#[cfg(test)]
mod tests {
    use crate::state::Dialog;
    use crate::world::{World, WorldEvent};
    use l2_net::game::TeleportToLocation;
    use l2_net::game::interlude_duel::{DuelEvent, DuelMember};

    fn opponent(object_id: i32, hp: i32) -> WorldEvent {
        WorldEvent::Duel(DuelEvent::Opponent(DuelMember { object_id, hp: (hp, 100), ..Default::default() }))
    }

    #[test]
    fn opponents_stay_through_ready_and_start_and_leave_at_the_end() {
        let mut world = World::default();
        for event in [opponent(7, 100), opponent(8, 90), WorldEvent::Duel(DuelEvent::Ready { party: true }), WorldEvent::Duel(DuelEvent::Start { party: true })] {
            world.apply_world(&event);
        }
        assert!(world.duel.is_opponent(7) && world.duel.is_opponent(8) && !world.duel.is_opponent(9));
        world.apply_world(&opponent(7, 40));
        assert_eq!(world.duel.opponents.iter().map(|member| member.hp.0).collect::<Vec<_>>(), [40, 90]);
        world.apply_world(&WorldEvent::Duel(DuelEvent::End { party: true }));
        assert_eq!(world.duel.opponents, []);
    }

    #[test]
    fn a_teleport_of_the_player_ends_it_too() {
        let mut world = World { me: Some(crate::world::Entity::item(1, 0, 1, false, glam::Vec3::ZERO)), ..Default::default() };
        world.apply_world(&opponent(7, 100));
        let teleport = |target_id| WorldEvent::TeleportToLocation(TeleportToLocation { target_id, x: 0, y: 0, z: 0, instant: 0 });
        world.apply_world(&teleport(7));
        assert!(world.duel.is_opponent(7));
        world.apply_world(&teleport(1));
        assert!(!world.duel.is_opponent(7));
    }

    #[test]
    fn the_question_becomes_a_dialog() {
        let mut world = World::default();
        world.apply_world(&WorldEvent::Duel(DuelEvent::Ask { name: "Anna".into(), party: true }));
        assert!(matches!(world.dialogs.take(), Some(Dialog::Duel { challenger, party: true, .. }) if challenger == "Anna"));
    }

    #[test]
    fn a_newer_challenge_takes_the_place_of_one_still_waiting() {
        let mut world = World::default();
        world.dialogs.push(Dialog::TradeRequest { requestor_id: 3 });
        for name in ["Anna", "Clara"] {
            world.apply_world(&WorldEvent::Duel(DuelEvent::Ask { name: name.into(), party: false }));
        }
        assert_eq!(world.dialogs.take(), Some(Dialog::TradeRequest { requestor_id: 3 }));
        assert!(matches!(world.dialogs.take(), Some(Dialog::Duel { challenger, .. }) if challenger == "Clara"));
        assert_eq!(world.dialogs.take(), None);
    }
}
