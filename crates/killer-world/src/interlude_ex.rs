//! The Interlude `0xFE` packets for messages on the screen, party matching and clans.

use crate::world::WorldEvent;
use l2_net::game::interlude_screen as screen;
use l2_net::wire::Result;

/// `None` for a packet that isn't read here.
pub fn read(body: &[u8]) -> Option<Result<WorldEvent>> {
    Some(match l2_net::game::read_ex_subopcode(body).ok()? {
        screen::EX_SHOW_SCREEN_MESSAGE => screen::read_ex_show_screen_message(body).map(WorldEvent::ScreenMessage),
        _ => return None,
    })
}
