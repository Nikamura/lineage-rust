//! What the browser version starts with on a computer.

use crate::ui_option_config::{ConfigEdit, edit_ini};
use killer_ui::ini::parse_ini;

/// Says in the player's option file that `for_a_computer` has been through it.
const MARK: (&str, &str) = ("Video", "SharpOnComputers");

/// How far away people are drawn, as "Lower Detail" does in this client. The shipped range, two thirds of it, hides a fifth of
/// Giran's square from a player in its corner.
pub const PAWN_CLIPPING: f32 = 1.5;

/// The option file with "Lower Detail" switched off, or nothing if that has been done before.
///
/// The game ships with it on, which means the blurriest textures and no grass, and every copy a browser saved has inherited
/// it. So it is switched off once for everybody, and the mark leaves what the player chooses afterwards alone. A player who
/// switched it off before keeps the rest of their options too.
///
/// "Lower Detail" also hides the shadows under people, and they stay hidden: they show little more than the boots, and in a
/// crowd near the camera they take twice as much power as everything else.
pub fn for_a_computer(text: &str) -> Option<String> {
    let ini = parse_ini(text);
    if ini.get(MARK.0, MARK.1).is_some() {
        return None;
    }
    let mut edits = vec![ConfigEdit::boolean(MARK.0, MARK.1, 1)];
    if ini.bool("Video", "IsKeepMinFrameRate") != Some(false) {
        edits.push(ConfigEdit::boolean("Video", "IsKeepMinFrameRate", 0));
        edits.push(ConfigEdit::boolean("Video", "PawnShadow", 0));
        if ini.get("ClippingRange", "Pawn").and_then(|range| range.parse().ok()).unwrap_or(1.0) < PAWN_CLIPPING {
            edits.push(ConfigEdit::new("ClippingRange", "Pawn", format!("{PAWN_CLIPPING:.6}")));
        }
    }
    Some(edit_ini(text, &edits))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIPPED: &str = "[Video]\r\nTextureDetail=0\r\nRenderDeco=True\r\nPawnShadow=True\r\nIsKeepMinFrameRate=True\r\n\r\n[Game]\r\nMyName=True\r\n\r\n[ClippingRange]\r\nTerrain=4.000000\r\nPawn=1.000000\r\n";

    #[test]
    fn a_computer_starts_sharp_and_sees_people_as_far_as_before() {
        let ini = parse_ini(&for_a_computer(SHIPPED).unwrap());
        assert_eq!((ini.bool("Video", "IsKeepMinFrameRate"), ini.bool("Video", "RenderDeco"), ini.bool("Video", "PawnShadow")), (Some(false), Some(true), Some(false)));
        assert_eq!(ini.get("ClippingRange", "Pawn"), Some("1.500000"));
        assert_eq!((ini.get("ClippingRange", "Terrain"), ini.bool("Game", "MyName")), (Some("4.000000"), Some(true)));
    }

    #[test]
    fn a_later_choice_stays() {
        let sharp = for_a_computer(SHIPPED).unwrap();
        assert_eq!(for_a_computer(&sharp), None);
        let chosen = edit_ini(&sharp, &[ConfigEdit::boolean("Video", "IsKeepMinFrameRate", 1), ConfigEdit::boolean("Video", "PawnShadow", 1), ConfigEdit::new("ClippingRange", "Pawn", "1.000000")]);
        assert_eq!(for_a_computer(&chosen), None);
    }

    #[test]
    fn earlier_choices_stay() {
        let wider = SHIPPED.replace("Pawn=1.000000", "Pawn=2.500000");
        assert_eq!(parse_ini(&for_a_computer(&wider).unwrap()).get("ClippingRange", "Pawn"), Some("2.500000"));
        let sharp = SHIPPED.replace("IsKeepMinFrameRate=True", "IsKeepMinFrameRate=False");
        let ini = parse_ini(&for_a_computer(&sharp).unwrap());
        assert_eq!((ini.bool("Video", "PawnShadow"), ini.get("ClippingRange", "Pawn")), (Some(true), Some("1.000000")));
    }
}
