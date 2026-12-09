//! `AActor::physTrailer` (Engine.dll C4, export `?physTrailer@AActor@@QAEXM@Z`, body at 0x105fe2c0 with image base
//! 0x10300000), the `Physics == 10` branch:
//!
//! ```text
//! if (bRelativeTrail)        NewLocation = Owner.Location + RelativeTrailOffset.TransformVectorBy(GMath.UnitCoords / Owner.Rotation)
//! else if (bTrailerPrePivot) NewLocation = Owner.Location + GetTrailerPrePivot()      // AEmitter: TrailerPrePivot
//! else                       NewLocation = Owner.Location
//! XLevel->FarMoveActor(this, NewLocation, 0, 1)
//! NewRotation = bTrailerSameRotation ? Owner.Rotation : Rotation
//! ```
//!
//! `RelativeTrailOffset` is the Actor vector at `+0x68` (declared next to `bRelativeTrail` in Engine.u). The relative
//! branch ignores `TrailerPrePivot`, even the one `AActor::SpawnSkillEffect` computes for a relative spawn.

use glam::Vec3;

/// `RelativeTrailOffset.TransformVectorBy(GMath.UnitCoords / Rotation)`: the offset turned from the owner's frame
/// into the world (UnrealScript `Offset >> Rotation`).
pub fn relative_offset(rotation: [i32; 3], offset: [f32; 3]) -> [f32; 3] {
    (crate::scene::transform::rotator_matrix(rotation) * Vec3::from(offset)).to_array()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offset_turns_with_the_owner_yaw() {
        assert_eq!(relative_offset([0, 0, 0], [0.0, 0.0, 0.0]), [0.0, 0.0, 0.0]);
        let ahead = relative_offset([0, 16384, 0], [10.0, 0.0, 5.0]);
        assert!((Vec3::from(ahead) - Vec3::new(0.0, 10.0, 5.0)).length() < 1e-3, "{ahead:?}");
    }
}
