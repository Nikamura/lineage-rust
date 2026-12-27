//! Who has a flag before the name, and whose bot it is. The page hands over public lists of names with their countries and
//! developers, and one picture with all flags. Without them nothing is drawn.
use crate::characters::Label;
use crate::flags::{CELL, COLUMNS};
use killer_assets::textures::{TextureData, TextureFormatKind};
use killer_world::World;
use killer_world::world::EntityKind;
use std::collections::HashMap;
use std::sync::Arc;

const MIPS: u32 = 4;
/// Of the line with the developer. Titles are white.
pub const BY_COLOR: [u8; 3] = [196, 222, 250];
/// What is over the head, such as speech or the sign of a shop, makes this much room for that line.
const BY_HEIGHT: f32 = 14.0;

#[derive(Clone, Default)]
pub struct Flags {
    cells: HashMap<String, u16>,
    sheet: Option<Arc<TextureData>>,
    developers: HashMap<String, Arc<str>>,
}

impl Flags {
    /// The sheet as pixels of RGBA. Whether it is one.
    pub fn set_sheet(&mut self, width: u32, height: u32, pixels: Vec<u8>) -> bool {
        if width != (CELL.0 * COLUMNS) as u32 || height == 0 || height > 4096 || !height.is_multiple_of(CELL.1 as u32) || pixels.len() != (width * height * 4) as usize {
            return false;
        }
        let mut mips = vec![pixels];
        for level in 1..MIPS {
            let half = halved(&mips[level as usize - 1], (width >> (level - 1)) as usize, (height >> (level - 1)) as usize);
            mips.push(half);
        }
        self.sheet = Some(Arc::new(TextureData { width, height, format: TextureFormatKind::Rgba8, mips }));
        true
    }

    pub fn sheet(&self) -> Option<Arc<TextureData>> {
        self.sheet.clone()
    }

    /// Replaces the list: names, and the cell of the sheet for each.
    pub fn set_list(&mut self, names: Vec<String>, cells: Vec<u16>) {
        self.cells = names.into_iter().zip(cells).collect();
    }

    /// Replaces the list of bots, and the developer of each.
    pub fn set_developers(&mut self, names: Vec<String>, developers: Vec<String>) {
        let mut lines: HashMap<String, Arc<str>> = HashMap::new();
        self.developers = names.into_iter().zip(developers).map(|(name, developer)| {
            let line = lines.entry(developer).or_insert_with_key(|developer| format!("by {developer}").into());
            (name, line.clone())
        }).collect();
    }

    /// Notes the flag and the developer of every character on the lists. A monster of the same name has neither.
    pub fn mark(&self, world: &World, labels: &mut [Label], flags: bool) {
        let count = self.sheet.as_ref().filter(|_| flags).map_or(0, |sheet| COLUMNS * (sheet.height as i32 / CELL.1));
        if (count == 0 || self.cells.is_empty()) && self.developers.is_empty() { return; }
        for label in labels.iter_mut().filter(|label| label.name_visible) {
            let entity = world.me.as_ref().filter(|me| me.object_id == label.object_id).or_else(|| world.entities.get(&label.object_id));
            if entity.is_some_and(|entity| matches!(entity.kind, EntityKind::Player { .. })) {
                label.flag = self.cells.get(&label.name).copied().filter(|cell| i32::from(*cell) < count);
                // The server gives a bot without a title of its own the same words as its title.
                label.by = self.developers.get(&label.name).filter(|by| ***by != *label.title).cloned();
                if label.by.is_some() {
                    for sign in [&mut label.store_sign, &mut label.speech].into_iter().flatten() { sign.screen[1] -= BY_HEIGHT; }
                }
            }
        }
    }
}

fn halved(pixels: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len() / 4);
    for y in 0..height / 2 {
        for x in 0..width / 2 {
            let at = |dx: usize, dy: usize| &pixels[((y * 2 + dy) * width + x * 2 + dx) * 4..][..4];
            let four = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
            let alpha: u32 = four.iter().map(|pixel| u32::from(pixel[3])).sum();
            for channel in 0..3 {
                // What is see-through has no colour to add.
                let sum: u32 = four.iter().map(|pixel| u32::from(pixel[channel]) * u32::from(pixel[3])).sum();
                out.push(sum.checked_div(alpha).unwrap_or(0) as u8);
            }
            out.push((alpha / 4) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui2d::tests::me;

    fn sheet() -> Vec<u8> { [200, 100, 50, 255].repeat(512 * 24) }

    fn label(world: &World, id: i32) -> Label {
        let entity = world.entities.get(&id).or(world.me.as_ref()).unwrap();
        Label { object_id: id, name: entity.name.clone(), ..crate::ui2d::tests::label_at(100.0, 100.0) }
    }

    #[test]
    fn players_on_the_list_have_a_flag_and_nobody_else() {
        let mut world = World::default();
        let own = me();
        for (id, name) in [(11, "Sakura"), (12, "Nobody"), (13, "Sakura")] {
            let mut entity = own.clone();
            (entity.object_id, entity.name) = (id, name.into());
            if id == 13 { entity.kind = EntityKind::Npc { npc_id: 1, rhand: 0, chest: 0, lhand: 0, attackable: true }; }
            world.entities.insert(id, entity);
        }
        world.me = Some(own.clone());
        let mut flags = Flags::default();
        let marked = |flags: &Flags| {
            let mut labels: Vec<_> = [own.object_id, 11, 12, 13].map(|id| label(&world, id)).into();
            flags.mark(&world, &mut labels, true);
            labels.iter().map(|label| label.flag).collect::<Vec<_>>()
        };
        flags.set_list(vec![own.name.clone(), "Sakura".into()], vec![3, 5]);
        assert_eq!(marked(&flags), [None; 4], "not before the picture is there");
        assert!(flags.set_sheet(512, 24, sheet()));
        assert_eq!(marked(&flags), [Some(3), Some(5), None, None]);
        flags.set_list(vec!["Nobody".into(), "Sakura".into()], vec![0, 16]);
        assert_eq!(marked(&flags), [None, None, Some(0), None], "a new list replaces the old one, and a cell outside the picture is no flag");
    }

    #[test]
    fn a_bot_names_its_developer_over_its_own_title() {
        let mut world = World::default();
        let own = me();
        for (id, name, title) in [(11, "MotherGoose", "Eat Your Bread"), (12, "Honkules", "by KKK"), (13, "MotherGoose", ""), (14, "Nobody", "")] {
            let mut entity = own.clone();
            (entity.object_id, entity.name, entity.title) = (id, name.into(), title.into());
            if id == 13 { entity.kind = EntityKind::Npc { npc_id: 1, rhand: 0, chest: 0, lhand: 0, attackable: true }; }
            world.entities.insert(id, entity);
        }
        world.me = Some(own.clone());
        let sign = || killer_ui::store_sign::StoreSign { text: "Hi".into(), color: killer_ui::color::Argb(0), background: killer_ui::color::Argb(0), screen: [100.0, 60.0] };
        let marked = |lists: &Flags, flags| {
            let mut labels: Vec<_> = [own.object_id, 11, 12, 13, 14].map(|id| {
                let title = world.entities.get(&id).map_or(String::new(), |entity| entity.title.clone());
                Label { title, speech: Some(sign()), ..label(&world, id) }
            }).into();
            lists.mark(&world, &mut labels, flags);
            labels
        };
        let mut lists = Flags::default();
        lists.set_developers(vec!["MotherGoose".into(), "Honkules".into(), own.name.clone()], vec!["KKK".into(), "KKK".into(), "AmberFox".into()]);
        let labels = marked(&lists, false);
        assert_eq!(labels.iter().map(|label| label.by.as_deref()).collect::<Vec<_>>(), [Some("by AmberFox"), Some("by KKK"), None, None, None], "without the picture of the flags, and only once");
        assert_eq!(labels.iter().map(|label| label.speech.as_ref().unwrap().screen[1]).collect::<Vec<_>>(), [46.0, 46.0, 60.0, 60.0, 60.0]);
        assert_eq!(labels[1].title, "Eat Your Bread");
        assert!(lists.set_sheet(512, 24, sheet()));
        lists.set_list(vec!["MotherGoose".into()], vec![2]);
        assert_eq!([marked(&lists, true)[1].flag, marked(&lists, false)[1].flag], [Some(2), None], "the option hides only the flags");
        lists.set_developers(Vec::new(), Vec::new());
        assert!(marked(&lists, true).iter().all(|label| label.by.is_none()));
    }

    #[test]
    fn only_a_picture_of_whole_cells_is_a_sheet() {
        let mut flags = Flags::default();
        for (width, height, bytes) in [(512, 24, 7), (256, 48, 512 * 24 * 4), (512, 20, 512 * 20 * 4), (512, 0, 0), (512, u32::MAX / 24 * 24, 4)] {
            assert!(!flags.set_sheet(width, height, vec![0; bytes]), "{width}x{height}");
        }
        assert!(flags.sheet().is_none());
        assert!(flags.set_sheet(512, 24, sheet()));
        let sheet = flags.sheet().unwrap();
        assert_eq!(sheet.mips.iter().map(Vec::len).collect::<Vec<_>>(), [512 * 24 * 4, 256 * 12 * 4, 128 * 6 * 4, 64 * 3 * 4]);
        assert!(sheet.mips.iter().all(|mip| mip.chunks(4).all(|pixel| pixel == [200, 100, 50, 255])));
    }

    #[test]
    fn half_the_size_keeps_the_colour_beside_see_through_pixels() {
        assert_eq!(halved(&[80, 40, 20, 255, 0, 0, 0, 0, 80, 40, 20, 255, 0, 0, 0, 0], 2, 2), [80, 40, 20, 127]);
    }
}
