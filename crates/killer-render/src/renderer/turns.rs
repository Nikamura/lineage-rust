//! Where two surfaces lie in the same place, the one drawn last is seen. Maps have many such places, where a wall runs into
//! another one. Grouping pieces by material must not change which surface that is, so a piece takes a later turn than those
//! before it that it covers.

use super::GpuDraw;
use glam::{IVec3, Vec3};
use killer_assets::scene::{DrawKind, MeshDraw};
use killer_platform::blocks::Blocks;
use rustc_hash::FxHashMap;

/// Side of the cubes in which surfaces are looked for, in world units.
const CELL: f32 = 512.0;
/// Surfaces this near to each other look like one from far away.
const NEAR: f32 = 0.5;
/// Pieces that only meet at an edge don't cover each other.
const EDGE: f32 = 0.5;
/// Steps in the direction of a surface that tell one from another.
const STEPS: f32 = 8.0;

/// Stands for the place before the first one of a cube.
const FIRST: u32 = u32::MAX;

/// The triangles of one piece in one plane.
#[derive(Clone, Copy)]
struct Surface {
    normal: Vec3,
    at: Vec3,
    low: Vec3,
    high: Vec3,
    piece: u32,
}

impl Surface {
    fn covers(&self, other: &Self) -> bool {
        self.normal.dot(other.normal) > 0.999
            && self.normal.dot(other.at - self.at).abs() < NEAR
            && (self.high.min(other.high) + NEAR - self.low.max(other.low)).cmpgt(Vec3::ZERO).all()
            // A plane that isn't level or upright has room in all three directions. Others are flat in one.
            && (self.high.min(other.high) - self.low.max(other.low)).cmpgt(Vec3::splat(EDGE)).bitmask().count_ones() >= 2
    }
}

/// The pieces so far. The order they come in is the one that counts.
#[derive(Default)]
pub(super) struct Turns {
    /// The last place of a cube and direction.
    cells: FxHashMap<u64, u32>,
    /// A place is a surface in a cube, by the number of the surface, with the place before it in the same cube.
    places: Blocks<(u32, u32)>,
    surfaces: Blocks<Surface>,
    pieces: Vec<(u32, (super::MaterialId, u32))>,
}

impl Turns {
    /// Terrain and BSP have a place of their own in the order, so only the static meshes need this.
    pub fn take(&mut self, piece: &mut GpuDraw, draw: &MeshDraw) {
        if !piece.solid || draw.kind != DrawKind::StaticMesh || !draw.instances.is_empty() {
            return;
        }
        let number = self.pieces.len() as u32;
        let key = (piece.material, piece.place);
        let mut turn = 0;
        for surface in surfaces(draw, number) {
            let steps = surface.normal * STEPS;
            for cube in cubes(&surface) {
                for direction in rounded(steps) {
                    let mut next = self.cells.get(&cell(cube, direction)).copied();
                    while let Some((other, before)) = next.map(|index| self.places[index as usize]) {
                        next = (before != FIRST).then_some(before);
                        let other = &self.surfaces[other as usize];
                        if other.piece == number {
                            continue;
                        }
                        let (its_turn, its_key) = self.pieces[other.piece as usize];
                        if (its_turn, its_key) > (turn, key) && surface.covers(other) {
                            turn = its_turn + u32::from(its_key > key);
                        }
                    }
                }
            }
            let direction = steps.round().as_ivec3();
            for cube in cubes(&surface) {
                let before = self.cells.insert(cell(cube, direction), self.places.len() as u32);
                self.places.push((self.surfaces.len() as u32, before.unwrap_or(FIRST)));
            }
            self.surfaces.push(surface);
        }
        piece.turn = turn;
        self.pieces.push((turn, key));
    }
}

fn cubes(surface: &Surface) -> impl Iterator<Item = IVec3> + use<> {
    let [from, to] = [surface.low - NEAR, surface.high + NEAR].map(|corner| (corner / CELL).floor().as_ivec3());
    (from.x..=to.x).flat_map(move |x| (from.y..=to.y).flat_map(move |y| (from.z..=to.z).map(move |z| IVec3::new(x, y, z))))
}

/// One number for a cube and a direction. Two that are far apart may get the same one, which only costs time.
fn cell(cube: IVec3, direction: IVec3) -> u64 {
    let bits = |value: i32, count: u32| u64::from(value as u32 & ((1 << count) - 1));
    [(cube.x, 14), (cube.y, 14), (cube.z, 14), (direction.x, 5), (direction.y, 5), (direction.z, 5)].into_iter().fold(0, |all, (value, count)| all << count | bits(value, count))
}

/// The step of a direction, and the next one where it is close to the border.
fn rounded(steps: Vec3) -> impl Iterator<Item = IVec3> {
    let near = |value: f32| {
        let (low, high) = ((value - 0.1).round() as i32, (value + 0.1).round() as i32);
        low..=high
    };
    near(steps.x).flat_map(move |x| near(steps.y).flat_map(move |y| near(steps.z).map(move |z| IVec3::new(x, y, z))))
}

fn surfaces(draw: &MeshDraw, piece: u32) -> Vec<Surface> {
    let mut found: Vec<Surface> = Vec::new();
    for corners in draw.indices.as_chunks::<3>().0 {
        let corner = |index: u32| draw.vertices.get(index as usize).map(|vertex| Vec3::from(vertex.position));
        let (Some(a), Some(b), Some(c)) = (corner(corners[0]), corner(corners[1]), corner(corners[2])) else { continue };
        let normal = (b - a).cross(c - a).normalize_or_zero();
        if normal == Vec3::ZERO {
            continue;
        }
        let (low, high) = (a.min(b).min(c), a.max(b).max(c));
        // Neighbouring triangles mostly follow each other.
        match found.iter_mut().rev().take(8).find(|known| known.normal.dot(normal) > 0.9999 && known.normal.dot(a - known.at).abs() < NEAR / 4.0) {
            Some(known) => (known.low, known.high) = (known.low.min(low), known.high.max(high)),
            None => found.push(Surface { normal, at: a, low, high, piece }),
        }
    }
    // One that is seen from behind as well can cover what faces the other way.
    if draw.material.passes.iter().any(|pass| pass.two_sided) {
        found.extend(found.clone().into_iter().map(|surface| Surface { normal: -surface.normal, ..surface }));
    }
    found
}
