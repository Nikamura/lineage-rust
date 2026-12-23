//! The background of a window in use is solid, whatever the alpha of its picture.
//!
//! The game's pictures let 13 to 47 percent of the world through (`NPCHtml_BACK`, behind every NPC's text, is the clearest),
//! which leaves text hard to read over bright ground. In all of them alpha is either zero, outside the window, or above
//! one half, so doubling it closes the window and keeps its outline.

use crate::draw::DrawList;
use crate::window::{STYLE_NOFOCUSNEXT, WindowId};
use crate::window_owner::original_registration;

/// Alpha of a quad whose texture is drawn solid wherever it isn't fully clear.
pub const SOLID_ALPHA: f32 = 2.0;

/// What lies on the screen all the time or only reports something keeps the transparency of its pictures.
pub fn is_solid(id: WindowId) -> bool {
    let overlay = matches!(id, WindowId::PET_STATUS | WindowId::SUMMONED_STATUS | WindowId::SYSTEM_MSG | WindowId::ZONE_TITLE | WindowId::OBSERVER
        | WindowId::OLYMPIAD_CONTROL | WindowId::OLYMPIAD_PLAYER_1 | WindowId::OLYMPIAD_PLAYER_2 | WindowId::OLYMPIAD_ABNORMAL_1
        | WindowId::OLYMPIAD_ABNORMAL_2 | WindowId::OLYMPIAD_TARGET | WindowId::BROADCAST_OBSERVER | WindowId::BROADCAST_GM_MSG
        | WindowId::BROADCAST_SPECIAL_MSG | WindowId::BROADCAST_TOP | WindowId::BROADCAST_PLAYER_0 | WindowId::BROADCAST_PLAYER_1
        | WindowId::BROADCAST_PARTY_0 | WindowId::BROADCAST_PARTY_1 | WindowId::BROADCAST_MSG);
    !overlay && crate::chat::ChatView::split_tab_of(id.0).is_none()
        && original_registration(id).is_none_or(|registration| registration.flags_argument & STYLE_NOFOCUSNEXT == 0)
}

/// By the names of the game's pictures, without those of lines, bars and icons in a window.
pub fn is_window_back(texture: &str) -> bool {
    let name = texture.rsplit('.').next().unwrap_or(texture).to_ascii_lowercase();
    matches!(name.as_str(), "skilltrain1" | "skilltrain2" | "macro_edit")
        || name.contains("back") && !["textbackline", "minibar", "slider", "icon"].iter().any(|part| name.contains(part))
}

impl DrawList {
    /// Closes the backgrounds among the quads from `start` on.
    pub fn solid_backs_from(&mut self, start: usize) {
        let mut last = None;
        for quad in self.quads.iter_mut().skip(start) {
            // glyphs come in long runs of one texture
            let name = quad.texture.as_str();
            let back = match last {
                Some((known, back)) if std::ptr::eq(known, name) => back,
                _ => is_window_back(name),
            };
            last = Some((std::ptr::from_ref(name), back));
            if back && quad.color[3] == 1.0 {
                quad.color[3] = SOLID_ALPHA;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Argb;

    #[test]
    fn windows_are_solid_and_what_stays_on_the_screen_is_not() {
        for id in [WindowId::NPC_HTML, WindowId::ITEM_HTML, WindowId::SHOP, WindowId::MULTISELL, WindowId::INVENTORY, WindowId::MAIN,
            WindowId::QUEST_LIST_INFO, WindowId::BOARD, WindowId::OPTION, WindowId::DIALOG, WindowId::WARNING_DIALOG, WindowId::TUTORIAL_VIEWER] {
            assert!(is_solid(id), "{id:?}");
        }
        for id in [WindowId::CHAT, WindowId::SYSTEM_MSG, WindowId::STATUS, WindowId::TARGET, WindowId::ABNORMAL_STATUS, WindowId::PARTY_STATUS,
            WindowId::PET_STATUS, WindowId::SHORTCUT, WindowId::MENU, WindowId::RADAR, WindowId::ZONE_TITLE] {
            assert!(!is_solid(id), "{id:?}");
        }
    }

    #[test]
    fn backgrounds_are_known_by_name() {
        for back in [crate::npc_viewer::NPC_HTML_BACK, crate::option::BACK, crate::train::LIST_BACK, crate::train::INFO_BACK, crate::macros::EDIT] {
            assert!(is_window_back(back), "{back}");
        }
        for part in ["L2UI_CH3.macrownd.macro_edit_Drag", "L2UI_CH3.OptionWnd.slider_back", "L2UI_CH3.Etc.textbackline"] {
            assert!(!is_window_back(part), "{part}");
        }
    }

    #[test]
    fn only_backgrounds_at_full_strength_become_solid() {
        let mut list = DrawList::default();
        let back = crate::npc_viewer::NPC_HTML_BACK;
        list.draw_texture(0, 0, 310, 381, 0, 0, 300, 256, back, 1.0);
        let start = list.quads.len();
        list.draw_texture(0, 0, 310, 381, 0, 0, 300, 256, back, 1.0);
        list.draw_texture(0, 0, 8, 8, 0, 0, 8, 8, "L2UI_CH3.Etc.textbackline", 1.0);
        list.draw_texture(0, 0, 32, 32, 0, 0, 32, 32, "icon.weapon_small_sword_i00", 1.0);
        list.draw_fill(0, 0, 8, 8, Argb(0x80000000));
        list.transparent = true;
        list.draw_texture(0, 0, 310, 381, 0, 0, 300, 256, back, 1.0);
        let before: Vec<f32> = list.quads.iter().map(|quad| quad.color[3]).collect();
        list.solid_backs_from(start);
        let after: Vec<f32> = list.quads.iter().map(|quad| quad.color[3]).collect();
        assert_eq!(after[start], SOLID_ALPHA);
        assert_eq!((after[0], &after[start + 1..]), (before[0], &before[start + 1..]));
    }
}
