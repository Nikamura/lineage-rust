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
        | WindowId::OLYMPIAD_ABNORMAL_2 | WindowId::OLYMPIAD_TARGET | crate::duel::WINDOW_ID | crate::target_effects::WINDOW_ID | WindowId::BROADCAST_OBSERVER | WindowId::BROADCAST_GM_MSG
        | WindowId::BROADCAST_SPECIAL_MSG | WindowId::BROADCAST_TOP | WindowId::BROADCAST_PLAYER_0 | WindowId::BROADCAST_PLAYER_1
        | WindowId::BROADCAST_PARTY_0 | WindowId::BROADCAST_PARTY_1 | WindowId::BROADCAST_MSG);
    !overlay && crate::chat::ChatView::split_tab_of(id.0).is_none()
        && original_registration(id).is_none_or(|registration| registration.flags_argument & STYLE_NOFOCUSNEXT == 0)
}

/// The backgrounds of windows, by their names in the packages `L2UI` and `L2UI_CH3`. Listed one by one because many other
/// pictures are called "back" as well: the shade over an item that can't be used (`ChatBack`), icon frames, bars, chat.
/// Whatever is added here must have no alpha between 1 and 127, or doubling it changes its shape.
const WINDOW_BACKS: &[&str] = &[
    "action_back", "bloodhood_back", "bloodhoodsub1_back", "bloodhoodsub2_back", "bloodhoodsub3_back", "bloodhoodsub4_back",
    "bloodhoodsub5_back", "bloodhoodsub6_back1", "bloodhoodsub6_back2", "bloodhoodsub7_back", "board_back1", "board_back2",
    "calculate1_back", "calculate2_back", "calculate12_back", "empower_back", "fishing_back", "guide_back", "henna1_back", "henna2_back",
    "herochat_back", "herochat1_back", "herochat2_back", "herotower1_back", "herotower2_back", "inventory_back", "itemenchant_back",
    "macro1_back", "macro2_back", "macro3_back", "mainwndtabback", "manor1_back1", "manor1_back2", "manor2_back", "manor3_back",
    "manor4_back", "mapback", "mapinfo_back", "msn6_back1", "msn6_back2", "msn6_back3", "msn_back", "msn_back0", "msn_back2", "msn_back3",
    "msn_optionback", "msn_optionback2", "msn_optionback3", "msn_optionback4", "multicell_back", "myinfo_back", "npc1_back", "npc2_back",
    "npchtml_back", "option1_back", "option2_back", "option3_back", "partymatch1_back", "partymatch2_back", "partymatch3_back",
    "partymatch4_back", "petinterface_back1", "petinterface_back2", "petinterface_back31", "petinterface_back32", "petinterface_back33",
    "petition1_back", "petition2_back", "petition_fb_back", "petitionback", "questinfo_back", "questwndback", "recipe1_back",
    "recipe2_back", "recipe3_back", "recipe4_back", "recipe5_back", "refinewnd_back", "siege_back1", "siege_back2", "siege_back31",
    "siege_back32", "skill_back", "skillenchant_back", "skilltrain1", "skilltrain2", "ssq_back", "ssq_back1", "ssq_back1_1", "ssq_back2",
    "ssq_back3", "store1_back", "store2_back", "store3_back", "summon_back1", "summon_back2", "summon_back31", "summon_back32",
    "system2_back", "system_back", "systemmenu_back", "trade_back", "tutorial_back1", "tutorial_back2", "tutorial_back3", "warehouse_back",
];

pub fn is_window_back(texture: &str) -> bool {
    let Some((package, path)) = texture.split_once('.') else { return false };
    let name = path.rsplit('.').next().unwrap_or(path);
    (package.eq_ignore_ascii_case("L2UI_CH3") || package.eq_ignore_ascii_case("L2UI")) && WINDOW_BACKS.iter().any(|back| back.eq_ignore_ascii_case(name))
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
        for back in [crate::npc_viewer::NPC_HTML_BACK, crate::option::BACK, crate::train::LIST_BACK, crate::train::INFO_BACK,
            crate::recipe::MANUFACTURE_BACK, crate::command_channel::BACK, crate::gm_snoop::BACK] {
            assert!(is_window_back(back), "{back}");
        }
        for part in [crate::recipe::SHORTFALL, crate::shop::PRIVATE_BUY_COVER, crate::inventory::HENNA_EMPTY, crate::xdat_paint_inventory::ETC_DISABLED,
            crate::macros::EDIT, crate::recipe_tree::LEAF, crate::recipe_tree::COLLAPSED, crate::skills::ICON_BACK, crate::abnormal::ABNORMAL_BACK,
            crate::chat::CHATTING_BACK1, crate::minimap::EXPAND_BACK, "L2UI_CH3.OptionWnd.slider_back", "L2UI_CH3.Etc.textbackline"] {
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
