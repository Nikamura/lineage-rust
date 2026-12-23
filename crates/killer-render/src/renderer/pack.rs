//! Puts the pieces of the map that have the same material next to each other, so that one draw covers all of them.

use super::{GpuDraw, MaterialId};
use killer_assets::scene::Vertex;

/// Side of the squares that decide which pieces are neighbours, in world units.
const SQUARE: f32 = 128.0;

impl GpuDraw {
    /// Whether it may be drawn together with its neighbours in the buffer.
    pub(super) fn joins(&self) -> bool {
        self.instances.is_none() && self.moving.is_none()
    }

    /// The turn, the material, the tile, the place and the number, in one because a frame compares thousands of them.
    pub(super) fn order(&self) -> u128 {
        let above = |bits: u32, value: u128, all: u128| all << bits | value.min((1 << bits) - 1);
        let first = above(24, self.material.index(), above(12, u128::from(self.turn), 0));
        above(48, u128::from(self.number), above(32, u128::from(self.place), above(12, self.tile as u128, first)))
    }
}

/// Near pieces get near numbers, so what is in view is mostly one stretch.
pub(super) fn place(center: glam::Vec3) -> u32 {
    let spread = |value: f32| (0..16).fold(0, |bits, bit| bits | (((value / SQUARE).floor() as i32 as u32 >> bit) & 1) << (2 * bit));
    spread(center.x) | spread(center.y) << 1
}

/// The most indices and pieces that one step moves, so that a frame has room for it.
const STEP_INDICES: usize = 1 << 16;
const STEP_PIECES: usize = 512;

/// One pair of buffers.
struct Group {
    /// The buffers the vertices came in, and where each one goes.
    sources: Vec<(wgpu::Buffer, u64)>,
    /// How many bytes there are of each.
    vertices: u64,
    indices: u64,
    /// How many indices are in their new place.
    moved: u32,
    buffers: Option<(wgpu::Buffer, wgpu::Buffer)>,
}

struct Piece {
    group: usize,
    /// What the pieces are sorted by.
    key: (u32, MaterialId, u32),
    number: u64,
    /// They count from the first vertex of the new buffer.
    indices: Box<[u32]>,
    /// Where the vertices of the piece begin there.
    first: u32,
}

/// Moves pieces into shared buffers in steps. They can be drawn at any time, before it as well as after.
pub(super) struct Packing {
    /// How many bytes a buffer may have.
    pub largest: u64,
    groups: Vec<Group>,
    pieces: Vec<Piece>,
    next: usize,
}

impl Packing {
    pub fn new(device: &wgpu::Device) -> Self {
        Self { largest: device.limits().max_buffer_size, groups: Vec::new(), pieces: Vec::new(), next: 0 }
    }

    /// Pieces that came in one buffer follow each other. All of them go into one group, unless that would be too large.
    pub fn add(&mut self, draw: &GpuDraw, indices: &[u32]) {
        let known = self.groups.last().and_then(|group| group.sources.last()).filter(|(source, _)| *source == draw.vertices).map(|(_, start)| *start);
        let vertices = if known.is_some() { 0 } else { draw.vertices.size() };
        let bytes = size_of_val(indices) as u64;
        let full = self.groups.last().is_none_or(|group| group.vertices + vertices > self.largest || group.indices + bytes > self.largest);
        if full {
            self.groups.push(Group { sources: Vec::new(), vertices: 0, indices: 0, moved: 0, buffers: None });
        }
        let number = self.groups.len() - 1;
        let group = &mut self.groups[number];
        let start = match known.filter(|_| !full) {
            Some(start) => start,
            None => {
                group.sources.push((draw.vertices.clone(), group.vertices));
                group.vertices += draw.vertices.size();
                group.vertices - draw.vertices.size()
            }
        };
        group.indices += bytes;
        let first = (start / size_of::<Vertex>() as u64) as u32 + draw.base_vertex as u32;
        self.pieces.push(Piece { group: number, key: (draw.turn, draw.material, draw.place), number: draw.number, indices: indices.into(), first });
    }

    /// The next step, after the last `add`. `draws` are in the order of their numbers, and some may have gone. Returns
    /// whether there is more to do.
    pub fn step(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, draws: &mut [GpuDraw]) -> bool {
        if self.groups.iter().any(|group| group.buffers.is_none()) {
            self.pieces.sort_by_key(|piece| (piece.group, piece.key));
            let mut encoder = device.create_command_encoder(&Default::default());
            for group in &mut self.groups {
                let buffer = |label, size, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
                let vertices = buffer("malhas do mapa", group.vertices, wgpu::BufferUsages::VERTEX);
                for (source, start) in group.sources.drain(..) {
                    encoder.copy_buffer_to_buffer(&source, 0, &vertices, start, source.size());
                }
                group.buffers = Some((vertices, buffer("índices do mapa", group.indices, wgpu::BufferUsages::INDEX)));
            }
            queue.submit([encoder.finish()]);
            return true;
        }
        let Some(number) = self.pieces.get(self.next).map(|piece| piece.group) else { return false };
        let group = &mut self.groups[number];
        let Some((vertices, buffer)) = &group.buffers else { return false };
        let start = group.moved;
        let mut together: Vec<u32> = Vec::with_capacity(STEP_INDICES);
        for piece in self.pieces[self.next..].iter_mut().take_while(|piece| piece.group == number).take(STEP_PIECES) {
            let indices = std::mem::take(&mut piece.indices);
            if !together.is_empty() && together.len() + indices.len() > STEP_INDICES {
                piece.indices = indices;
                break;
            }
            if let Ok(index) = draws.binary_search_by_key(&piece.number, |draw| draw.number) {
                let draw = &mut draws[index];
                (draw.vertices, draw.indices) = (vertices.clone(), buffer.clone());
                (draw.base_vertex, draw.first_index) = (0, start + together.len() as u32);
            }
            together.extend(indices.iter().map(|vertex| piece.first + vertex));
            self.next += 1;
        }
        queue.write_buffer(buffer, u64::from(start) * size_of::<u32>() as u64, bytemuck::cast_slice(&together));
        group.moved += together.len() as u32;
        self.next < self.pieces.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::Renderer;
    use crate::camera::Camera;
    use crate::environment::Environment;
    use crate::headless::Headless;
    use crate::textures::TextureSource;
    use glam::Vec3;
    use killer_assets::scene::{DrawKind, MeshDraw, Pass, Scene, ZoneLighting, texture_material};
    use killer_assets::textures::{TextureData, TextureFormatKind};
    use std::sync::Arc;

    /// Every name has its own colour.
    struct Colours;

    impl TextureSource for Colours {
        fn texture(&mut self, path: &str) -> Arc<TextureData> {
            let shade = path.bytes().fold(7u8, |sum, byte| sum.wrapping_mul(31).wrapping_add(byte));
            Arc::new(TextureData { width: 4, height: 4, format: TextureFormatKind::Rgba8, mips: vec![[shade, 255 - shade, shade / 2, 255].repeat(16)] })
        }
    }

    fn piece(x: f32, z: f32, texture: &str) -> MeshDraw {
        let corner = |dx: f32, dz: f32| Vertex { position: [x + dx, 0.0, z + dz], normal: [0.0, -1.0, 0.0], uv: [0.0; 2], mask_uv: [0.0; 2], color: [1.0; 4] };
        MeshDraw {
            instances: Vec::new(),
            vertices: vec![corner(-9.0, -9.0), corner(9.0, -9.0), corner(9.0, 9.0), corner(-9.0, 9.0)],
            indices: vec![0, 2, 1, 0, 3, 2],
            material: texture_material(texture),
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

    /// A wall of small squares in three colours.
    fn wall() -> Scene {
        let draws = (0..64).map(|n| piece((n % 8) as f32 * 20.0 - 70.0, (n / 8) as f32 * 20.0 - 70.0, ["red", "green", "blue"][n % 3])).collect();
        Scene { zones: vec![ZoneLighting::default(); 2], draws, ..Default::default() }
    }

    fn camera() -> Camera {
        Camera { eye: Vec3::new(0.0, -200.0, 0.0), target: Vec3::ZERO, fov_x_deg: 60.0, near: 10.0, far: 1000.0 }
    }

    fn joined_draws(renderer: &Renderer) -> usize {
        let draws = renderer.ordered(renderer.draws.iter(), Vec3::ZERO);
        draws.chunk_by(|a, b| a.material == b.material && b.base_vertex == a.base_vertex && b.first_index == a.first_index + a.index_count).count()
    }

    #[test]
    fn pieces_that_look_alike_share_a_material_and_a_draw_with_the_same_picture() {
        let picture = |separate: bool| {
            let mut headless = Headless::new(128, 128).unwrap();
            let mut scene = wall();
            if separate {
                // A name that nothing reads makes every material its own.
                for (n, draw) in scene.draws.iter_mut().enumerate() { draw.material.color_modifier = Some(n.to_string()); }
            }
            headless.upload(&scene, &mut Colours);
            let renderer = headless.renderer_mut();
            let counts = (renderer.shared.len(), joined_draws(renderer));
            (counts, headless.render(&camera(), &Environment::default()).unwrap())
        };
        let ((materials, draws), alone) = picture(true);
        assert_eq!((materials, draws), (64, 64));
        let ((materials, draws), together) = picture(false);
        assert_eq!((materials, draws), (3, 3));
        assert!(alone.chunks(4).collect::<std::collections::HashSet<_>>().len() >= 4);
        assert!(alone == together);
    }

    #[test]
    fn a_material_stays_as_long_as_somebody_uses_it() {
        let mut headless = Headless::new(64, 64).unwrap();
        let renderer = headless.renderer_mut();
        for name in ["22_22", "22_23"] { renderer.add_tile(name, &wall(), &mut Colours); }
        // The zones of another tile are others.
        assert_eq!(renderer.shared.len(), 6);
        renderer.remove_tile("22_22");
        assert_eq!(renderer.shared.len(), 3);
        for draw in renderer.draws.iter() { assert_eq!(renderer.shared.get(draw.material).context.zone, draw.zone); }
        let zone = |renderer: &Renderer| renderer.draws.iter().map(|draw| draw.zone).max();
        assert_eq!(zone(renderer), Some(0));
        assert!(renderer.add_spawned(5, "22_23", &[piece(0.0, 0.0, "red"), piece(0.0, 0.0, "white")], &mut Colours));
        assert_eq!(renderer.shared.len(), 4, "a new piece finds the material that was there");
        renderer.remove_spawned(5);
        assert_eq!(renderer.shared.len(), 3);
        renderer.clear();
        assert_eq!(renderer.shared.len(), 0);
        assert_eq!(renderer.materials.free.len() as u32, renderer.materials.next);
    }

    #[test]
    fn the_last_of_two_pieces_in_one_place_stays_the_one_that_is_seen() {
        let picture = |names: [&str; 3]| {
            let mut headless = Headless::new(64, 64).unwrap();
            // The first and the last look alike, so grouping alone would put the one between them on top.
            let draws = names.map(|name| piece(0.0, 0.0, name)).into();
            headless.upload(&Scene { zones: vec![ZoneLighting::default()], draws, ..Default::default() }, &mut Colours);
            let near = Camera { eye: Vec3::new(0.0, -20.0, 0.0), ..camera() };
            headless.render(&near, &Environment::default()).unwrap()
        };
        let [red, green] = ["red", "green"].map(|name| picture([name; 3]));
        assert!(red != green);
        assert!(picture(["red", "green", "red"]) == red);
        assert!(picture(["green", "red", "green"]) == green);
        assert!(picture(["red", "red", "green"]) == green);
    }

    #[test]
    fn only_pieces_that_cover_each_other_take_turns() {
        let turns = |draws: Vec<MeshDraw>| {
            let mut headless = Headless::new(64, 64).unwrap();
            headless.upload(&Scene { zones: vec![ZoneLighting::default()], draws, ..Default::default() }, &mut Colours);
            headless.renderer_mut().draws.iter().map(|draw| draw.turn).collect::<Vec<_>>()
        };
        assert_eq!(turns(vec![piece(0.0, 0.0, "red"), piece(5.0, 0.0, "green"), piece(5.0, 5.0, "red")]), [0, 0, 1]);
        assert_eq!(turns(vec![piece(0.0, 0.0, "red"), piece(18.0, 0.0, "green"), piece(36.0, 0.0, "red")]), [0, 0, 0], "side by side");
        let mut above = piece(0.0, 0.0, "red");
        for vertex in &mut above.vertices { vertex.position[1] -= 4.0; }
        assert_eq!(turns(vec![piece(0.0, 0.0, "red"), piece(0.0, 0.0, "green"), above]), [0, 0, 0], "well above");
    }

    #[test]
    fn a_ship_that_looks_like_the_map_moves_alone() {
        use ue2_level::Placement;
        let picture = |alike: bool| {
            let mut headless = Headless::new(128, 128).unwrap();
            let mut scene = wall();
            for draw in &mut scene.draws { draw.material = texture_material("red"); }
            headless.renderer_mut().add_tile("22_22", &scene, &mut Colours);
            let mut ship = piece(0.0, 0.0, "red");
            // A name that nothing reads gives it a material of its own.
            if !alike { ship.material.color_modifier = Some("ship".into()); }
            let place = |x: f32| Placement { location: [x, -20.0, 0.0], rotation: [0; 3] };
            let renderer = headless.renderer_mut();
            assert!(renderer.add_moving_spawned(7, "22_22", &[ship], place(0.0), &mut Colours));
            let count = joined_draws(renderer);
            renderer.place_spawned(7, place(95.0));
            renderer.tick_movers(0.1);
            let (ships, map): (Vec<_>, Vec<_>) = renderer.draws.iter().partition(|draw| draw.moving.is_some());
            assert_eq!((ships.len(), map.len()), (1, 64));
            assert!(!ships[0].joins() && map.iter().all(|draw| draw.joins() && draw.vertices != ships[0].vertices && draw.indices != ships[0].indices));
            assert!(ships[0].center.x > 90.0 && map.iter().all(|draw| draw.center.x < 90.0));
            assert_eq!(count, 2, "the map in one draw, and the ship");
            headless.render(&camera(), &Environment::default()).unwrap()
        };
        assert!(picture(true) == picture(false));
    }

    #[test]
    fn every_pass_of_a_piece_comes_before_the_next_piece() {
        use l2_catalog::BlendFactor;
        let picture = |shines: bool, alike: bool| {
            let mut headless = Headless::new(64, 64).unwrap();
            // A shine added to an opaque base: the base of the second piece hides the shine of the first.
            let mut draw = piece(0.0, 0.0, "green");
            for vertex in &mut draw.vertices { vertex.color = [0.1; 4]; }
            let plain = draw.clone();
            let shine = l2_catalog::Pass { src: BlendFactor::One, dst: BlendFactor::One, alpha_blend: true, z_write: false, ..draw.material.passes[0].clone() };
            draw.material.passes.push(shine);
            let mut second = if shines { draw.clone() } else { plain.clone() };
            if !shines { draw = plain; }
            // A name that nothing reads gives it a material of its own.
            if !alike { second.material.color_modifier = Some("second".into()); }
            headless.upload(&Scene { zones: vec![ZoneLighting::default()], draws: vec![draw, second], ..Default::default() }, &mut Colours);
            assert_eq!(headless.renderer_mut().shared.len(), if alike { 1 } else { 2 });
            headless.render(&Camera { eye: Vec3::new(0.0, -20.0, 0.0), ..camera() }, &Environment::default()).unwrap()
        };
        assert!(picture(true, true) == picture(true, false));
        assert!(picture(true, true) != picture(false, true), "the shine can be seen");
    }

    #[test]
    fn a_two_sided_piece_covers_one_that_faces_the_other_way() {
        let picture = |names: [&str; 3], reversed: usize| {
            let mut draws: Vec<_> = names.map(|name| piece(0.0, 0.0, name)).into();
            for draw in &mut draws { draw.material.passes[0].two_sided = true; }
            draws[reversed].indices.reverse();
            let mut headless = Headless::new(64, 64).unwrap();
            headless.upload(&Scene { zones: vec![ZoneLighting::default()], draws, ..Default::default() }, &mut Colours);
            headless.render(&Camera { eye: Vec3::new(0.0, -20.0, 0.0), ..camera() }, &Environment::default()).unwrap()
        };
        for reversed in 0..3 {
            let [red, green] = ["red", "green"].map(|name| picture([name; 3], reversed));
            assert!(red != green);
            assert!(picture(["red", "green", "red"], reversed) == red, "{reversed}");
            assert!(picture(["green", "red", "green"], reversed) == green, "{reversed}");
        }
    }

    #[test]
    fn a_tile_is_packed_in_small_steps_while_another_one_goes() {
        let scene = || {
            let mut scene = wall();
            let row = scene.draws.clone();
            for depth in 1..30 {
                scene.draws.extend(row.iter().cloned().map(|mut draw| { for vertex in &mut draw.vertices { vertex.position[1] += depth as f32; } draw }));
            }
            scene
        };
        let picture = |packed: bool| {
            let mut headless = Headless::new(64, 64).unwrap();
            let (renderer, scene) = (headless.renderer_mut(), scene());
            renderer.add_tile("22_21", &wall(), &mut Colours);
            let mut install = renderer.begin_tile("22_22", &scene, Default::default());
            assert!(renderer.install_draws(&mut install, &scene.draws, &mut Colours));
            let mut steps = 0;
            while packed && renderer.pack_draws(&mut install) {
                steps += 1;
                if steps == 2 { renderer.remove_tile("22_21"); }
            }
            renderer.remove_tile("22_21");
            assert!(!packed || steps >= scene.draws.len() / STEP_PIECES, "{steps}");
            assert!(renderer.finish_tile(install, &scene, &mut Colours) && renderer.show_tile("22_22"));
            assert_eq!(joined_draws(renderer) == 3, packed);
            headless.render(&camera(), &Environment::default()).unwrap()
        };
        assert!(picture(true) == picture(false));
        // One that goes itself is left alone.
        let mut headless = Headless::new(64, 64).unwrap();
        let renderer = headless.renderer_mut();
        let mut install = renderer.begin_tile("22_22", &scene(), Default::default());
        assert!(renderer.install_draws(&mut install, &scene().draws, &mut Colours) && renderer.pack_draws(&mut install));
        renderer.remove_tile("22_22");
        assert!(!renderer.pack_draws(&mut install));
    }

    #[test]
    fn the_last_piece_is_seen_before_during_and_after_packing() {
        /// Dark on one side and bright on the other.
        struct Halves;
        impl TextureSource for Halves {
            fn texture(&mut self, _: &str) -> Arc<TextureData> {
                let row = [[20, 20, 20, 255], [20, 20, 20, 255], [240, 240, 240, 255], [240, 240, 240, 255]].concat();
                Arc::new(TextureData { width: 4, height: 4, format: TextureFormatKind::Rgba8, mips: vec![row.repeat(4)] })
            }
        }
        let shaded = |u: f32| {
            let mut draw = piece(300.0, 0.0, "halves");
            for vertex in &mut draw.vertices { vertex.uv = [u, 0.5]; }
            draw
        };
        // As many pieces elsewhere as let the first step end between the two in one place.
        let elsewhere: Vec<_> = (1..STEP_PIECES).map(|n| piece(10.0, 100.0 + n as f32 * 20.0, "halves")).collect();
        let picture = |first: f32, second: f32, steps: usize, largest: Option<u64>| {
            let mut headless = Headless::new(64, 64).unwrap();
            let renderer = headless.renderer_mut();
            let scene = Scene { zones: vec![ZoneLighting::default()], ..Default::default() };
            let mut install = renderer.begin_tile("22_22", &scene, Default::default());
            if let Some(largest) = largest { install.packing.largest = largest; }
            for batch in [[elsewhere.as_slice(), &[shaded(first)]].concat(), vec![shaded(second)]] {
                assert!(renderer.install_draws(&mut install, &batch, &mut Halves));
            }
            for _ in 0..steps { renderer.pack_draws(&mut install); }
            assert!(renderer.finish_tile(install, &scene, &mut Halves) && renderer.show_tile("22_22"));
            let mut buffers: Vec<&wgpu::Buffer> = Vec::new();
            for draw in renderer.draws.iter() { if !buffers.contains(&&draw.indices) { buffers.push(&draw.indices); } }
            let buffers = buffers.len();
            let at = Vec3::new(300.0, 0.0, 0.0);
            (buffers, headless.render(&Camera { eye: at - Vec3::Y * 20.0, target: at, ..camera() }, &Environment::default()).unwrap())
        };
        let batch = (STEP_PIECES * 4 * size_of::<Vertex>()) as u64;
        for (first, second) in [(0.25, 0.75), (0.75, 0.25)] {
            let expected = picture(second, second, 0, None).1;
            assert!(expected != picture(first, first, 0, None).1);
            // Two batches as they came, one piece still to be moved, all in one buffer, and in one for each batch.
            for (steps, largest, buffers) in [(0, None, 2), (2, None, 2), (9, None, 1), (9, Some(batch), 2)] {
                let (count, seen) = picture(first, second, steps, largest);
                assert_eq!(count, buffers, "{steps} {largest:?}");
                assert!(seen == expected, "{second} after {steps} steps, {largest:?}");
            }
        }
    }

    #[test]
    fn a_piece_out_of_sight_only_splits_the_draw() {
        let mut headless = Headless::new(64, 64).unwrap();
        let renderer = headless.renderer_mut();
        let mut scene = wall();
        for draw in &mut scene.draws { draw.material = texture_material("red"); }
        renderer.add_tile("22_22", &scene, &mut Colours);
        let mut order = renderer.ordered(renderer.draws.iter(), Vec3::ZERO);
        assert_eq!(order.len(), 64);
        order.remove(20);
        let runs: Vec<_> = order.chunk_by(|a, b| b.first_index == a.first_index + a.index_count).map(<[_]>::len).collect();
        assert_eq!(runs, [20, 43]);
    }
}
