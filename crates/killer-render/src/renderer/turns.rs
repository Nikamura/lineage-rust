//! Where two surfaces lie in the same place, the one drawn last is seen. Maps have many such places, where a wall runs into
//! another one. Grouping pieces by material must not change which surface that is, so a piece takes a later turn than those
//! before it that it covers.

use super::GpuDraw;
use glam::{IVec3, Vec3};
use killer_assets::scene::{DrawKind, MeshDraw};
use rustc_hash::FxHashMap;

/// Side of the cubes in which surfaces are looked for, in world units.
const CELL: f32 = 512.0;
/// Surfaces this near to each other look like one from far away.
const NEAR: f32 = 0.5;
/// Pieces that only meet at an edge don't cover each other.
const EDGE: f32 = 0.5;
/// Steps in the direction of a surface that tell one from another.
const STEPS: f32 = 8.0;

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
    cells: FxHashMap<(IVec3, IVec3), Vec<Surface>>,
    pieces: Vec<(u32, (super::MaterialId, u32))>,
}

impl Turns {
    pub fn take(&mut self, piece: &mut GpuDraw, draw: &MeshDraw) {
        if !piece.solid || draw.kind == DrawKind::Bsp || !draw.instances.is_empty() {
            return;
        }
        let number = self.pieces.len() as u32;
        let key = (piece.material, piece.place());
        let mut turn = 0;
        for surface in surfaces(draw, number) {
            let steps = surface.normal * STEPS;
            let [from, to] = [surface.low - NEAR, surface.high + NEAR].map(|corner| (corner / CELL).floor().as_ivec3());
            for direction in rounded(steps) {
                for x in from.x..=to.x {
                    for y in from.y..=to.y {
                        for z in from.z..=to.z {
                            let Some(cell) = self.cells.get(&(direction, IVec3::new(x, y, z))) else { continue };
                            for other in cell.iter().filter(|other| other.piece != number) {
                                let (before, its_key) = self.pieces[other.piece as usize];
                                if (before, its_key) > (turn, key) && surface.covers(other) {
                                    turn = before + u32::from(its_key > key);
                                }
                            }
                        }
                    }
                }
            }
            let direction = steps.round().as_ivec3();
            for x in from.x..=to.x {
                for y in from.y..=to.y {
                    for z in from.z..=to.z {
                        self.cells.entry((direction, IVec3::new(x, y, z))).or_default().push(surface);
                    }
                }
            }
        }
        piece.turn = turn;
        self.pieces.push((turn, key));
    }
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
    found
}
