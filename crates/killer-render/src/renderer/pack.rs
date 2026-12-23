//! Puts the pieces of the map that have the same material next to each other, so that one draw covers all of them.

use super::{GpuDraw, Renderer};
use killer_assets::scene::Vertex;
use wgpu::util::DeviceExt;

/// Side of the squares that decide which pieces are neighbours, in world units.
const SQUARE: f32 = 128.0;

impl GpuDraw {
    /// Whether it may be drawn together with its neighbours in the buffer.
    pub(super) fn joins(&self) -> bool {
        self.instances.is_none() && self.moving.is_none()
    }

    /// Near pieces get near numbers, so what is in view is mostly one stretch.
    pub(super) fn place(&self) -> u32 {
        let spread = |value: f32| (0..16).fold(0, |bits, bit| bits | (((value / SQUARE).floor() as i32 as u32 >> bit) & 1) << (2 * bit));
        spread(self.center.x) | spread(self.center.y) << 1
    }
}

/// The pieces that go into one pair of buffers.
struct Group {
    /// The buffers their vertices came in, and where each one goes.
    sources: Vec<(wgpu::Buffer, u64)>,
    /// How many bytes there are of each.
    vertices: u64,
    indices: u64,
    /// The number of the piece, and that of the first vertex of its old buffer in the new one.
    pieces: Vec<(usize, u32)>,
}

impl Renderer {
    pub(super) fn pack_coming(&mut self) {
        let mut draws = std::mem::take(&mut self.draws);
        self.pack(draws.coming_mut());
        self.draws = draws;
    }

    /// Moves the pieces with `loose` indices into shared buffers: all of them into one, unless that would be too large.
    pub(super) fn pack(&self, draws: &mut [GpuDraw]) {
        let largest = self.device.limits().max_buffer_size;
        let mut groups: Vec<Group> = Vec::new();
        for (index, draw) in draws.iter().enumerate() {
            let Some(loose) = &draw.loose else { continue };
            let indices = size_of_val(&**loose) as u64;
            // Pieces that came in one buffer follow each other.
            let known = groups.last().and_then(|group| group.sources.last()).filter(|(source, _)| *source == draw.vertices);
            let first = known.map_or_else(|| groups.last().map_or(0, |group| group.vertices), |(_, start)| *start);
            let added = if known.is_some() { 0 } else { draw.vertices.size() };
            if groups.last().is_none_or(|group| group.vertices + added > largest || group.indices + indices > largest) {
                groups.push(Group { sources: vec![(draw.vertices.clone(), 0)], vertices: draw.vertices.size(), indices, pieces: vec![(index, 0)] });
                continue;
            }
            let Some(group) = groups.last_mut() else { continue };
            if added > 0 {
                group.sources.push((draw.vertices.clone(), first));
                group.vertices += added;
            }
            group.indices += indices;
            group.pieces.push((index, (first / size_of::<Vertex>() as u64) as u32));
        }
        for group in groups {
            self.pack_group(draws, group);
        }
    }

    fn pack_group(&self, draws: &mut [GpuDraw], mut group: Group) {
        if group.indices == 0 {
            return;
        }
        group.pieces.sort_by_cached_key(|&(index, _)| (draws[index].turn, draws[index].material, draws[index].place()));
        let mut indices: Vec<u32> = Vec::with_capacity(group.indices as usize / size_of::<u32>());
        for &(index, first) in &group.pieces {
            let draw = &mut draws[index];
            let first = first + draw.base_vertex as u32;
            draw.first_index = indices.len() as u32;
            draw.base_vertex = 0;
            indices.extend(draw.loose.take().iter().flatten().map(|vertex| first + vertex));
        }
        let vertices = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("malhas do mapa"), size: group.vertices, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let indices = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("índices do mapa"), contents: bytemuck::cast_slice(&indices), usage: wgpu::BufferUsages::INDEX });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        for (source, start) in &group.sources {
            encoder.copy_buffer_to_buffer(source, 0, &vertices, *start, source.size());
        }
        self.queue.submit([encoder.finish()]);
        for &(index, _) in &group.pieces {
            draws[index].vertices = vertices.clone();
            draws[index].indices = indices.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        draws.chunk_by(|a, b| a.material == b.material && b.first_index == a.first_index + a.index_count).count()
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
