//! What the browser version starts with.

use crate::ui_option_config::{ConfigEdit, edit_ini};
use killer_ui::ini::parse_ini;

/// Says in the player's option file that `for_a_computer` has been through it.
const MARK: (&str, &str) = ("Video", "SharpOnComputers");

/// Says in the player's option file that `with_shadows` has nothing left to do.
const SHADOW_MARK: (&str, &str) = ("Video", "ShadowsOnComputers");

/// How far away people are drawn, as "Lower Detail" does in this client. The shipped range, two thirds of it, hides a fifth of
/// Giran's square from a player in its corner.
pub const PAWN_CLIPPING: f32 = 1.5;

/// The option file with "Lower Detail" switched off, or nothing if that has been done before.
///
/// The game ships with it on, which means the blurriest textures and no grass, and every copy a browser saved has inherited
/// it. So it is switched off once for everybody, and the mark leaves what the player chooses afterwards alone. A player who
/// switched it off before keeps the rest of their options too.
///
/// "Lower Detail" also hides the shadows under people, so they appear with it off.
pub fn for_a_computer(text: &str) -> Option<String> {
    let ini = parse_ini(text);
    if ini.get(MARK.0, MARK.1).is_some() {
        return None;
    }
    let mut edits = vec![ConfigEdit::boolean(MARK.0, MARK.1, 1), ConfigEdit::boolean(SHADOW_MARK.0, SHADOW_MARK.1, 1)];
    if ini.bool("Video", "IsKeepMinFrameRate") != Some(false) {
        edits.push(ConfigEdit::boolean("Video", "IsKeepMinFrameRate", 0));
        edits.push(ConfigEdit::boolean("Video", "PawnShadow", 1));
        if ini.get("ClippingRange", "Pawn").and_then(|range| range.parse().ok()).unwrap_or(1.0) < PAWN_CLIPPING {
            edits.push(ConfigEdit::new("ClippingRange", "Pawn", format!("{PAWN_CLIPPING:.6}")));
        }
    }
    Some(edit_ini(text, &edits))
}

/// The option file with the shadows under people on, or nothing if that has been done before.
///
/// `for_a_computer` used to switch them off, so a file it has been through may say so without the player having chosen it.
/// One it has not been through holds the player's own choice, and whoever went back to "Lower Detail" keeps that as it is.
pub fn with_shadows(text: &str) -> Option<String> {
    let ini = parse_ini(text);
    if ini.get(SHADOW_MARK.0, SHADOW_MARK.1).is_some() {
        return None;
    }
    let mut edits = vec![ConfigEdit::boolean(SHADOW_MARK.0, SHADOW_MARK.1, 1)];
    if ini.get(MARK.0, MARK.1).is_some() && ini.bool("Video", "IsKeepMinFrameRate") == Some(false) {
        edits.push(ConfigEdit::boolean("Video", "PawnShadow", 1));
    }
    Some(edit_ini(text, &edits))
}

/// Says in the player's option file that `with_distance` has been through it.
const DISTANCE_MARK: (&str, &str) = ("Video", "FarOnComputers");
/// The shortest and the longest "Terrain" of the game's options. The game ships with the first.
const SHIPPED_RANGES: [(&str, f32); 4] = [("Terrain", 4.0), ("Actor", 4.0), ("StaticMesh", 2.0), ("StaticMeshLod", 4.0)];
const FAR_RANGES: [(&str, f32); 4] = [("Terrain", 8.0), ("Actor", 6.0), ("StaticMesh", 4.0), ("StaticMeshLod", 6.0)];

/// The option file with the farthest view the options offer instead of the nearest, or nothing if that has been done before.
///
/// Whoever has another distance has chosen it, and whoever went back to "Lower Detail" sees no farther than that allows.
pub fn with_distance(text: &str) -> Option<String> {
    let ini = parse_ini(text);
    if ini.get(DISTANCE_MARK.0, DISTANCE_MARK.1).is_some() {
        return None;
    }
    let shipped = |(key, shipped)| ini.get("ClippingRange", key).and_then(|range| range.trim().parse::<f32>().ok()) == Some(shipped);
    let mut edits = vec![ConfigEdit::boolean(DISTANCE_MARK.0, DISTANCE_MARK.1, 1)];
    if SHIPPED_RANGES.into_iter().all(shipped) {
        edits.extend(FAR_RANGES.map(|(key, range)| ConfigEdit::new("ClippingRange", key, format!("{range:.6}"))));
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

/// Whether two option files of a viewer differ in nothing but how loud it is.
pub fn same_but_for_volumes(a: &str,b: &str) -> bool {
    fn rest(text: &str) -> impl Iterator<Item=&str> {
        text.lines().filter(|line|!line.starts_with("SoundVolume=") && !line.starts_with("MusicVolume="))
    }
    rest(a).eq(rest(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_volume_alone_is_no_change_of_the_picture() {
        let text="[ClippingRange]\r\nTerrain=8\r\n[Audio]\r\nSoundVolume=0.5\r\nMusicVolume=0.3\r\n";
        assert!(same_but_for_volumes(text,&text.replace("0.5","0").replace("0.3","1")));
        assert!(!same_but_for_volumes(text,&text.replace("=8","=12")));
    }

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
    fn everybody_sees_farther_once_unless_they_chose_a_distance() {
        const NEAR: &str = "[ClippingRange]\r\nTerrain=4.000000\r\nActor=4.000000\r\nStaticMesh=2.000000\r\nStaticMeshLod=4.000000\r\nPawn=1.000000\r\n";
        let ranges = |text: &str| ["Terrain", "Actor", "StaticMesh", "StaticMeshLod", "Pawn"].map(|key| parse_ini(text).get("ClippingRange", key).unwrap().parse::<f32>().unwrap());
        let far = with_distance(NEAR).unwrap();
        assert_eq!(ranges(&far), [8.0, 6.0, 4.0, 6.0, 1.0]);
        assert_eq!(with_distance(&far), None);
        let near_again = edit_ini(&far, &SHIPPED_RANGES.map(|(key, range)| ConfigEdit::new("ClippingRange", key, format!("{range:.6}"))));
        assert_eq!(with_distance(&near_again), None, "a later choice stays");
        let chosen = NEAR.replace("Terrain=4.0", "Terrain=6.0").replace("StaticMesh=2.0", "StaticMesh=3.0");
        assert_eq!(ranges(&with_distance(&chosen).unwrap()), ranges(&chosen));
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
        assert_eq!((ini.bool("Video", "IsKeepMinFrameRate"), ini.bool("Video", "RenderDeco"), ini.bool("Video", "PawnShadow")), (Some(false), Some(true), Some(true)));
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

    /// What `for_a_computer` left behind while shadows started off.
    fn saved_without_shadows() -> String {
        SHIPPED.replace("PawnShadow=True", "PawnShadow=False\r\nSharpOnComputers=True").replace("IsKeepMinFrameRate=True", "IsKeepMinFrameRate=False")
    }

    fn shadows(text: &str) -> Option<bool> { parse_ini(text).bool("Video", "PawnShadow") }

    #[test]
    fn a_saved_file_gets_shadows_once() {
        let saved = saved_without_shadows();
        assert_eq!(for_a_computer(&saved), None);
        let on = with_shadows(&saved).unwrap();
        assert_eq!(shadows(&on), Some(true));
        assert_eq!(parse_ini(&on).get("ClippingRange", "Pawn"), Some("1.000000"));
        let off_again = edit_ini(&on, &[ConfigEdit::boolean("Video", "PawnShadow", 0)]);
        assert_eq!(with_shadows(&off_again), None, "a later choice stays");
    }

    #[test]
    fn a_new_player_who_switches_shadows_off_keeps_that() {
        let new = for_a_computer(SHIPPED).unwrap();
        let off = edit_ini(&new, &[ConfigEdit::boolean("Video", "PawnShadow", 0)]);
        assert_eq!((for_a_computer(&off), with_shadows(&off)), (None, None));
    }

    #[test]
    fn shadows_leave_earlier_choices_alone() {
        let lower = saved_without_shadows().replace("IsKeepMinFrameRate=False", "IsKeepMinFrameRate=True");
        let ini = parse_ini(&with_shadows(&lower).unwrap());
        assert_eq!((ini.bool("Video", "IsKeepMinFrameRate"), ini.bool("Video", "PawnShadow")), (Some(true), Some(false)));
        let on = saved_without_shadows().replace("PawnShadow=False", "PawnShadow=True");
        assert_eq!(shadows(&with_shadows(&on).unwrap()), Some(true));
        // Sharp and without shadows before this client ever touched the file: both are the player's own.
        let own = SHIPPED.replace("IsKeepMinFrameRate=True", "IsKeepMinFrameRate=False").replace("PawnShadow=True", "PawnShadow=False");
        let once = for_a_computer(&own).unwrap();
        assert_eq!((shadows(&once), with_shadows(&once)), (Some(false), None));
        assert_eq!(shadows(&with_shadows(&own).unwrap()), Some(false));
    }

    #[test]
    fn the_steps_of_touch_controls_bring_no_shadows() {
        // Touch controls only go through the sound steps (`startingOptions` in worker.js).
        for saved in [SHIPPED.to_owned(), saved_without_shadows()] {
            let after = with_sound(&saved).unwrap();
            let after = mute_is_heeded(&after).unwrap();
            let (before, after) = (parse_ini(&saved), parse_ini(&after));
            for key in ["PawnShadow", "IsKeepMinFrameRate", SHADOW_MARK.1] {
                assert_eq!(after.get("Video", key), before.get("Video", key), "{key}");
            }
        }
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
