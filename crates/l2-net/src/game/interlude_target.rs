//! What our own server tells about the target and the game never did: its debuffs and how long they last.

use super::packets::Buff;
use crate::wire::{Reader, Result};

/// Far above the last number of the game itself.
pub const EX_TARGET_EFFECTS: u16 = 0xf0;

/// `EnterWorld` begins with 32 bytes that servers ignore. Ours reads there that this client knows more than the original one, and
/// then, one bit each, what it shows.
pub const OUR_CLIENT: &[u8] = b"Sieghardt";
pub const SHOWS_TARGET_EFFECTS: u8 = 1;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TargetEffects {
    pub object_id: i32,
    /// The seconds left in `duration`, -1 without an end.
    pub effects: Vec<Buff>,
}

pub fn read_ex_target_effects(body: &[u8]) -> Result<TargetEffects> {
    let mut r = Reader::new(body);
    r.read_c()?;
    r.read_h()?;
    let object_id = r.read_d()?;
    let count = r.read_d()?;
    let mut effects = Vec::new();
    for _ in 0..count {
        effects.push(Buff { skill_id: r.read_d()?, level: r.read_h()?, duration: r.read_d()? });
    }
    Ok(TargetEffects { object_id, effects })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::Writer;

    #[test]
    fn the_effects_of_the_target_are_read_as_the_server_writes_them() {
        let mut w = Writer::new();
        w.write_c(0xfe);
        w.write_h(EX_TARGET_EFFECTS);
        w.write_d(77);
        w.write_d(2);
        for (skill_id, level, duration) in [(1263, 13, 15), (1168, 7, -1)] {
            w.write_d(skill_id);
            w.write_h(level);
            w.write_d(duration);
        }
        let body = w.into_bytes();
        let read = read_ex_target_effects(&body).unwrap();
        assert_eq!(read.object_id, 77);
        assert_eq!(read.effects, [Buff { skill_id: 1263, level: 13, duration: 15 }, Buff { skill_id: 1168, level: 7, duration: -1 }]);
        assert!(read_ex_target_effects(&body[..body.len() - 1]).is_err());
    }
}
