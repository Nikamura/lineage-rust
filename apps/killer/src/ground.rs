use glam::{Mat4, Vec2, Vec3};
use killer_assets::scene::{DrawKind, MeshDraw, Pass, Scene};
#[cfg(any(test, target_arch = "wasm32"))]
use killer_platform::blocks::Blocks;
use killer_world::Entity;

#[cfg(any(test, target_arch = "wasm32"))]
#[path = "ground/cache.rs"]
mod cache;

pub const WALKABLE_FLOOR_Z: f32 = 0.7;
pub const ENGINE_PLACE_ABOVE: f32 = 20.0;
pub const ENGINE_PLACE_BELOW: f32 = 10.0;
/// The server names a height about 23 above the ground for monsters of any size, on a slope less.
const SERVER_ABOVE_GROUND: f32 = 12.0;
pub const ENGINE_PLACE_STEP: f32 = 30.0;
pub const ENGINE_PLACE_RETRIES: u32 = 30;
pub const MIN_FLOOR_DIST: f32 = 1.9;
pub const MAX_FLOOR_DIST: f32 = 2.4;
pub const FLOOR_HOVER: f32 = (MIN_FLOOR_DIST + MAX_FLOOR_DIST) * 0.5;
const CELL: f32 = 128.0;
const EDGE_TOLERANCE: f32 = -1e-5;
/// Triangles spanning more cells than this stay out of the grid and are tested on every query: the world-sized floor
/// planes of the maps (±327680 x ±262144) stretched it to 21M cells and ~290 MB.
const LARGE_TRIANGLE_CELLS: usize = 256;

#[derive(Debug, Default, Clone)]
pub struct GroundGrid {
    origin: Vec2,
    columns: usize,
    rows: usize,
    cell_start: Vec<u32>,
    cell_triangles: Vec<u32>,
    large_triangles: Vec<u32>,
    triangles: Vec<[Vec3; 3]>,
    /// The last terrain column and row, which change when the tile beside this one arrives.
    seam: Option<Box<GroundGrid>>,
}

fn bounds<'a>(points: impl IntoIterator<Item = &'a Vec3>) -> (Vec2, Vec2) {
    points.into_iter().fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(lo, hi), p| (lo.min(p.truncate()), hi.max(p.truncate())))
}

/// The far edges of the tile.
fn far_edges<'a>(terrain: impl Iterator<Item = &'a MeshDraw>) -> Vec2 {
    terrain.flat_map(|draw| &draw.vertices).fold(Vec2::NEG_INFINITY, |far, v| far.max(Vec2::new(v.position[0], v.position[1])))
}

fn touches(triangle: &[Vec3; 3], far: Vec2) -> bool {
    triangle.iter().any(|p| p.x > far.x - 1.0 || p.y > far.y - 1.0)
}

/// Walkable terrain that touches the tile's far edges, and the rest.
fn split_seam(terrain: &[&MeshDraw]) -> (Vec<[Vec3; 3]>, Vec<[Vec3; 3]>) {
    let far = far_edges(terrain.iter().copied());
    walkable_triangles(terrain).into_iter().partition(|triangle| touches(triangle, far))
}

/// Whether somebody could stand on it.
fn solid(draw: &MeshDraw, is_sky: bool) -> bool {
    !matches!(draw.pass, Pass::Translucent | Pass::Projector) && !is_sky
}

fn cells_spanned(lo: Vec2, hi: Vec2) -> f32 {
    ((hi.x - lo.x) / CELL + 1.0) * ((hi.y - lo.y) / CELL + 1.0)
}

impl GroundGrid {
    pub fn build(scene: &Scene) -> Self {
        let (terrain, rest): (Vec<&MeshDraw>, Vec<&MeshDraw>) = scene
            .draws
            .iter()
            .filter(|d| solid(d, scene.zone(d.zone).is_sky))
            .partition(|d| d.kind == DrawKind::Terrain);
        let (seam, inside) = split_seam(&terrain);
        let mut triangles = walkable_triangles(&rest);
        triangles.extend(inside);
        Self::with_seam(triangles, seam)
    }

    fn with_seam(triangles: Vec<[Vec3; 3]>, seam: Vec<[Vec3; 3]>) -> Self {
        let seam = (!seam.is_empty()).then(|| Box::new(Self::from_triangles(seam)));
        Self { seam, ..Self::from_triangles(triangles) }
    }

    /// Takes the terrain stitched to the neighbours in place of the edge heights the strip had without them. With those
    /// a pawn on a slope could start under the solid ground and fall.
    pub fn reseam(&mut self, terrain: &[MeshDraw]) {
        let far = far_edges(terrain.iter());
        let (mut seam, mut walkable) = (Vec::new(), Vec::new());
        for draw in terrain {
            draw_walkable(draw, &mut walkable);
            seam.extend(walkable.drain(..).filter(|triangle| touches(triangle, far)));
        }
        self.seam = Some(Box::new(Self::from_triangles(seam)));
    }

    fn from_triangles(triangles: Vec<[Vec3; 3]>) -> Self {
        let (all_min, all_max) = bounds(triangles.iter().flatten());
        if triangles.is_empty() || !all_min.is_finite() || !all_max.is_finite() {
            return Self::default();
        }
        let (large, gridded): (Vec<u32>, Vec<u32>) = (0..triangles.len() as u32).partition(|&index| {
            let (lo, hi) = bounds(&triangles[index as usize]);
            cells_spanned(lo, hi) > LARGE_TRIANGLE_CELLS as f32
        });
        let (min, max) = bounds(gridded.iter().flat_map(|&index| &triangles[index as usize]));
        if gridded.is_empty() {
            return Self { large_triangles: large, triangles, ..Self::default() };
        }
        let columns = ((max.x - min.x) / CELL).floor() as usize + 1;
        let rows = ((max.y - min.y) / CELL).floor() as usize + 1;
        let cell_of = |p: Vec2| (((p.x - min.x) / CELL).floor() as usize, ((p.y - min.y) / CELL).floor() as usize);
        let spans: Vec<(u32, usize, usize, usize, usize)> = gridded
            .iter()
            .map(|&index| {
                let (lo, hi) = bounds(&triangles[index as usize]);
                let (c0, r0) = cell_of(lo);
                let (c1, r1) = cell_of(hi);
                (index, c0, r0, c1.min(columns - 1), r1.min(rows - 1))
            })
            .collect();
        let mut cell_start = vec![0u32; columns * rows + 1];
        for &(_, c0, r0, c1, r1) in &spans {
            for r in r0..=r1 {
                for c in c0..=c1 {
                    cell_start[r * columns + c + 1] += 1;
                }
            }
        }
        for i in 1..cell_start.len() {
            cell_start[i] += cell_start[i - 1];
        }
        let mut fill = cell_start.clone();
        let mut cell_triangles = vec![0u32; cell_start[cell_start.len() - 1] as usize];
        for &(index, c0, r0, c1, r1) in &spans {
            for r in r0..=r1 {
                for c in c0..=c1 {
                    let slot = &mut fill[r * columns + c];
                    cell_triangles[*slot as usize] = index;
                    *slot += 1;
                }
            }
        }
        Self { origin: min, columns, rows, cell_start, cell_triangles, large_triangles: large, triangles, seam: None }
    }

    pub fn triangle_count(&self) -> usize {
        self.triangles.len() + self.seam.as_ref().map_or(0, |seam| seam.triangle_count())
    }

    pub fn ground_at(&self, x: f32, y: f32, z_from: f32, z_to: f32) -> Option<f32> {
        let seam = self.seam.as_ref().and_then(|seam| seam.own_ground_at(x, y, z_from, z_to));
        self.own_ground_at(x, y, z_from, z_to).into_iter().chain(seam).max_by(f32::total_cmp)
    }

    fn own_ground_at(&self, x: f32, y: f32, z_from: f32, z_to: f32) -> Option<f32> {
        if self.triangles.is_empty() || z_to > z_from {
            return None;
        }
        let column = (x - self.origin.x) / CELL;
        let row = (y - self.origin.y) / CELL;
        let inside = column >= 0.0 && row >= 0.0 && column < self.columns as f32 && row < self.rows as f32;
        let cell: &[u32] = if inside {
            let cell = row as usize * self.columns + column as usize;
            &self.cell_triangles[self.cell_start[cell] as usize..self.cell_start[cell + 1] as usize]
        } else {
            &[]
        };
        let point = Vec2::new(x, y);
        let mut best: Option<f32> = None;
        for &index in cell.iter().chain(&self.large_triangles) {
            let Some(z) = height_on(&self.triangles[index as usize], point) else { continue };
            if z >= z_to && z <= z_from && best.is_none_or(|b| z > b) {
                best = Some(z);
            }
        }
        best
    }

    /// The engine looks up to 20 above the feet. The feet of a body taller than 43 are deeper than that in the ground, and wherever
    /// there is another floor below, as under a rock, it would sink to that one. So before going down, look as far up as the
    /// server can mean. What the feet already stand on goes first: some statues are sunk in their pedestals on purpose.
    pub fn placement_floor(&self, x: f32, y: f32, feet: f32, collision_height: f32) -> Option<f32> {
        let above = feet + ENGINE_PLACE_ABOVE;
        if let Some(floor) = self.ground_at(x, y, above, feet - ENGINE_PLACE_BELOW).or_else(|| self.ground_at(x, y, meant(feet, collision_height), above))
        {
            return Some(floor);
        }
        (0..ENGINE_PLACE_RETRIES).find_map(|retry| {
            let widen = ENGINE_PLACE_STEP * retry as f32;
            self.ground_at(x, y, feet + ENGINE_PLACE_ABOVE + widen, feet - ENGINE_PLACE_BELOW - collision_height - widen)
        })
    }

    /// The ground below a vehicle is not what its passengers stand on, here and in the two below.
    pub fn place(&self, entity: &mut Entity) -> bool {
        self.place_with(entity, |_, _| None) != Stood::Nowhere
    }

    /// `solid` gives the first solid floor from one height down to another, for whoever stands where the grid has nothing:
    /// it leaves out slopes too steep to walk on. The server puts people there all the same, with their feet at our centre, and whoever stays
    /// under such a slope falls through the map.
    pub fn place_with(&self, entity: &mut Entity, mut solid: impl FnMut(f32, f32) -> Option<SolidFloor>) -> Stood {
        if entity.vehicle.is_some() {
            return Stood::Nowhere;
        }
        let feet = feet(entity);
        let floor = self.placement_floor(entity.position.x, entity.position.y, feet, entity.collision_height);
        // The only floor of the grid is under them: they may be on a rock, which is too steep for it, and not inside.
        if let Some(floor) = floor.filter(|&floor| floor < feet - ENGINE_PLACE_BELOW)
            && let Some(rock) = solid(meant(feet, entity.collision_height), floor).filter(|rock| rock.water || rock.z > floor + ENGINE_PLACE_BELOW)
        {
            return stand(entity, Some(rock));
        }
        stand(entity, nearer_solid(entity, floor, 0.0, solid))
    }

    /// `placement_floor` for a pawn already in the world: downward only, from its head (the server puts a swimmer on the
    /// bed; a floor above is the deck over the pool). `carried`, how far the server moved it in the plane, keeps the
    /// reported height, so up a ramp the pawn ends under the floor and the search starts that much higher.
    pub fn settling_floor(&self, x: f32, y: f32, feet: f32, collision_height: f32, carried: f32) -> Option<f32> {
        let top = head(feet, collision_height, carried);
        (0..ENGINE_PLACE_RETRIES).find_map(|retry| {
            let widen = ENGINE_PLACE_STEP * retry as f32;
            self.ground_at(x, y, top, feet - ENGINE_PLACE_BELOW - collision_height - widen)
        })
    }

    pub fn settle(&self, entity: &mut Entity, carried: f32) -> bool {
        self.settle_with(entity, carried, |_, _| None) != Stood::Nowhere
    }

    pub fn settle_with(&self, entity: &mut Entity, carried: f32, solid: impl FnMut(f32, f32) -> Option<SolidFloor>) -> Stood {
        if entity.vehicle.is_some() {
            return Stood::Nowhere;
        }
        let floor = self.settling_floor(entity.position.x, entity.position.y, feet(entity), entity.collision_height, carried);
        stand(entity, nearer_solid(entity, floor, carried, solid))
    }

    pub fn unbury(&self, entity: &mut Entity, carried: f32) -> bool {
        self.unbury_with(entity, carried, |_, _| None) != Stood::Nowhere
    }

    pub fn unbury_with(&self, entity: &mut Entity, carried: f32, mut solid: impl FnMut(f32, f32) -> Option<SolidFloor>) -> Stood {
        if entity.vehicle.is_some() {
            return Stood::Nowhere;
        }
        let feet = feet(entity);
        let top = feet + 2.0 * entity.collision_height + carried.max(0.0);
        let floor = self.ground_at(entity.position.x, entity.position.y, top, feet).or_else(|| solid(top, feet).filter(|floor| !floor.water).map(|floor| floor.z));
        if stand_on(entity, floor) { Stood::Ground } else { Stood::Nowhere }
    }
}

/// Whether somebody was put onto a floor, and what kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stood {
    Nowhere,
    Ground,
    /// Something too steep to stand on, at the height the server named. It lets them stand there all the same.
    Steep,
    /// In deep water, or over it. They swim there instead of standing on the bed, and fall if they are high above.
    Afloat,
}

fn stand(entity: &mut Entity, floor: Option<SolidFloor>) -> Stood {
    let near = near(feet(entity), entity.collision_height);
    match floor {
        Some(surface) if surface.water => {
            if surface.z >= near {
                entity.position.z = entity.position.z.min(surface.z + entity.collision_height);
            }
            Stood::Afloat
        }
        Some(floor) if stand_on(entity, Some(floor.z)) => if floor.steep && floor.z >= near { Stood::Steep } else { Stood::Ground },
        _ => Stood::Nowhere,
    }
}

/// What `walk_world::solid_floor` found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SolidFloor {
    pub z: f32,
    /// Too steep to walk on.
    pub steep: bool,
    pub terrain: bool,
    /// The surface of deep water, with nothing solid above it that they could stand on.
    pub water: bool,
}

fn feet(entity: &Entity) -> f32 {
    entity.position.z - entity.collision_height
}

/// The highest floor the server can mean when it puts somebody somewhere.
fn meant(feet: f32, collision_height: f32) -> f32 {
    feet + (collision_height - SERVER_ABOVE_GROUND).max(ENGINE_PLACE_ABOVE)
}

/// A floor down to here is the one the server means. Only without one is the search widened.
pub fn near(feet: f32, collision_height: f32) -> f32 {
    feet - ENGINE_PLACE_BELOW - collision_height
}

fn head(feet: f32, collision_height: f32, carried: f32) -> f32 {
    feet + (2.0 * collision_height).max(ENGINE_PLACE_ABOVE) + carried.max(0.0)
}

/// The grid's `floor`, unless it is further from the feet than the first search reaches and something solid is nearer. What
/// is only solid can be level too: the grid leaves out what is seen through, and doesn't follow what moves.
fn nearer_solid(entity: &Entity, floor: Option<f32>, carried: f32, mut solid: impl FnMut(f32, f32) -> Option<SolidFloor>) -> Option<SolidFloor> {
    let feet = feet(entity);
    let top = head(feet, entity.collision_height, carried);
    let near = near(feet, entity.collision_height);
    let flat = floor.map(|z| SolidFloor { z, steep: false, terrain: false, water: false });
    if floor.is_some_and(|floor| (near..=top).contains(&floor)) {
        return flat;
    }
    let bottom = floor.filter(|&floor| floor < near).unwrap_or(near - ENGINE_PLACE_STEP * (ENGINE_PLACE_RETRIES - 1) as f32);
    solid(top, bottom).filter(|solid| solid.water || floor.is_none_or(|floor| (solid.z - feet).abs() < (floor - feet).abs())).or(flat)
        // Nothing at all below: the steepest ground can be over their head, because the server knows one height for 16 units.
        // Anything else up there, such as a bridge, is not where they are.
        .or_else(|| solid(top + ENGINE_PLACE_STEP * 4.0, top).filter(|solid| solid.steep && solid.terrain))
}

/// Makes the same as `GroundGrid::build` from one draw after the other, so that whoever has them can let them go.
#[cfg(any(test, target_arch = "wasm32"))]
pub struct GroundBuilder {
    sky: [bool; 256],
    far: Vec2,
    seam: Vec<[Vec3; 3]>,
    inside: Blocks<[Vec3; 3]>,
    rest: Blocks<[Vec3; 3]>,
    /// The triangles of one draw.
    walkable: Vec<[Vec3; 3]>,
}

#[cfg(any(test, target_arch = "wasm32"))]
impl GroundBuilder {
    /// `scene` still has all its draws.
    pub fn new(scene: &Scene) -> Self {
        let sky = std::array::from_fn(|zone| scene.zone(zone as u8).is_sky);
        let far = far_edges(scene.draws.iter().filter(|draw| draw.kind == DrawKind::Terrain && solid(draw, sky[draw.zone as usize])));
        Self { sky, far, seam: Vec::new(), inside: Blocks::default(), rest: Blocks::default(), walkable: Vec::new() }
    }

    pub fn push(&mut self, draw: &MeshDraw) {
        if !solid(draw, self.sky[draw.zone as usize]) { return; }
        draw_walkable(draw, &mut self.walkable);
        for triangle in self.walkable.drain(..) {
            if draw.kind != DrawKind::Terrain { self.rest.push(triangle) } else if touches(&triangle, self.far) { self.seam.push(triangle) } else { self.inside.push(triangle) }
        }
    }

    pub fn build(self) -> GroundGrid {
        let mut triangles = Vec::with_capacity(self.rest.len() + self.inside.len());
        triangles.extend(self.rest);
        triangles.extend(self.inside);
        GroundGrid::with_seam(triangles, self.seam)
    }
}

fn stand_on(entity: &mut Entity, floor: Option<f32>) -> bool {
    match floor {
        Some(floor) => {
            entity.position.z = floor + entity.collision_height + FLOOR_HOVER;
            true
        }
        None => false,
    }
}

fn draw_walkable(draw: &MeshDraw, out: &mut Vec<[Vec3; 3]>) {
    let triangles = draw.indices.as_chunks::<3>().0;
    let facings: Vec<Vec3> = triangles
        .iter()
        .map(|triangle| triangle.iter().map(|&index| Vec3::from(draw.vertices[index as usize].normal)).sum::<Vec3>())
        .collect();
    let mut positions: Vec<Vec3> = Vec::with_capacity(draw.vertices.len());
    for index in 0..draw.instances.len().max(1) {
        positions.clear();
        match draw.instances.get(index) {
            Some(instance) => {
                let world = Mat4::from_cols_array_2d(&instance.world);
                positions.extend(draw.vertices.iter().map(|vertex| world.transform_point3(Vec3::from(vertex.position))));
            }
            None => positions.extend(draw.vertices.iter().map(|vertex| Vec3::from(vertex.position))),
        }
        for (triangle, &facing) in triangles.iter().zip(&facings) {
            let [a, b, c] = triangle.map(|vertex| positions[vertex as usize]);
            if walkable(a, b, c, facing) {
                out.push([a, b, c]);
            }
        }
    }
}

fn walkable_triangles(draws: &[&MeshDraw]) -> Vec<[Vec3; 3]> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let workers = std::thread::available_parallelism().map_or(1, usize::from).min(draws.len().max(1));
        if workers > 1 {
            let weights: Vec<usize> = draws.iter().map(|draw| draw.world_index_count()).collect();
            let share = weights.iter().sum::<usize>().div_ceil(workers).max(1);
            let mut chunks: Vec<&[&MeshDraw]> = Vec::new();
            let (mut start, mut load) = (0, 0);
            for (index, weight) in weights.iter().enumerate() {
                load += weight;
                if load >= share {
                    chunks.push(&draws[start..=index]);
                    start = index + 1;
                    load = 0;
                }
            }
            if start < draws.len() {
                chunks.push(&draws[start..]);
            }
            let parts: Vec<Vec<[Vec3; 3]>> = std::thread::scope(|scope| {
                let handles: Vec<_> = chunks
                    .iter()
                    .map(|chunk| {
                        scope.spawn(move || {
                            let mut out = Vec::new();
                            for draw in *chunk {
                                draw_walkable(draw, &mut out);
                            }
                            out
                        })
                    })
                    .collect();
                handles.into_iter().map(|handle| handle.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))).collect()
            });
            return parts.concat();
        }
    }
    let mut out = Vec::new();
    for draw in draws {
        draw_walkable(draw, &mut out);
    }
    out
}

pub(crate) fn walkable(a: Vec3, b: Vec3, c: Vec3, facing: Vec3) -> bool {
    let mut normal = (b - a).cross(c - a);
    let length = normal.length();
    if length <= 0.0 {
        return false;
    }
    if normal.dot(facing) < 0.0 {
        normal = -normal;
    }
    normal.z / length >= WALKABLE_FLOOR_Z
}

fn height_on(tri: &[Vec3; 3], p: Vec2) -> Option<f32> {
    let [a, b, c] = *tri;
    let v0 = (b - a).truncate();
    let v1 = (c - a).truncate();
    let v2 = p - a.truncate();
    let det = v0.x * v1.y - v1.x * v0.y;
    if det.abs() <= f32::EPSILON {
        return None;
    }
    let v = (v2.x * v1.y - v1.x * v2.y) / det;
    let w = (v0.x * v2.y - v2.x * v0.y) / det;
    let u = 1.0 - v - w;
    (u >= EDGE_TOLERANCE && v >= EDGE_TOLERANCE && w >= EDGE_TOLERANCE).then_some(a.z * u + b.z * v + c.z * w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use killer_assets::scene::{Vertex, ZoneLighting, texture_material};
    use killer_world::world::WHITE_NAME_COLOR;
    use killer_world::{AnimPlayer, EntityKind};

    fn vertex(position: [f32; 3]) -> Vertex {
        Vertex { position, normal: [0.0, 0.0, 1.0], uv: [0.0; 2], mask_uv: [0.0; 2], color: [1.0; 4] }
    }

    fn ceiling(z: f32, half: f32) -> MeshDraw {
        let mut draw = plane(z, half, Pass::Opaque, 0);
        for v in &mut draw.vertices {
            v.normal = [0.0, 0.0, -1.0];
        }
        draw
    }

    fn draw(vertices: Vec<Vertex>, indices: Vec<u32>, pass: Pass, zone: u8) -> MeshDraw {
        MeshDraw { instances: Vec::new(), vertices, indices, material: texture_material(""), mask: None, kind: DrawKind::StaticMesh, sun_affect: true, pass, zone, lightmap: None, modulate_2x: true, sector: None, fade: None, tint: None, actor: None }
    }

    fn plane(z: f32, half: f32, pass: Pass, zone: u8) -> MeshDraw {
        let v = vec![vertex([-half, -half, z]), vertex([half, -half, z]), vertex([half, half, z]), vertex([-half, half, z])];
        draw(v, vec![0, 1, 2, 0, 2, 3], pass, zone)
    }

    fn wall(x: f32) -> MeshDraw {
        let v = vec![vertex([x, -500.0, -500.0]), vertex([x, 500.0, -500.0]), vertex([x, 500.0, 500.0]), vertex([x, -500.0, 500.0])];
        draw(v, vec![0, 1, 2, 0, 2, 3], Pass::Opaque, 0)
    }

    fn scene() -> Scene {
        Scene {
            draws: vec![plane(0.0, 1000.0, Pass::Opaque, 0), plane(100.0, 300.0, Pass::Opaque, 0), plane(150.0, 300.0, Pass::Translucent, 0), plane(200.0, 300.0, Pass::Opaque, 1), wall(50.0), ceiling(60.0, 300.0)],
            zones: vec![ZoneLighting::default(), ZoneLighting { is_sky: true, ..Default::default() }],
            ..Default::default()
        }
    }

    #[test]
    fn a_stitched_strip_replaces_the_edge_heights_and_nothing_else() {
        let quad = |x0: f32, x1: f32, z0: f32, z1: f32| {
            let v = vec![vertex([x0, 0.0, z0]), vertex([x1, 0.0, z1]), vertex([x1, 128.0, z1]), vertex([x0, 128.0, z0])];
            MeshDraw { kind: DrawKind::Terrain, ..draw(v, vec![0, 1, 2, 0, 2, 3], Pass::Opaque, 0) }
        };
        // Only sets the far edge in y.
        let far = MeshDraw { vertices: vec![vertex([0.0, 4096.0, 0.0])], indices: Vec::new(), ..quad(0.0, 0.0, 0.0, 0.0) };
        let mut ground = GroundGrid::build(&Scene { draws: vec![quad(0.0, 128.0, 0.0, 0.0), quad(128.0, 256.0, 0.0, 0.0), far.clone()], ..Default::default() });
        assert_eq!(ground.triangle_count(), 4);
        assert_eq!(ground.ground_at(224.0, 64.0, 100.0, -100.0), Some(0.0));
        ground.reseam(&[quad(0.0, 128.0, 40.0, 40.0), quad(128.0, 256.0, 0.0, 64.0), far]);
        assert_eq!(ground.ground_at(224.0, 64.0, 100.0, -100.0), Some(48.0));
        assert_eq!(ground.ground_at(224.0, 64.0, 20.0, -100.0), None, "the edge height is gone");
        assert_eq!(ground.ground_at(64.0, 64.0, 100.0, -100.0), Some(0.0), "only the strip is stitched");
    }

    #[test]
    fn instanced_decorations_preserve_ground_cells_and_floor_heights() {
        let mut compact = scene();
        for draw in &mut compact.draws {
            draw.instances = (0..3).map(|i| killer_assets::scene::DecorationInstance {
                world: glam::Mat4::from_scale_rotation_translation(
                    Vec3::new(-1.0, 0.5, 2.0), glam::Quat::from_rotation_z(i as f32 * 0.7),
                    Vec3::new(i as f32 * 1100.0, i as f32 * -700.0, i as f32 * 20.0),
                ).to_cols_array_2d(), mask_uv: [0.0; 2], color: [1.0; 4],
            }).collect();
        }
        let mut expanded = compact.clone();
        for draw in &mut expanded.draws {
            let vertices = draw.world_vertices().collect();
            let indices = draw.world_indices().collect();
            draw.vertices = vertices;
            draw.indices = indices;
            draw.instances.clear();
        }
        let actual = GroundGrid::build(&compact);
        let expected = GroundGrid::build(&expanded);
        assert_eq!(actual.origin, expected.origin);
        assert_eq!((actual.columns, actual.rows), (expected.columns, expected.rows));
        assert_eq!(actual.triangles, expected.triangles);
        assert_eq!(actual.cell_start, expected.cell_start);
        assert_eq!(actual.cell_triangles, expected.cell_triangles);
        assert_eq!(actual.large_triangles, expected.large_triangles);
        assert!(!actual.triangles.is_empty());
    }

    #[test]
    fn ground_built_from_one_draw_after_the_other_is_the_same() {
        let kind = |mut draw: MeshDraw, kind| { draw.kind = kind; draw };
        let zones = vec![ZoneLighting::default(), ZoneLighting { is_sky: true, ..Default::default() }];
        let draws = vec![
            kind(plane(0.0, 900.0, Pass::Opaque, 0), DrawKind::Terrain), plane(50.0, 200.0, Pass::Opaque, 0), wall(3.0),
            kind(plane(10.0, 300.0, Pass::Opaque, 0), DrawKind::Terrain), plane(70.0, 5000.0, Pass::Opaque, 1),
            plane(80.0, 100.0, Pass::Translucent, 0), kind(plane(90.0, 4000.0, Pass::Opaque, 1), DrawKind::Terrain), plane(20.0, 40000.0, Pass::Opaque, 0),
        ];
        let scene = Scene { zones, draws, ..Default::default() };
        let mut builder = GroundBuilder::new(&scene);
        for draw in &scene.draws { builder.push(draw); }
        let (actual, expected) = (builder.build(), GroundGrid::build(&scene));
        assert!(expected.seam.is_some() && !expected.large_triangles.is_empty() && !expected.cell_triangles.is_empty());
        assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
    }

    #[test]
    fn a_world_sized_floor_stays_out_of_the_grid_and_is_still_found() {
        let mut world = scene();
        world.draws.push(plane(-500.0, 327_680.0, Pass::Opaque, 0));
        let grid = GroundGrid::build(&world);
        assert_eq!(grid.large_triangles.len(), 4, "the 1000-unit plane and the world plane");
        assert!(grid.columns * grid.rows <= 25, "{} x {}", grid.columns, grid.rows);
        assert_eq!(grid.ground_at(10.0, 10.0, 110.0, -600.0), Some(100.0));
        assert_eq!(grid.ground_at(10.0, 10.0, -100.0, -600.0), Some(-500.0));
        assert_eq!(grid.ground_at(200_000.0, -150_000.0, 0.0, -600.0), Some(-500.0));
        assert_eq!(grid.ground_at(400_000.0, 0.0, 0.0, -600.0), None);
    }

    #[test]
    fn the_highest_floor_below_the_step_reach_wins() {
        let grid = GroundGrid::build(&scene());
        assert_eq!(grid.triangle_count(), 4);
        assert_eq!(grid.ground_at(10.0, 10.0, 110.0, -50.0), Some(100.0));
        assert_eq!(grid.ground_at(10.0, 10.0, 50.0, -50.0), Some(0.0));
        assert_eq!(grid.ground_at(10.0, 10.0, 110.0, 50.0), Some(100.0));
        assert_eq!(grid.ground_at(10.0, 10.0, 30.0, 20.0), None);
        assert_eq!(grid.ground_at(500.0, 500.0, 300.0, -50.0), Some(0.0));
    }

    #[test]
    fn translucent_sky_wall_and_ceiling_triangles_are_not_floor() {
        let grid = GroundGrid::build(&scene());
        assert_eq!(grid.ground_at(10.0, 10.0, 1000.0, 120.0), None);
        assert_eq!(grid.ground_at(50.0, 0.0, 400.0, 110.0), None);
        assert_eq!(grid.ground_at(10.0, 10.0, 70.0, 50.0), None);
    }

    #[test]
    fn points_outside_the_grid_or_on_a_sloped_floor_are_handled() {
        let grid = GroundGrid::build(&scene());
        assert_eq!(grid.ground_at(5000.0, 0.0, 100.0, -100.0), None);
        assert_eq!(grid.ground_at(-1000.0, -1000.0, 100.0, -100.0), Some(0.0));
        let v = vec![vertex([0.0, 0.0, 0.0]), vertex([100.0, 0.0, 0.0]), vertex([100.0, 100.0, 50.0]), vertex([0.0, 100.0, 50.0])];
        let slope = Scene { draws: vec![draw(v, vec![0, 1, 2, 0, 2, 3], Pass::Opaque, 0)], zones: vec![ZoneLighting::default()], ..Default::default() };
        let grid = GroundGrid::build(&slope);
        let z = grid.ground_at(50.0, 40.0, 100.0, -100.0).unwrap();
        assert!((z - 20.0).abs() < 1e-3, "{z}");
        assert_eq!(GroundGrid::build(&Scene::default()).ground_at(0.0, 0.0, 10.0, -10.0), None);
    }

    fn entity(position: Vec3) -> Entity {
        Entity {
            item_origin: None,
            abnormal_effect: 0,
            object_id: 1,
            kind: EntityKind::Npc { npc_id: 1, rhand: 0, chest: 0, lhand: 0, attackable: false },
            name: String::new(),
            title: String::new(),
            position,
            heading: 0,
            dest: None,
            swimming: false,
            on_water_floor: false,
            stop_heading: None,
            desired_heading: 0,
            turn_rate: None,
            run_speed: 120,
            walk_speed: 60,
            swim_run_speed: 0,
            swim_walk_speed: 0,
            speed_multiplier: 1.0,
            attack_speed_multiplier: 1.0,
            m_atk_speed: 0,
            skill_aim: [0; 3],
            p_atk_speed: 0,
            speed_bonus: 0.0,
            speed_bonus_left: 0.0,
            blocked: false,
            follow: None,
            running: true,
            sitting: false,
            fake_dead: false,
            dead: false,
            walk_anim_frame_in_move: 12,
            hp: None,
            mp: None,
            cp: None,
            collision_radius: 8.0,
            collision_height: 24.0,
            base_collision: [0.0; 2],
            karma: 0,
            pvp_flag: 0,
            level: 0,
            exp: 0,
            relation: 0, auto_attack: false, surrender_war_id: 0,
            target: None,
            casting: None,
            magic: Default::default(),
            anim: AnimPlayer::default(),
            spawned: 0,
            name_color: WHITE_NAME_COLOR,
            recommendations: 0,
            name_blink: false,
            name_blink_elapsed: 0.0,
            clan_id: 0,
            clan_crest_id: 0,
            ally_id: 0,
            ally_crest_id: 0,
            store_type: 0,
            in_combat: false,
            fishing: 0,
            mount: None,
            vehicle: None,
            rest: None,
            chair: None,
            rotation: None,
        }
    }

    #[test]
    fn a_pawn_in_a_pool_without_a_bed_is_not_put_on_the_deck_above_it() {
        let grid = GroundGrid::build(&scene());
        let swimming = Vec3::new(10.0, 10.0, 100.0 - 700.0 + 24.0);
        let mut e = entity(swimming);
        assert!(!grid.settle(&mut e, 0.0));
        assert_eq!(e.position, swimming);
        assert!(grid.place(&mut e));
        assert_eq!(e.position.z, 24.0 + FLOOR_HOVER);
        let mut e = entity(Vec3::new(10.0, 10.0, 100.0 + 24.0 + 150.0));
        assert!(grid.settle(&mut e, 0.0));
        assert_eq!(e.position.z, 124.0 + FLOOR_HOVER);
    }

    /// A hill too steep to walk on isn't in the grid. Here it is at 0 and the plane under the whole map at -500.
    #[test]
    fn whoever_the_server_puts_on_a_steep_hill_stands_on_it() {
        let hill = |top: f32, bottom: f32| (bottom..=top).contains(&0.0).then_some(SolidFloor { z: 0.0, steep: true, terrain: true, water: false });
        let on_top = 24.0 + FLOOR_HOVER;
        // Over the head, with nothing below.
        let mut e = entity(Vec3::new(10.0, 10.0, -90.0));
        assert_eq!(GroundGrid::default().settle_with(&mut e, 0.0, hill), Stood::Steep);
        assert_eq!(e.position.z, on_top);
        for map in [vec![], vec![plane(-500.0, 1000.0, Pass::Opaque, 0)], vec![plane(-16384.0, 1000.0, Pass::Opaque, 0)]] {
            let grid = GroundGrid::build(&Scene { draws: map, ..scene() });
            // The server names the height of the feet, so the body starts inside the hill.
            let mut e = entity(Vec3::new(10.0, 10.0, 15.0));
            assert_eq!(grid.place_with(&mut e, hill), Stood::Steep);
            assert_eq!(e.position.z, on_top);
            for z in [-10.0, 15.0, on_top] {
                let mut e = entity(Vec3::new(10.0, 10.0, z));
                assert_eq!(grid.settle_with(&mut e, 0.0, hill), Stood::Steep);
                assert_eq!(e.position.z, on_top);
            }
            let mut swimmer = entity(Vec3::new(10.0, 10.0, 15.0));
            assert_eq!(grid.unbury_with(&mut swimmer, 0.0, hill), Stood::Ground);
            assert_eq!(swimmer.position.z, on_top);
        }
    }

    /// Such as one that is seen through, or a platform that has moved since the grid was made. They stand on it like on any
    /// other floor, and it can take them along.
    #[test]
    fn a_level_floor_that_only_the_collision_knows_is_ordinary_ground() {
        let glass = |top: f32, bottom: f32| (bottom..=top).contains(&0.0).then_some(SolidFloor { z: 0.0, steep: false, terrain: false, water: false });
        for map in [vec![], vec![plane(-500.0, 1000.0, Pass::Opaque, 0)]] {
            let grid = GroundGrid::build(&Scene { draws: map, ..scene() });
            for z in [15.0, 24.0 + FLOOR_HOVER] {
                let (mut placed, mut settled) = (entity(Vec3::new(10.0, 10.0, z)), entity(Vec3::new(10.0, 10.0, z)));
                assert_eq!([grid.place_with(&mut placed, glass), grid.settle_with(&mut settled, 0.0, glass)], [Stood::Ground; 2]);
                assert_eq!([placed.position.z, settled.position.z], [24.0 + FLOOR_HOVER; 2]);
            }
        }
    }

    #[test]
    fn whoever_is_over_deep_water_floats_and_does_not_stand_on_the_bed() {
        let grid = GroundGrid::build(&scene());
        let water = |_: f32, _: f32| Some(SolidFloor { z: 300.0, steep: false, terrain: false, water: true });
        for (server, floats_at) in [(340.0, 323.0), (310.0, 310.0), (285.0, 285.0), (200.0, 200.0), (800.0, 800.0)] {
            let at = || Entity { collision_height: 23.0, ..entity(Vec3::new(10.0, 10.0, server)) };
            let (mut placed, mut settled, mut swimmer) = (at(), at(), at());
            assert_eq!([grid.place_with(&mut placed, water), grid.settle_with(&mut settled, 0.0, water)], [Stood::Afloat; 2]);
            assert_eq!([placed.position.z, settled.position.z], [floats_at; 2]);
            assert_eq!(grid.unbury_with(&mut swimmer, 0.0, water), Stood::Nowhere, "nobody is lifted out of the water");
            assert_eq!(swimmer.position.z, server);
        }
    }

    /// A bridge 100 over the head of somebody who falls into a chasm.
    #[test]
    fn nobody_is_lifted_onto_a_bridge_over_their_head() {
        let bridge = |top: f32, bottom: f32| (bottom..=top).contains(&150.0).then_some(SolidFloor { z: 150.0, steep: false, terrain: false, water: false });
        let mut e = entity(Vec3::new(10.0, 10.0, 24.0));
        assert_eq!(GroundGrid::default().settle_with(&mut e, 0.0, bridge), Stood::Nowhere);
        assert_eq!(GroundGrid::default().place_with(&mut e, bridge), Stood::Nowhere);
        assert_eq!(e.position.z, 24.0);
    }

    #[test]
    fn the_solid_world_is_only_asked_where_the_grid_has_no_floor_near_the_feet() {
        let grid = GroundGrid::build(&scene());
        let asked = |_: f32, _: f32| -> Option<SolidFloor> { panic!("the grid had it") };
        let mut e = entity(Vec3::new(10.0, 10.0, 100.0));
        assert_eq!([grid.place_with(&mut e, asked), grid.settle_with(&mut e, 0.0, asked)], [Stood::Ground; 2]);
        e.position.z = 100.0;
        assert_eq!(grid.unbury_with(&mut e, 0.0, asked), Stood::Ground);
        // Nothing solid nearer: the grid's far floor stands, below and above.
        let mut e = entity(Vec3::new(500.0, 500.0, 24.0 + 60.0));
        assert_eq!(grid.settle_with(&mut e, 0.0, |top, bottom| { assert_eq!((top, bottom), (108.0, 0.0)); None }), Stood::Ground);
        assert_eq!(e.position.z, 24.0 + FLOOR_HOVER);
        let mut e = entity(Vec3::new(10.0, 10.0, 100.0 + 24.0 - 80.0));
        assert_eq!(grid.place_with(&mut e, |_, _| None), Stood::Ground);
        let nothing = e.position;
        let mut e = entity(Vec3::new(10.0, 10.0, 100.0 + 24.0 - 80.0));
        assert!(grid.place(&mut e));
        assert_eq!(e.position, nothing);
    }

    #[test]
    fn a_pawn_the_server_put_into_the_floor_is_taken_out_of_it() {
        let grid = GroundGrid::build(&scene());
        let on_the_floor = Vec3::new(10.0, 10.0, 100.0);
        let mut walker = entity(on_the_floor);
        assert!(grid.settle(&mut walker, 0.0));
        assert_eq!(walker.position.z, 124.0 + FLOOR_HOVER);
        let mut swimmer = entity(on_the_floor);
        assert!(grid.unbury(&mut swimmer, 0.0));
        assert_eq!(swimmer.position.z, 124.0 + FLOOR_HOVER);
        let afloat = Vec3::new(10.0, 10.0, 100.0 + 24.0 + 150.0);
        let mut swimmer = entity(afloat);
        assert!(!grid.unbury(&mut swimmer, 0.0));
        assert_eq!(swimmer.position, afloat);
    }

    #[test]
    fn a_pawn_the_server_carried_under_a_ramp_is_put_on_it() {
        let grid = GroundGrid::build(&scene());
        let under = Vec3::new(10.0, 10.0, 100.0 - 200.0);
        for swims in [false, true] {
            let mut e = entity(under);
            let lifted = if swims { grid.unbury(&mut e, 300.0) } else { grid.settle(&mut e, 300.0) };
            assert!(lifted, "swims {swims}");
            assert_eq!(e.position.z, 124.0 + FLOOR_HOVER);
            let mut e = entity(under);
            let lifted = if swims { grid.unbury(&mut e, 0.0) } else { grid.settle(&mut e, 0.0) };
            assert!(!lifted, "swims {swims}");
            assert_eq!(e.position, under);
        }
    }

    #[test]
    fn place_keeps_the_collision_center_a_height_and_the_hover_above_the_floor() {
        let grid = GroundGrid::build(&scene());
        let mut e = entity(Vec3::new(10.0, 10.0, 100.0 + 24.0 - 3.0));
        assert!(grid.place(&mut e));
        assert_eq!(e.position, Vec3::new(10.0, 10.0, 124.0 + FLOOR_HOVER));
        let mut e = entity(Vec3::new(10.0, 10.0, 100.0 + 24.0 + ENGINE_PLACE_ABOVE - 1.0));
        assert!(grid.place(&mut e));
        assert_eq!(e.position.z, 124.0 + FLOOR_HOVER);
        assert_eq!(grid.placement_floor(10.0, 10.0, 100.0 + ENGINE_PLACE_ABOVE - 1.0, 24.0), Some(100.0));
        assert_eq!(grid.placement_floor(5000.0, 0.0, 0.0, 24.0), None);
    }

    #[test]
    fn a_placed_pawn_hovers_between_the_engine_floor_distances_and_places_again_in_place() {
        let grid = GroundGrid::build(&scene());
        let mut e = entity(Vec3::new(10.0, 10.0, 130.0));
        assert!(grid.place(&mut e));
        let bottom = e.position.z - e.collision_height;
        assert!(bottom - 100.0 >= MIN_FLOOR_DIST && bottom - 100.0 <= MAX_FLOOR_DIST, "{bottom}");
        assert_eq!(FLOOR_HOVER, 2.15);
        let before = e.position;
        assert!(grid.place(&mut e));
        assert_eq!(e.position, before);
    }

    #[test]
    fn a_body_on_a_rock_that_only_the_collision_knows_is_not_put_under_it() {
        // Flat ground at 100, and the server names 23 above a rock that reaches 170.
        let grid = GroundGrid::build(&scene());
        let rock = SolidFloor { z: 170.0, steep: true, terrain: false, water: false };
        for height in [14.3, 24.0, 47.2] {
            let mut e = Entity { collision_height: height, ..entity(Vec3::new(10.0, 10.0, 193.0)) };
            let stood = grid.place_with(&mut e, |top, bottom| (bottom..=top).contains(&rock.z).then_some(rock));
            assert_eq!((stood, e.position.z), (Stood::Steep, 170.0 + height + FLOOR_HOVER), "{height}");
        }
        // Who stands on the ground stays there, whatever is above.
        let mut e = Entity { collision_height: 89.7, ..entity(Vec3::new(10.0, 10.0, 100.0 + 89.7)) };
        assert_eq!(grid.place_with(&mut e, |_, _| Some(rock)), Stood::Ground);
        assert_eq!(e.position.z, 100.0 + 89.7 + FLOOR_HOVER);
    }

    #[test]
    fn a_tall_body_stands_on_the_floor_the_server_means_and_not_on_the_one_below_it() {
        // The upper floor is at 100, the lower one at 0. The server names 23 above the upper one.
        let grid = GroundGrid::build(&scene());
        for height in [24.0, 43.7, 47.2, 89.7] {
            let mut e = Entity { collision_height: height, ..entity(Vec3::new(10.0, 10.0, 123.0)) };
            assert!(grid.place(&mut e));
            assert_eq!(e.position.z, 100.0 + height + FLOOR_HOVER, "{height}");
        }
        // Its feet are where they should be, inside something that reaches up to its middle.
        let mut e = Entity { collision_height: 89.7, ..entity(Vec3::new(10.0, 10.0, 89.7)) };
        assert!(grid.place(&mut e));
        let on_top = Entity { collision_height: 89.7, ..entity(Vec3::new(10.0, 10.0, 100.0 + 89.7)) };
        assert_eq!(e.position.z, 89.7 + FLOOR_HOVER);
        let mut e = on_top;
        assert!(grid.place(&mut e));
        assert_eq!(e.position.z, 100.0 + 89.7 + FLOOR_HOVER);
    }

    #[test]
    fn place_lifts_an_entity_buried_below_the_floor_and_widens_the_search_by_30_per_retry() {
        let grid = GroundGrid::build(&scene());
        let mut e = entity(Vec3::new(10.0, 10.0, 100.0 + 24.0 - 40.0));
        assert!(grid.place(&mut e));
        assert_eq!(e.position, Vec3::new(10.0, 10.0, 124.0 + FLOOR_HOVER));
        let mut e = entity(Vec3::new(500.0, 500.0, 24.0 - 40.0));
        assert!(grid.place(&mut e));
        assert_eq!(e.position, Vec3::new(500.0, 500.0, 24.0 + FLOOR_HOVER));
        let mut e = entity(Vec3::new(10.0, 10.0, 24.0 - 40.0));
        assert!(grid.place(&mut e));
        assert_eq!(e.position.z, 24.0 + FLOOR_HOVER);
        let mut e = entity(Vec3::new(10.0, 10.0, 100.0 + 24.0 - 600.0));
        assert!(grid.place(&mut e));
        assert_eq!(e.position.z, 24.0 + FLOOR_HOVER);
        let mut e = entity(Vec3::new(10.0, 10.0, 100.0 + 24.0 + 700.0));
        assert!(grid.place(&mut e));
        assert_eq!(e.position.z, 124.0 + FLOOR_HOVER);
        let widest = ENGINE_PLACE_ABOVE + ENGINE_PLACE_STEP * (ENGINE_PLACE_RETRIES - 1) as f32;
        let mut e = entity(Vec3::new(10.0, 10.0, 24.0 - widest - 1.0));
        assert!(!grid.place(&mut e));
        assert_eq!(e.position.z, 24.0 - widest - 1.0);
        let mut e = entity(Vec3::new(5000.0, 0.0, 0.0));
        assert!(!grid.place(&mut e));
    }
}

#[cfg(test)]
mod giran {
    use super::*;
    use killer_assets::client::Client;
    use std::path::PathBuf;

    #[test]
    #[ignore = "needs the C4 client: checks what is in its map of Giran"]
    fn the_giran_player_start_hangs_84_units_above_its_floor() {
        let Some(root) = std::env::var_os("KILLER_CLIENT_DIR").map(PathBuf::from) else { return };
        let mut client = Client::open(&root).unwrap();
        let loaded = client.load_level("22_22").unwrap();
        let scene = killer_assets::scene::build_scene_with(&mut client, &loaded.level, &killer_assets::options::ClientOptions::default(), killer_assets::scene::Neighbours::default());
        let start = loaded.level.actors.iter().find(|a| a.class.eq_ignore_ascii_case("PlayerStart")).unwrap();
        let [x, y, z] = start.placement.location;
        let grid = GroundGrid::build(&scene);
        assert_eq!(grid.ground_at(x, y, z, z - 600.0), Some(-3417.0));
        assert_eq!(grid.ground_at(x, y, z + 400.0, z - 600.0), Some(-3229.0));
        assert_eq!(crate::trace::TraceMesh::from_scene(&scene).nearest_hit(Vec3::new(x, y, z), Vec3::new(x, y, z - 600.0)), Some(84.0));
    }
}
