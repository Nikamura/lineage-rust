//! What the browser version starts with.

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
/// "Lower Detail" also hides the shadows under people, and they stay hidden until the player asks for them.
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

/// Says in the player's option file that `with_sound` has been through it.
const SOUND_MARK: (&str, &str) = ("Audio", "StartsWithSound");
const SHIPPED_VOLUMES: [(&str, f32); 4] = [("SoundVolume", 0.0), ("MusicVolume", 0.005), ("WavVoiceVolume", 0.0), ("OggVoiceVolume", 0.0)];

/// The option file with the sound on, effects at half and music at 30%, or nothing if that has been done before.
///
/// The game folder it came from was muted, with the `SHIPPED_VOLUMES`, and every copy a browser saved has inherited that.
/// Whoever has any other value has made a choice, which stays.
pub fn with_sound(text: &str) -> Option<String> {
    let ini = parse_ini(text);
    if ini.get(SOUND_MARK.0, SOUND_MARK.1).is_some() {
        return None;
    }
    let shipped = |(key, shipped)| ini.get("Audio", key).and_then(|volume| volume.trim().parse::<f32>().ok()) == Some(shipped);
    let mut edits = vec![ConfigEdit::boolean(SOUND_MARK.0, SOUND_MARK.1, 1)];
    if ini.bool("Audio", "AudioMuteOn") == Some(true) && SHIPPED_VOLUMES.into_iter().all(shipped) {
        edits.push(ConfigEdit::boolean("Audio", "AudioMuteOn", 0));
        edits.push(ConfigEdit::new("Audio", "SoundVolume", "0.500000"));
        edits.push(ConfigEdit::new("Audio", "MusicVolume", "0.300000"));
    }
    Some(edit_ini(text, &edits))
}

/// Says in the player's option file that `mute_is_heeded` has been through it.
const MUTE_MARK: (&str, &str) = ("Audio", "MuteIsHeeded");

/// The option file with "Mute all sounds" cleared for whoever hears something, or nothing if that has been done before.
///
/// The tick used to do nothing in a browser, so it may be saved for a player who has always had sound.
pub fn mute_is_heeded(text: &str) -> Option<String> {
    let ini = parse_ini(text);
    if ini.get(MUTE_MARK.0, MUTE_MARK.1).is_some() {
        return None;
    }
    let audible = |(key, _)| ini.get("Audio", key).and_then(|volume| volume.trim().parse::<f32>().ok()).is_some_and(|volume| volume > 0.0);
    let mut edits = vec![ConfigEdit::boolean(MUTE_MARK.0, MUTE_MARK.1, 1)];
    if ini.bool("Audio", "AudioMuteOn") == Some(true) && SHIPPED_VOLUMES.into_iter().any(audible) {
        edits.push(ConfigEdit::boolean("Audio", "AudioMuteOn", 0));
    }
    Some(edit_ini(text, &edits))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MUTED: &str = "[Audio]\r\nSoundVolume=0.000000\r\nMusicVolume=0.005000\r\nWavVoiceVolume=0.000000\r\nOggVoiceVolume=0.000000\r\nAudioMuteOn=True\r\n\r\n[Video]\r\nGamma=1.0\r\n";

    fn audio(text: &str) -> (Option<bool>, Option<String>, Option<String>) {
        let ini = parse_ini(text);
        (ini.bool("Audio", "AudioMuteOn"), ini.get("Audio", "SoundVolume").map(str::to_owned), ini.get("Audio", "MusicVolume").map(str::to_owned))
    }

    #[test]
    fn everybody_starts_with_sound_once() {
        let on = with_sound(MUTED).unwrap();
        assert_eq!(audio(&on), (Some(false), Some("0.500000".into()), Some("0.300000".into())));
        assert_eq!(parse_ini(&on).get("Video", "Gamma"), Some("1.0"));
        assert_eq!(with_sound(&on), None);
        let muted_again = edit_ini(&on, &[ConfigEdit::boolean("Audio", "AudioMuteOn", 1), ConfigEdit::new("Audio", "SoundVolume", "0.000000"), ConfigEdit::new("Audio", "MusicVolume", "0.000000")]);
        assert_eq!(with_sound(&muted_again), None, "a later choice stays");
    }

    #[test]
    fn whoever_hears_something_goes_on_hearing_it_when_the_tick_starts_to_work() {
        for (volume, muted) in [("SoundVolume=0.500000", false), ("MusicVolume=0.600000", false), ("SoundVolume=0.000000", true)] {
            let saved = format!("[Audio]\r\n{volume}\r\nAudioMuteOn=True\r\n");
            let once = mute_is_heeded(&saved).unwrap();
            assert_eq!(parse_ini(&once).bool("Audio", "AudioMuteOn"), Some(muted), "{volume}");
            assert_eq!(parse_ini(&once).get("Audio", &volume[..11]), parse_ini(&saved).get("Audio", &volume[..11]));
            assert_eq!(mute_is_heeded(&edit_ini(&once, &[ConfigEdit::boolean("Audio", "AudioMuteOn", 1)])), None, "a later tick stays");
        }
    }

    #[test]
    fn volumes_a_player_has_set_stay() {
        for (from, to) in [("AudioMuteOn=True", "AudioMuteOn=False"), ("SoundVolume=0.000000", "SoundVolume=0.200000"), ("SoundVolume=0.000000", "SoundVolume=0.010000"), ("MusicVolume=0.005000", "MusicVolume=0.800000"), ("MusicVolume=0.005000", "MusicVolume=0.000000"), ("MusicVolume=0.005000", "MusicVolume=0.010000"), ("OggVoiceVolume=0.000000", "OggVoiceVolume=0.400000")] {
            let own = MUTED.replace(from, to);
            assert_eq!(audio(&with_sound(&own).unwrap()), audio(&own), "{to}");
        }
    }

    #[test]
    fn sharp_textures_and_sound_leave_each_other_alone() {
        let both = with_sound(&for_a_computer(SHIPPED).unwrap()).unwrap();
        assert_eq!((for_a_computer(&both), with_sound(&both)), (None, None));
    }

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
