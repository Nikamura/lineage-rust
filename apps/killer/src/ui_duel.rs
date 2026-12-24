//! The window with the opponents of a duel, and what it sends.

use killer_ui::duel::{DuelView, WINDOW_ID, grip, height};
use killer_ui::party::PartyMemberView;
use killer_ui::window::Desktop;
use killer_world::NetCommand;
use killer_world::world::World;
use l2_net::game::interlude_duel::DuelRequest;

#[derive(Debug, Default)]
pub struct DuelWindow {
    pub view: DuelView,
    pressed: Option<i32>,
}

impl DuelWindow {
    pub fn sync(&mut self, world: &World, desktop: &mut Desktop) {
        self.view.opponents.clear();
        self.view.opponents.extend(world.duel.opponents.iter().map(|member| PartyMemberView {
            object_id: member.object_id,
            name: member.name.clone(),
            class_id: member.class_id,
            cp: member.cp,
            hp: member.hp,
            mp: member.mp,
            leader: false,
            buffs: Vec::new(),
        }));
        if let Some(window) = desktop.window_mut(WINDOW_ID) {
            window.visible = !self.view.opponents.is_empty();
            window.rect.h = height(self.view.opponents.len());
            window.grip = grip(window.rect.h);
        }
    }

    pub fn mouse_down(&mut self, x: i32, y: i32) {
        self.pressed = self.view.row_at(x, y).map(|member| member.object_id);
    }

    /// The opponent to target.
    pub fn mouse_up(&mut self, over: Option<(i32, i32)>) -> Option<i32> {
        let pressed = self.pressed.take()?;
        let (x, y) = over?;
        self.view.row_at(x, y).map(|member| member.object_id).filter(|id| *id == pressed)
    }
}

/// `/duel`, `/partyduel` and `/withdraw` as `commandname-e.dat` of Interlude spells them. A challenge without a name goes to
/// the target, and one without either as well, for the server's answer to it.
pub fn chat_command(verb: &str, name: impl FnOnce() -> Option<String>) -> Option<NetCommand> {
    let challenge = |party| DuelRequest::Challenge { name: name().unwrap_or_default(), party };
    Some(NetCommand::Duel(match verb {
        "duel" => challenge(false),
        "partyduel" => challenge(true),
        "withdraw" => DuelRequest::Surrender,
        _ => return None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use killer_ui::window::{Rect, Window};
    use killer_world::WorldEvent;
    use l2_net::game::interlude_duel::{DuelEvent, DuelMember};

    #[test]
    fn the_window_shows_while_there_are_opponents_and_a_click_targets_one() {
        let mut world = World::default();
        let mut desktop = Desktop::new((1280, 800));
        desktop.windows.push(Window::new(WINDOW_ID, Rect::new(0, 0, 176, 46), Rect::default()));
        let mut duel = DuelWindow::default();
        duel.sync(&world, &mut desktop);
        assert!(!desktop.window(WINDOW_ID).unwrap().visible);
        for object_id in [7, 8] {
            world.apply_world(&WorldEvent::Duel(DuelEvent::Opponent(DuelMember { object_id, name: "x".into(), ..Default::default() })));
        }
        duel.sync(&world, &mut desktop);
        let window = desktop.window(WINDOW_ID).unwrap();
        assert_eq!((window.visible, window.rect.h), (true, 92));
        duel.mouse_down(30, 60);
        assert_eq!(duel.mouse_up(Some((40, 70))), Some(8));
        duel.mouse_down(30, 60);
        assert_eq!(duel.mouse_up(Some((40, 10))), None, "released over somebody else");
        assert_eq!(duel.mouse_up(Some((40, 10))), None);
        world.apply_world(&WorldEvent::Duel(DuelEvent::End { party: true }));
        duel.sync(&world, &mut desktop);
        assert!(!desktop.window(WINDOW_ID).unwrap().visible);
    }

    #[test]
    fn the_chat_commands_ask_for_a_duel_and_give_up() {
        let command = |verb| chat_command(verb, || Some("Anna".into()));
        assert_eq!(command("duel"), Some(NetCommand::Duel(DuelRequest::Challenge { name: "Anna".into(), party: false })));
        assert_eq!(command("partyduel"), Some(NetCommand::Duel(DuelRequest::Challenge { name: "Anna".into(), party: true })));
        assert_eq!(command("withdraw"), Some(NetCommand::Duel(DuelRequest::Surrender)));
        assert_eq!(command("sit"), None);
        assert_eq!(chat_command("duel", || None), Some(NetCommand::Duel(DuelRequest::Challenge { name: String::new(), party: false })));
    }
}
