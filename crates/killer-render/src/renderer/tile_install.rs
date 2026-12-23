//! Puts a map tile on the graphics card in steps, so that somebody who draws on the same thread can do so in between.
//! Nothing of it is drawn, and none of its doors are in the way, before `show_tile`.

use super::*;

/// A tile that isn't complete yet. Other tiles may come and go meanwhile; when it goes itself, the steps do nothing and
/// say so by returning false.
pub struct TileInstall {
    name: String,
    /// That of the tile, which another one of the same name doesn't have. `None` if there is no such tile.
    number: Option<u64>,
    /// The projector of every draw that has one, by the number of the draw.
    projectors: rustc_hash::FxHashMap<usize, usize>,
    drawn: usize,
    turns: Turns,
    pub(super) packing: Packing,
}

impl Renderer {
    /// Starts a tile in the place of one of the same name. `summary` is about all the draws that will come.
    pub fn begin_tile(&mut self, name: &str, scene: &Scene, summary: DrawSummary) -> TileInstall {
        self.remove_tile(name);
        self.reserve_materials(summary.passes);
        let zone_count = scene.zones.len().max(usize::from(summary.highest_zone) + 1);
        let zone_base = self.zones.len() as u32;
        self.zones.extend((0..zone_count).map(|id| scene.zones.get(id).copied().unwrap_or_default()));
        self.zone_buffer = zone_buffer(&self.device, &self.zones, 0);
        self.uniform_slots.get_mut().groups.clear();
        self.begun += 1;
        self.tiles.push(GpuTile {
            number: self.begun,
            projectors: scene.projectors.clone(),
            visible_projectors: Vec::new(),
            moving: Vec::new(),
            name: name.to_owned(),
            zone_base,
            zone_count,
            lightmap_base: self.lightmaps.len(),
            lightmap_count: 0,
            visible: false,
            complete: false,
            fog_infos: scene.fog_infos.clone(),
            views: Vec::new(),
            view_ids: rustc_hash::FxHashMap::default(),
        });
        self.update_projector_visibility();
        let projectors = scene.projectors.iter().enumerate().flat_map(|(projector, state)| state.draws.iter().map(move |&draw| (draw, projector))).collect();
        TileInstall { name: name.to_owned(), number: Some(self.begun), projectors, drawn: 0, turns: Turns::default(), packing: Packing::new(&self.device) }
    }

    /// Prepares draws for a tile that is there already, to take the place of others with `exchange_draws`.
    pub fn begin_exchange(&self, name: &str) -> TileInstall {
        let number = self.tiles.iter().find(|tile| tile.name == name).map(|tile| tile.number);
        TileInstall { name: name.to_owned(), number, projectors: Default::default(), drawn: 0, turns: Turns::default(), packing: Packing::new(&self.device) }
    }

    fn installing(&self, install: &TileInstall) -> Option<usize> {
        self.tiles.iter().position(|tile| Some(tile.number) == install.number)
    }

    /// One lightmap group after the other, all of them before the first draw.
    pub fn install_lightmap(&mut self, install: &TileInstall, group: &killer_assets::scene::LightmapGroup) -> bool {
        let Some(tile) = self.installing(install) else { return false };
        let layers: Vec<_> = group.slices.iter().map(|mips| Arc::new(TextureData { width: group.width, height: group.height, format: group.format, mips: mips.clone() })).collect();
        let name = format!("{}#lightmap{}", install.name, self.tiles[tile].lightmap_count);
        let view = self.textures.data_array_view(&self.device, &self.queue, &name, &layers);
        self.lightmaps.push((view, layers.len() as u32));
        self.tiles[tile].lightmap_count += 1;
        true
    }

    /// The next draws of the scene, in its order.
    pub fn install_draws(&mut self, install: &mut TileInstall, draws: &[MeshDraw], textures: &mut dyn TextureSource) -> bool {
        let Some(tile) = self.installing(install) else { return false };
        for (draw, geometry) in draws.iter().zip(self.shared_geometry(draws)) {
            if let Some(mut gpu) = self.gpu_draw_geometry(draw, textures, tile, geometry) {
                install.turns.take(&mut gpu, draw);
                install.packing.add(&gpu, &draw.indices);
                gpu.projector = install.projectors.get(&install.drawn).copied();
                self.draws.prepare(gpu);
            }
            install.drawn += 1;
        }
        true
    }

    /// Moves some of the draws next to those of the same material, once all of them are there. Returns whether there are more.
    /// Whoever leaves this out gets the same picture with more work in every frame.
    pub fn pack_draws(&mut self, install: &mut TileInstall) -> bool {
        self.installing(install).is_some() && install.packing.step(&self.device, &self.queue, self.draws.coming_mut())
    }

    pub fn install_emitters(&mut self, install: &TileInstall, assets: &[killer_assets::scene::emitters::EmitterAsset], textures: &mut dyn TextureSource) -> bool {
        let Some(tile) = self.installing(install) else { return false };
        self.upload_particles(assets, textures, tile);
        true
    }

    /// What moves, after all the emitters: some of them are fastened to it.
    pub fn install_movers(&mut self, install: &TileInstall, assets: &[killer_assets::scene::movers::MovingAsset], textures: &mut dyn TextureSource) -> bool {
        let Some(tile) = self.installing(install) else { return false };
        self.upload_movers(assets, textures, tile);
        true
    }

    /// The last step: adds the lights in the sky and those with a glow. The tile still waits for `show_tile`.
    pub fn finish_tile(&mut self, install: TileInstall, scene: &Scene, textures: &mut dyn TextureSource) -> bool {
        let Some(tile) = self.installing(&install) else { return false };
        let zone_base = self.tiles[tile].zone_base;
        let sprite = |zone| DrawContext { ambient: Default::default(), kind: DrawKind::Sprite, sun_affect: false, zone, has_mask: false, lightmap_slices: 0, modulate_2x: false, fade: None, tint: None };
        for light in &scene.coronas {
            let Some(material) = self.gpu_material(&light.material, sprite(zone_base), None, None, textures, Vertices::Static) else { continue };
            let (vertices, indices) = self.quad_buffers();
            self.coronas.push(GpuCorona { light: light.clone(), state: crate::coronas::CoronaState::default(), vertices, indices, material, tile });
        }
        for body in &scene.sky_bodies {
            let zone = zone_base + u32::from(body.zone);
            let Some(material) = self.gpu_material(&body.material, sprite(zone), None, None, textures, Vertices::Static) else { continue };
            let (vertices, indices) = self.quad_buffers();
            self.bodies.push(GpuBody { body: body.clone(), vertices, indices, material, zone, tile });
        }
        let sky_zone = scene.sky_bodies.first().map_or(0, |body| zone_base + u32::from(body.zone));
        for flare in &scene.flares {
            let Some(material) = self.gpu_material(&flare_material(&flare.texture), sprite(sky_zone), None, None, textures, Vertices::Static) else { continue };
            let (vertices, indices) = self.quad_buffers();
            self.flares.push(GpuFlare { flare: flare.clone(), vertices, indices, material, tile });
        }
        self.terrain_range = scene.terrain_range;
        self.global_fog = scene.global_fog;
        self.fog_level = scene.global_fog.level;
        true
    }

    /// Shows a finished tile, at the same time as whoever calls this lets people walk on it.
    pub fn show_tile(&mut self, name: &str) -> bool {
        let Some(tile) = self.tiles.iter_mut().find(|tile| tile.name == name) else { return false };
        tile.visible = true;
        tile.complete = true;
        self.draws.show();
        true
    }

    /// Shows the prepared draws instead of those of the same kind, like `replace_draws`.
    pub fn exchange_draws(&mut self, name: &str, kind: DrawKind) -> bool {
        let Some(tile) = self.tiles.iter().position(|tile| tile.name == name) else { return false };
        let old = self.draws.remove_shown(|draw| draw.tile == tile && draw.kind == kind && !draw.is_decoration());
        self.release_draws(old);
        self.draws.show();
        true
    }

    /// Forgets what was prepared for a tile that is there already.
    pub fn abandon_exchange(&mut self) {
        let coming = self.draws.abandon();
        self.release_draws(coming);
    }

    pub fn add_tile(&mut self, name: &str, scene: &Scene, textures: &mut dyn TextureSource) {
        let mut install = self.begin_tile(name, scene, DrawSummary::of(&scene.draws));
        for group in &scene.lightmaps {
            self.install_lightmap(&install, group);
        }
        self.install_draws(&mut install, &scene.draws, textures);
        while self.pack_draws(&mut install) {}
        self.install_emitters(&install, &scene.emitters, textures);
        self.install_movers(&install, &scene.moving, textures);
        self.finish_tile(install, scene, textures);
        self.show_tile(name);
    }

    /// The names of the pictures on the graphics card, as `textures::array_key` and `textures::alpha_key` make them.
    pub fn held_textures(&self) -> std::collections::HashSet<String> {
        self.textures.held().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headless::Headless;
    use killer_assets::scene::{Vertex, texture_material};
    use killer_assets::textures::TextureFormatKind;

    struct White;

    impl TextureSource for White {
        fn texture(&mut self, _: &str) -> Arc<TextureData> {
            Arc::new(TextureData { width: 4, height: 4, format: TextureFormatKind::Rgba8, mips: vec![vec![255; 64]] })
        }
    }

    fn piece(x: f32, texture: &str) -> MeshDraw {
        let corner = |dx: f32, z: f32| Vertex { position: [x + dx, 0.0, z], normal: [0.0, -1.0, 0.0], uv: [0.0; 2], mask_uv: [0.0; 2], color: [1.0; 4] };
        MeshDraw {
            instances: Vec::new(),
            vertices: vec![corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0)],
            indices: vec![0, 2, 1],
            material: texture_material(texture),
            mask: None,
            kind: DrawKind::Terrain,
            sun_affect: false,
            pass: Pass::Opaque,
            zone: 0,
            lightmap: None,
            modulate_2x: true,
            sector: None,
            fade: None,
            tint: None,
            actor: None,
        }
    }

    fn scene(places: &[f32]) -> Scene {
        let zones = vec![ZoneLighting::default(), ZoneLighting { is_sky: true, ..Default::default() }];
        let projectors = vec![killer_assets::scene::projectors::ProjectorState { enabled: true, visibility: Default::default(), detail: 0, owners: Vec::new(), draws: vec![1] }];
        Scene { zones, projectors, draws: places.iter().map(|&x| piece(x, "ground")).collect(), terrain_range: places[0], ..Default::default() }
    }

    fn places(renderer: &Renderer) -> Vec<(f32, usize, u32, Option<usize>)> {
        renderer.draws.iter().map(|draw| (draw.center.x.floor(), draw.tile, draw.zone, draw.projector)).collect()
    }

    fn install(renderer: &mut Renderer, name: &str, scene: &Scene, draws: usize) -> TileInstall {
        let mut install = renderer.begin_tile(name, scene, DrawSummary::of(&scene.draws));
        for draw in &scene.draws[..draws] {
            assert!(renderer.install_draws(&mut install, std::slice::from_ref(draw), &mut White));
        }
        install
    }

    #[test]
    fn a_tile_installed_in_steps_is_the_same_and_shows_only_when_it_is_complete() {
        let (mut at_once, mut in_steps) = (Headless::new(64, 64).unwrap(), Headless::new(64, 64).unwrap());
        let (at_once, in_steps) = (at_once.renderer_mut(), in_steps.renderer_mut());
        let (first, second) = (scene(&[10.0, 20.0]), scene(&[30.0, 40.0, 50.0]));
        for renderer in [&mut *at_once, &mut *in_steps] { renderer.add_tile("22_22", &first, &mut White); }
        at_once.add_tile("22_23", &second, &mut White);
        let before = places(in_steps);
        let steps = install(in_steps, "22_23", &second, 3);
        assert_eq!(places(in_steps), before);
        assert_eq!(in_steps.terrain_range, 10.0);
        assert!(!in_steps.tiles[1].visible && !in_steps.tiles[1].complete);
        assert!(in_steps.finish_tile(steps, &second, &mut White));
        assert_eq!(places(in_steps), before);
        assert!(!in_steps.tiles[1].visible && !in_steps.tiles[1].complete);
        assert!(in_steps.show_tile("22_23"));
        assert_eq!(places(in_steps), places(at_once));
        assert_eq!(places(in_steps)[3], (40.0, 1, 2, Some(0)));
        assert_eq!(in_steps.terrain_range, 30.0);
        assert!(in_steps.tiles[1].visible && in_steps.tiles[1].complete);
        assert!(in_steps.held_textures().contains(&crate::textures::array_key(&["Ground".into()])));
    }

    #[test]
    fn a_tile_keeps_its_place_when_one_before_it_leaves_and_notices_when_it_is_gone() {
        let mut headless = Headless::new(64, 64).unwrap();
        let renderer = headless.renderer_mut();
        renderer.add_tile("22_22", &scene(&[10.0]), &mut White);
        let second = scene(&[30.0, 40.0]);
        let mut steps = install(renderer, "22_23", &second, 1);
        renderer.remove_tile("22_22");
        assert!(renderer.install_draws(&mut steps, &second.draws[1..], &mut White));
        assert!(renderer.finish_tile(steps, &second, &mut White) && renderer.show_tile("22_23"));
        assert_eq!(places(renderer), [(30.0, 0, 0, None), (40.0, 0, 0, Some(0))]);
        let mut steps = install(renderer, "22_24", &second, 1);
        renderer.clear();
        assert!(!renderer.install_draws(&mut steps, &second.draws[1..], &mut White));
        assert!(!renderer.finish_tile(steps, &second, &mut White) && !renderer.show_tile("22_24"));
        assert!(places(renderer).is_empty());
    }

    #[test]
    fn an_old_install_leaves_a_new_tile_of_the_same_name_alone() {
        let mut headless = Headless::new(64, 64).unwrap();
        let renderer = headless.renderer_mut();
        let (first, second) = (scene(&[10.0, 20.0]), scene(&[30.0, 40.0]));
        let mut old = install(renderer, "22_22", &first, 1);
        let mut new = install(renderer, "22_22", &second, 1);
        assert!(!renderer.install_draws(&mut old, &first.draws[1..], &mut White) && !renderer.pack_draws(&mut old));
        assert!(!renderer.finish_tile(old, &first, &mut White));
        assert!(renderer.install_draws(&mut new, &second.draws[1..], &mut White));
        assert!(renderer.finish_tile(new, &second, &mut White) && renderer.show_tile("22_22"));
        assert_eq!(places(renderer).iter().map(|place| place.0).collect::<Vec<_>>(), [30.0, 40.0]);
    }

    #[test]
    fn new_ground_takes_the_place_of_the_old_at_once() {
        let mut headless = Headless::new(64, 64).unwrap();
        let renderer = headless.renderer_mut();
        let mut tile = scene(&[10.0, 20.0]);
        tile.draws[1].kind = DrawKind::StaticMesh;
        renderer.add_tile("", &tile, &mut White);
        let mut steps = renderer.begin_exchange("");
        assert!(renderer.install_draws(&mut steps, &[piece(11.0, "ground")], &mut White));
        assert_eq!(places(renderer).len(), 2);
        assert!(renderer.exchange_draws("", DrawKind::Terrain));
        assert_eq!(places(renderer).iter().map(|place| place.0).collect::<Vec<_>>(), [20.0, 11.0]);
        renderer.install_draws(&mut steps, &[piece(12.0, "ground")], &mut White);
        renderer.abandon_exchange();
        assert!(renderer.exchange_draws("", DrawKind::Terrain));
        assert_eq!(places(renderer).iter().map(|place| place.0).collect::<Vec<_>>(), [20.0]);
    }
}
