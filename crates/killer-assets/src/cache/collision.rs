//! What `Resources::tile` finds out about a level, for somebody else than the one who read it.

use super::{CacheError, R, Reader, Writer};
use crate::collision::resources::{Actor, Bounds, MusicVolumeActor, PhysicsProps, PreparedTile, Primitive, Tile, VolumeActor};
use crate::collision::terrain::Vertices;
use std::io::{self, Read, Write};

fn write_props<W: Write>(w: &mut Writer<W>, p: &PhysicsProps) {
    w.f32s(&p.gravity);
    w.f32s(&p.zone_velocity);
    w.f32s(&[p.ground_friction, p.terminal_velocity, p.fluid_friction]);
    w.i32s(&[p.priority, p.step_sound_id]);
    for flag in [p.water, p.l2_water, p.l2_step] {
        w.bool(flag);
    }
    w.option(p.veil, |w, veil| w.put(&veil));
}

fn read_props<I: Read>(r: &mut Reader<I>) -> R<PhysicsProps> {
    let (gravity, zone_velocity) = (r.f32s()?, r.f32s()?);
    let [ground_friction, terminal_velocity, fluid_friction] = r.f32s()?;
    let [priority, step_sound_id] = r.i32s()?;
    Ok(PhysicsProps {
        gravity, zone_velocity, ground_friction, terminal_velocity, fluid_friction, priority, step_sound_id,
        water: r.bool()?,
        l2_water: r.bool()?,
        l2_step: r.bool()?,
        veil: r.option(|r| r.array())?,
    })
}

pub fn write_collision(out: impl Write, prepared: &PreparedTile) -> io::Result<()> {
    let mut w = Writer { out, error: None };
    let PreparedTile { tile, bounds } = prepared;
    w.len(bounds.len());
    for (path, bounds) in bounds {
        w.str(path);
        w.f32s(bounds.bounds.as_flattened());
        w.option(bounds.model.as_deref(), |w, model| w.str(model));
    }
    w.len(tile.actors.len());
    for actor in &tile.actors {
        w.len(actor.index);
        w.u32(actor.trace_flags);
        match &actor.primitive {
            Primitive::Mesh(path) => { w.u8(0); w.str(path); }
            Primitive::Model(path) => { w.u8(1); w.str(path); }
            Primitive::Cylinder { radius, height } => { w.u8(2); w.f32s(&[*radius, *height]); }
        }
        w.f32s(&actor.pre_pivot);
        w.bool(actor.static_mesh_actor);
        w.bool(actor.immediately_stop);
        w.option(actor.pushable_mass, |w, mass| w.f32(mass));
    }
    w.len(tile.volumes.len());
    for volume in &tile.volumes {
        w.len(volume.index);
        w.str(&volume.brush);
        w.f32s(&volume.pre_pivot);
        write_props(&mut w, &volume.props);
    }
    w.option(tile.default_volume.as_ref(), write_props);
    w.len(tile.music_volumes.len());
    for volume in &tile.music_volumes {
        w.len(volume.index);
        w.str(&volume.brush);
        w.f32s(&volume.pre_pivot);
        w.i32(volume.music_id);
        w.bool(volume.force_play);
        w.bool(volume.looped);
    }
    w.len(tile.terrains.len());
    for terrain in &tile.terrains {
        w.len(terrain.size[0]);
        w.len(terrain.size[1]);
        w.bytes(bytemuck::cast_slice(&terrain.points));
    }
    w.error.map_or(Ok(()), Err)
}

/// `actor_count` and `terrain_count` are how many of them the level has. What belongs to none of them is refused.
pub fn read_collision(input: impl Read, actor_count: usize, terrain_count: usize) -> R<PreparedTile> {
    let mut r = Reader { input };
    let bounds = r.vec(|r| {
        let path = r.str()?;
        let bounds = [r.f32s()?, r.f32s()?];
        Ok((path, Bounds { bounds, model: r.option(|r| r.str())? }))
    })?;
    let actors = r.vec(|r| Ok(Actor {
        index: r.len()?,
        trace_flags: r.u32()?,
        primitive: match r.u8()? {
            0 => Primitive::Mesh(r.str()?),
            1 => Primitive::Model(r.str()?),
            2 => Primitive::Cylinder { radius: r.f32()?, height: r.f32()? },
            _ => return Err(CacheError::Invalid("primitive")),
        },
        pre_pivot: r.f32s()?,
        static_mesh_actor: r.bool()?,
        immediately_stop: r.bool()?,
        pushable_mass: r.option(|r| r.f32())?,
        placed: Default::default(),
    }))?;
    let volumes = r.vec(|r| Ok(VolumeActor { index: r.len()?, brush: r.str()?, pre_pivot: r.f32s()?, props: read_props(r)? }))?;
    let default_volume = r.option(read_props)?;
    let music_volumes = r.vec(|r| Ok(MusicVolumeActor { index: r.len()?, brush: r.str()?, pre_pivot: r.f32s()?, music_id: r.i32()?, force_play: r.bool()?, looped: r.bool()? }))?;
    let terrains = r.vec(|r| {
        let size = [r.len()?, r.len()?];
        let points: Vec<[f32; 3]> = super::pod_vec(r)?;
        if size[0].checked_mul(size[1]) != Some(points.len()) {
            return Err(CacheError::Invalid("terrain"));
        }
        Ok(Vertices { size, points })
    })?;
    let mut indices = actors.iter().map(|a| a.index).chain(volumes.iter().map(|v| v.index)).chain(music_volumes.iter().map(|v| v.index));
    if indices.any(|index| index >= actor_count) || terrains.len() != terrain_count {
        return Err(CacheError::Invalid("level"));
    }
    Ok(PreparedTile { tile: Tile { actors, volumes, default_volume, music_volumes, terrains }, bounds })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(water: bool) -> PhysicsProps {
        PhysicsProps { gravity: [0.0, 0.0, -950.0], zone_velocity: [1.0, 2.0, 3.0], ground_friction: 8.0, terminal_velocity: 2500.0, fluid_friction: 0.3, priority: 7, water, l2_water: true, l2_step: false, step_sound_id: -4, veil: water.then_some([1, 2, 3, 4]) }
    }

    #[test]
    fn a_prepared_tile_comes_back_as_it_was_and_a_cut_one_is_refused() {
        let actor = |index, primitive, pushable_mass| Actor { index, trace_flags: 0x80, primitive, pre_pivot: [1.0, -2.0, 0.5], static_mesh_actor: index == 0, immediately_stop: index != 0, pushable_mass, placed: Default::default() };
        let tile = Tile {
            actors: vec![actor(0, Primitive::Mesh("a.B".into()), None), actor(5, Primitive::Model("22_22.Model7".into()), Some(3.5)), actor(9, Primitive::Cylinder { radius: 12.0, height: 40.0 }, None)],
            volumes: vec![VolumeActor { index: 3, brush: "b".into(), pre_pivot: [0.0; 3], props: props(true) }],
            default_volume: Some(props(false)),
            music_volumes: vec![MusicVolumeActor { index: 4, brush: "m".into(), pre_pivot: [9.0; 3], music_id: 12, force_play: true, looped: false }],
            terrains: vec![Vertices { size: [2, 1], points: vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]] }],
        };
        let prepared = PreparedTile { tile, bounds: vec![("a.B".into(), Bounds { bounds: [[-1.0; 3], [1.0; 3]], model: Some("m.n".into()) }), ("c".into(), Bounds { bounds: [[0.0; 3]; 2], model: None })] };
        let mut bytes = Vec::new();
        write_collision(&mut bytes, &prepared).unwrap();
        let back = read_collision(bytes.as_slice(), 10, 1).unwrap();
        let mut again = Vec::new();
        write_collision(&mut again, &back).unwrap();
        assert_eq!(bytes, again);
        assert_eq!(back.tile.volumes[0].props, props(true));
        assert_eq!(back.tile.terrains[0].points, prepared.tile.terrains[0].points);
        assert!(matches!(&back.tile.actors[1].primitive, Primitive::Model(path) if path == "22_22.Model7"));
        assert!(read_collision(&bytes[..bytes.len() - 1], 10, 1).is_err());
        assert!(read_collision(bytes.as_slice(), 9, 1).is_err(), "the level has no actor 9");
        assert!(read_collision(bytes.as_slice(), 10, 2).is_err(), "the level has another terrain");
    }
}
