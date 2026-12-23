//! The pieces of the loaded map. A town has tens of thousands of them and a view shows a few hundred, so an index by place
//! keeps the rest out of the frame.

use super::{GpuDraw, GpuMaterial};
use crate::camera::Frustum;
use glam::{Vec3, Vec4};
use killer_assets::scene::ZoneLighting;

/// Side of a cell, in world units. A map tile is 32768 wide.
const CELL: f32 = 2048.0;
/// A larger piece would stretch its cell too far, so every frame looks at it.
const LARGEST: f32 = 2.0 * CELL;
/// Keeps a piece that only just touches the view from being lost to rounding.
const MARGIN: f32 = 1.0;

#[derive(Default)]
pub(super) struct Draws {
    list: Vec<GpuDraw>,
    /// What is still being made. No frame looks at it, and the index stays as it is.
    coming: Vec<GpuDraw>,
    index: Option<Index>,
}

#[derive(Default)]
struct Index {
    cells: Vec<Cell>,
    placed: Vec<Placed>,
    everywhere: Vec<u32>,
    moving: Vec<u32>,
}

struct Cell {
    tile: usize,
    min: Vec3,
    max: Vec3,
    pieces: std::ops::Range<usize>,
}

#[derive(Clone, Copy)]
struct Placed {
    sphere: Vec4,
    draw: u32,
}

impl Draws {
    pub fn iter(&self) -> std::slice::Iter<'_, GpuDraw> {
        self.list.iter()
    }

    /// For changes that may move a piece or put it on another tile.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut GpuDraw> {
        self.index = None;
        self.list.iter_mut().chain(&mut self.coming)
    }

    pub fn materials_mut(&mut self) -> impl Iterator<Item = &mut GpuMaterial> {
        self.list.iter_mut().chain(&mut self.coming).map(|draw| &mut draw.material)
    }

    pub fn push(&mut self, draw: GpuDraw) {
        self.index = None;
        self.list.push(draw);
    }

    pub fn remove(&mut self, mut leaves: impl FnMut(&GpuDraw) -> bool) -> Vec<GpuDraw> {
        let mut removed = self.remove_shown(&mut leaves);
        removed.extend(self.coming.extract_if(.., |draw| leaves(draw)));
        removed
    }

    /// Leaves what is still being made alone.
    pub fn remove_shown(&mut self, mut leaves: impl FnMut(&GpuDraw) -> bool) -> Vec<GpuDraw> {
        let removed: Vec<_> = self.list.extract_if(.., |draw| leaves(draw)).collect();
        if !removed.is_empty() {
            self.index = None;
        }
        removed
    }

    /// Adds a piece that is drawn only after `show`.
    pub fn prepare(&mut self, draw: GpuDraw) {
        self.coming.push(draw);
    }

    pub fn show(&mut self) {
        if !self.coming.is_empty() {
            self.index = None;
            self.list.append(&mut self.coming);
        }
    }

    pub fn abandon(&mut self) -> Vec<GpuDraw> {
        std::mem::take(&mut self.coming)
    }

    pub fn get(&self, draw: u32) -> &GpuDraw {
        &self.list[draw as usize]
    }

    /// For changes that leave the place of the piece alone.
    pub fn get_mut(&mut self, draw: u32) -> &mut GpuDraw {
        &mut self.list[draw as usize]
    }

    /// The doors and other pieces that move.
    pub fn moving(&mut self, zones: &[ZoneLighting]) -> Vec<u32> {
        self.index(zones).moving.clone()
    }

    /// Everything that may be in view, in the order of the list. The sky and what moves are always part of it.
    pub fn near(&mut self, zones: &[ZoneLighting], frustum: &Frustum, tile_visible: impl Fn(usize) -> bool) -> Vec<u32> {
        let index = self.index(zones);
        let mut near = index.everywhere.clone();
        for cell in index.cells.iter().filter(|cell| tile_visible(cell.tile) && frustum.contains_box(cell.min, cell.max)) {
            let pieces = &index.placed[cell.pieces.clone()];
            near.extend(pieces.iter().filter(|piece| frustum.contains_sphere(piece.sphere.truncate(), piece.sphere.w)).map(|piece| piece.draw));
        }
        near.sort_unstable();
        near
    }

    fn index(&mut self, zones: &[ZoneLighting]) -> &Index {
        self.index.get_or_insert_with(|| Index::new(&self.list, zones))
    }
}

impl Index {
    fn new(list: &[GpuDraw], zones: &[ZoneLighting]) -> Self {
        let mut index = Self::default();
        let mut placed = Vec::with_capacity(list.len());
        for (number, draw) in (0..).zip(list) {
            if draw.moving.is_some() {
                index.moving.push(number);
            }
            let (min, max) = bounds(draw);
            let (center, radius) = ((min + max) / 2.0, (max - min).length() / 2.0);
            let is_sky = zones.get(draw.zone as usize).is_some_and(|zone| zone.is_sky);
            let fits_a_cell = radius <= LARGEST;
            if draw.moving.is_some() || is_sky || !fits_a_cell {
                index.everywhere.push(number);
                continue;
            }
            let cell = (center.truncate() / CELL).floor();
            // The piece's own sphere is the tighter one, but a terrain sector is tested by its box.
            let sphere = if draw.sector.is_some() { center.extend(radius) } else { draw.center.extend(draw.radius) };
            placed.push(((draw.tile, cell.x as i32, cell.y as i32), Placed { sphere: sphere + Vec4::W * MARGIN, draw: number }, min, max));
        }
        placed.sort_by_key(|(cell, ..)| *cell);
        for of_cell in placed.chunk_by(|a, b| a.0 == b.0) {
            let start = index.placed.len();
            index.placed.extend(of_cell.iter().map(|(_, piece, ..)| *piece));
            index.cells.push(Cell {
                tile: of_cell[0].0.0,
                min: of_cell.iter().fold(Vec3::INFINITY, |least, (_, _, min, _)| least.min(*min)) - MARGIN,
                max: of_cell.iter().fold(Vec3::NEG_INFINITY, |most, (.., max)| most.max(*max)) + MARGIN,
                pieces: start..index.placed.len(),
            });
        }
        index
    }
}

/// The box around everything a frame tests the piece by.
fn bounds(draw: &GpuDraw) -> (Vec3, Vec3) {
    let (min, max) = (draw.center - draw.radius, draw.center + draw.radius);
    draw.sector.map_or((min, max), |sector| (min.min(Vec3::from(sector.min)), max.max(Vec3::from(sector.max))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use crate::headless::Headless;
    use crate::textures::TextureSource;
    use killer_assets::scene::{DrawKind, MeshDraw, Pass, Scene, SectorBounds, Vertex, texture_material};
    use killer_assets::textures::{TextureData, TextureFormatKind};
    use std::sync::Arc;

    struct White;

    impl TextureSource for White {
        fn texture(&mut self, _: &str) -> Arc<TextureData> {
            Arc::new(TextureData { width: 4, height: 4, format: TextureFormatKind::Rgba8, mips: vec![vec![255; 64]] })
        }
    }

    /// Numbers that look random and are the same in every run.
    struct Scatter(u32);

    impl Scatter {
        fn within(&mut self, low: f32, high: f32) -> f32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            low + (high - low) * (self.0 >> 8) as f32 / (1 << 24) as f32
        }

        fn point(&mut self) -> Vec3 {
            Vec3::new(self.within(-40_000.0, 40_000.0), self.within(-40_000.0, 40_000.0), self.within(-3_000.0, 3_000.0))
        }
    }

    fn piece(center: Vec3, size: f32) -> MeshDraw {
        let corner = |x: f32, z: f32| Vertex { position: (center + Vec3::new(x, 0.0, z) * size).to_array(), normal: [0.0, -1.0, 0.0], uv: [0.0; 2], mask_uv: [0.0; 2], color: [1.0; 4] };
        MeshDraw {
            instances: Vec::new(),
            vertices: vec![corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)],
            indices: vec![0, 2, 1, 0, 3, 2],
            material: texture_material("white"),
            mask: None,
            kind: DrawKind::StaticMesh,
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

    /// A map tile with small, large and huge pieces, terrain sectors whose box is not quite where their vertices are, and a sky.
    fn scattered(scatter: &mut Scatter) -> Scene {
        let sky = ZoneLighting { is_sky: true, ..Default::default() };
        let mut scene = Scene { zones: vec![ZoneLighting::default(), sky], ..Default::default() };
        for number in 0..400 {
            let center = scatter.point();
            let mut draw = piece(center, if number % 40 == 7 { 9_000.0 } else { [40.0, 300.0, 900.0, 2_500.0][number % 4] });
            if number % 5 == 0 {
                let at = center + scatter.point() / 20.0;
                draw.sector = Some(SectorBounds { location: at.to_array(), min: (at - 1_024.0).to_array(), max: (at + 1_024.0).to_array() });
            }
            if number % 50 == 0 {
                draw.zone = 1;
            }
            scene.draws.push(draw);
        }
        scene
    }

    fn all_visible(_: usize) -> bool {
        true
    }

    #[test]
    fn nothing_in_view_is_left_out_and_most_of_the_rest_is() {
        let mut headless = Headless::new(64, 64).unwrap();
        let mut scatter = Scatter(7);
        let renderer = headless.renderer_mut();
        renderer.add_tile("22_22", &scattered(&mut scatter), &mut White);
        renderer.add_tile("22_23", &scattered(&mut scatter), &mut White);
        let (mut found, mut in_view) = (0, 0);
        for number in 0..300 {
            let eye = scatter.point();
            let camera = Camera { eye, target: scatter.point(), fov_x_deg: 60.0, near: 10.0, far: 60_000.0 };
            let frustum = camera.frustum(1.6);
            let shown = |tile: usize| number % 3 != 0 || tile == 1;
            let near = renderer.draws.near(&renderer.zones, &frustum, shown);
            assert!(near.is_sorted() && near.windows(2).all(|pair| pair[0] != pair[1]));
            for (number, draw) in (0..).zip(renderer.draws.iter()) {
                let boxed = draw.sector.is_some_and(|sector| frustum.contains_box(sector.min.into(), sector.max.into()));
                let visible = shown(draw.tile) && (boxed || frustum.contains_sphere(draw.center, draw.radius));
                assert!(near.binary_search(&number).is_ok() || !(visible || renderer.zones[draw.zone as usize].is_sky), "piece {number} seen from {eye}");
                in_view += usize::from(visible);
            }
            found += near.len();
        }
        assert!(in_view > 10_000 && found < 2 * in_view, "{found} pieces looked at for {in_view} in view");
    }

    #[test]
    fn a_spawned_piece_is_drawn_where_it_was_last_placed() {
        use ue2_level::Placement;
        let mut headless = Headless::new(64, 64).unwrap();
        let renderer = headless.renderer_mut();
        for name in ["22_22", "22_23"] {
            renderer.add_tile(name, &Scene { zones: vec![ZoneLighting::default()], ..Default::default() }, &mut White);
        }
        let origin = Placement { location: [100.0, 0.0, 0.0], rotation: [0; 3] };
        let draws = [piece(Vec3::new(200.0, 0.0, 0.0), 50.0)];
        assert!(!renderer.add_moving_spawned(7, "10_10", &draws, origin, &mut White), "no such tile");
        assert!(renderer.add_moving_spawned(7, "22_22", &draws, origin, &mut White));
        let center = |renderer: &crate::renderer::Renderer| renderer.draws.iter().map(|draw| draw.center).collect::<Vec<_>>();
        renderer.tick_movers(0.1);
        let made_at = center(renderer)[0];
        // sailed off and turned by a quarter: what was ahead is now to the side
        let place = Placement { location: [30_000.0, 500.0, -10.0], rotation: [0, 16384, 0] };
        renderer.place_spawned(7, place);
        renderer.place_spawned(8, origin);
        renderer.tick_movers(0.1);
        let offset = made_at - Vec3::from(origin.location);
        let expected = Vec3::from(place.location) + Vec3::new(-offset.y, offset.x, offset.z);
        assert!(center(renderer)[0].distance(expected) < 0.1, "{} is not {expected}", center(renderer)[0]);
        let near = |renderer: &mut crate::renderer::Renderer, at: Vec3| {
            let camera = Camera { eye: at - Vec3::Y * 1_000.0, target: at, fov_x_deg: 60.0, near: 10.0, far: 60_000.0 };
            !renderer.draws.near(&renderer.zones, &camera.frustum(1.0), all_visible).is_empty()
        };
        assert!(near(renderer, expected));
        // the same ship on the next tile takes the place of the old one
        assert!(renderer.add_moving_spawned(7, "22_23", &draws, origin, &mut White));
        assert_eq!(renderer.draws.iter().map(|draw| draw.tile).collect::<Vec<_>>(), [1]);
        assert!(!renderer.add_moving_spawned(7, "10_10", &draws, origin, &mut White));
        assert!(renderer.has_spawned(7), "it stays until there is another");
        renderer.remove_spawned(7);
        assert!(!renderer.has_spawned(7));
    }

    #[test]
    fn the_index_follows_what_is_loaded() {
        let mut headless = Headless::new(64, 64).unwrap();
        let renderer = headless.renderer_mut();
        let ahead = |x: f32| Scene { zones: vec![ZoneLighting::default()], draws: vec![piece(Vec3::new(x, 0.0, 0.0), 100.0)], ..Default::default() };
        let camera = Camera { eye: Vec3::new(0.0, -1_000.0, 0.0), target: Vec3::ZERO, fov_x_deg: 90.0, near: 10.0, far: 60_000.0 };
        let frustum = camera.frustum(1.0);
        let seen = |renderer: &mut crate::renderer::Renderer| renderer.draws.near(&renderer.zones, &frustum, all_visible).len();
        assert_eq!(seen(renderer), 0);
        renderer.add_tile("22_22", &ahead(0.0), &mut White);
        assert_eq!(seen(renderer), 1);
        renderer.add_tile("22_23", &ahead(200.0), &mut White);
        assert_eq!(seen(renderer), 2);
        assert!(renderer.add_spawned(9, "22_23", &ahead(-200.0).draws, &mut White));
        assert_eq!(seen(renderer), 3);
        assert!(renderer.has_spawned(9));
        renderer.remove_spawned(9);
        assert_eq!(seen(renderer), 2);
        let ground = |x: f32, fade: Option<[f32; 2]>| [MeshDraw { kind: DrawKind::Terrain, fade, ..piece(Vec3::new(x, 0.0, 0.0), 100.0) }];
        renderer.add_decorations("22_22", &ground(100.0, Some([0.0, 5_000.0])), &mut White);
        renderer.add_decorations("22_23", &ground(-100.0, Some([0.0, 5_000.0])), &mut White);
        assert_eq!(seen(renderer), 4);
        renderer.replace_draws("22_22", DrawKind::Terrain, &ground(0.0, None), &mut White);
        assert_eq!(seen(renderer), 5, "new ground keeps its plants");
        renderer.replace_draws("22_22", DrawKind::Terrain, &ground(50_000.0, None), &mut White);
        assert_eq!(seen(renderer), 4);
        renderer.remove_decorations();
        assert_eq!(seen(renderer), 2);
        renderer.replace_draws("22_22", DrawKind::StaticMesh, &ahead(50_000.0).draws, &mut White);
        assert_eq!(seen(renderer), 1);
        renderer.remove_tile("22_22");
        assert_eq!(renderer.draws.near(&renderer.zones, &frustum, |tile| tile == 0), [0], "the other tile takes its place");
        renderer.clear();
        assert_eq!(seen(renderer), 0);
    }
}
