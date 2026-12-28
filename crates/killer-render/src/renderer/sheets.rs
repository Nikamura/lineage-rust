//! Level see-through surfaces of the map, which are nearly all water. The sea of a tile is one piece, 32768 wide, so the
//! distance to its middle says nothing about what is in front of it. But whatever is on the other side of a plane is
//! behind it, wherever the camera looks, and whatever is on the camera's side is in front.

use super::GpuDraw;
use glam::Vec3;
use killer_assets::scene::{DrawKind, MeshDraw, Pass};
use std::cmp::Reverse;

/// Corners this far apart in height still make a level surface.
const LEVEL: f32 = 1.0;

/// The height of `draw`, if it is such a surface.
pub(super) fn height(draw: &MeshDraw, is_sky: bool) -> Option<f32> {
    if draw.kind != DrawKind::Bsp || draw.pass != Pass::Translucent || is_sky {
        return None;
    }
    let mut heights = draw.indices.iter().filter_map(|&index| draw.vertices.get(index as usize)).map(|vertex| vertex.position[2]);
    let first = heights.next()?;
    heights.all(|height| (height - first).abs() <= LEVEL).then_some(first)
}

/// The surfaces of one frame, seen from one place.
pub(super) struct Sheets {
    pub eye: f32,
    pub heights: Vec<f32>,
}

/// What has the higher one is further back.
pub(super) type Side = Reverse<usize>;

impl Sheets {
    pub fn new<'a>(draws: impl Iterator<Item = &'a GpuDraw>, eye: Vec3) -> Self {
        let mut heights: Vec<f32> = draws.filter_map(|draw| draw.sheet).collect();
        heights.sort_unstable_by(f32::total_cmp);
        heights.dedup();
        Self { eye: eye.z, heights }
    }

    fn between(&self, height: f32) -> impl Iterator<Item = &f32> {
        self.heights.iter().filter(move |&&sheet| (sheet > self.eye) != (sheet > height))
    }

    /// Of something whose middle is at `height`.
    pub fn side(&self, height: f32) -> Side {
        Reverse(2 * self.between(height).count())
    }

    pub fn side_of(&self, draw: &GpuDraw) -> Side {
        match draw.sheet {
            Some(height) => Reverse(2 * self.between(height).filter(|&&sheet| sheet != height).count() + 1),
            None => self.side(draw.middle.unwrap_or(draw.center.z)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_across_the_water_is_further_back_from_above_and_from_below() {
        let seen = |eye: f32| {
            let sheets = Sheets { eye, heights: vec![-3780.0, -3100.0] };
            [-4000.0, -3500.0, -3000.0].map(|height| sheets.side(height).0)
        };
        assert_eq!(seen(-2900.0), [4, 2, 0]);
        assert_eq!(seen(-3600.0), [2, 0, 2]);
        assert_eq!(seen(-3900.0), [0, 2, 4]);
        assert_eq!(Sheets { eye: 0.0, heights: Vec::new() }.side(-100.0), Reverse(0));
    }
}
