//! Reads what people nearby may walk into before they get there. A trace that lacks a mesh has to wait for its file, and
//! in a browser the picture waits with it.

use super::resources::{Primitive, Resources};
use super::world::{View, world_box};
use crate::client::Client;
use glam::Vec3;
use killer_platform::deferred_io::{self, Ticket};
use killer_platform::slices;
use killer_platform::time::{Duration, Instant};
use std::collections::{HashSet, VecDeque};

/// How far around the viewer everything is read. A town has about 10 MB of meshes within it.
const REACH: f32 = 3000.0;
/// Who arrives somewhere stands on this or bumps into it at once.
const ARRIVAL: f32 = 256.0;
/// How far the viewer goes before looking around again.
const STEP: f32 = 256.0;
/// How many pieces wait for their files at the same time.
const TOGETHER: usize = 16;
/// Nothing new is begun in a frame after this.
const BUDGET: Duration = Duration::from_millis(1);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Piece {
    Mesh(String),
    Model(String),
}

#[derive(Default)]
pub struct Ahead {
    around: Option<(Vec3, Vec<String>)>,
    wanted: VecDeque<Piece>,
    reading: Vec<(Piece, Ticket)>,
}

impl Ahead {
    /// Goes on with the reading, without waiting for a file.
    pub fn poll(&mut self, client: &mut Client, resources: &mut Resources, views: &[View], at: Vec3) {
        let started = Instant::now();
        let same = |(place, tiles): &(Vec3, Vec<String>)| place.distance(at) < STEP && tiles.iter().eq(views.iter().map(|view| &view.name));
        if !self.around.as_ref().is_some_and(same) {
            self.want(missing(resources, views, at, REACH));
            self.around = Some((at, views.iter().map(|view| view.name.clone()).collect()));
        }
        if self.wanted.is_empty() && self.reading.is_empty() { return; }
        let in_time = || started.elapsed() < BUDGET;
        self.reading.retain_mut(|(piece, ticket)| {
            if !in_time() || !deferred_io::ready(ticket) { return true; }
            read(piece, client, resources).is_err_and(|missing| { *ticket = missing; true })
        });
        while in_time() && self.reading.len() < TOGETHER && let Some(piece) = self.wanted.pop_front() {
            if let Err(missing) = read(&piece, client, resources) { self.reading.push((piece, missing)); }
        }
        deferred_io::dispatch();
    }

    /// What is still being read for another place gives way, or it would hold up what is needed here.
    fn want(&mut self, wanted: VecDeque<Piece>) {
        self.reading.retain(|(piece, _)| wanted.contains(piece));
        self.wanted = wanted;
        self.wanted.retain(|piece| !self.reading.iter().any(|(other, _)| other == piece));
    }
}

/// Reads what the first trace of somebody who arrives at `at` needs.
pub async fn arrive(client: &mut Client, resources: &mut Resources, views: &[View], at: Vec3) {
    let mut wanted = if slices::active() { missing(resources, views, at, ARRIVAL) } else { VecDeque::new() };
    while !wanted.is_empty() {
        let mut reading = Vec::new();
        for piece in std::mem::take(&mut wanted) {
            slices::breathe().await;
            if let Err(missing) = read(&piece, client, resources) { reading.push((piece, missing)); }
        }
        deferred_io::dispatch();
        while !reading.iter().all(|(_, ticket)| deferred_io::ready(ticket)) { slices::pause().await; }
        wanted = reading.into_iter().map(|(piece, _)| piece).collect();
    }
}

/// What can't be read at all is left to the trace that needs it, which says so.
fn read(piece: &Piece, client: &mut Client, resources: &mut Resources) -> Result<(), Ticket> {
    match piece {
        Piece::Mesh(path) => {
            if !resources.has_mesh(path) && let Ok(mesh) = client.attempt(|client| Resources::read_mesh(client, path))? { resources.keep_mesh(path, mesh); }
        }
        Piece::Model(path) => {
            if !resources.has_model(path) && let Ok(model) = client.attempt(|client| Resources::read_model(client, path))? { resources.keep_model(path, model); }
        }
    }
    Ok(())
}

/// The nearest first. The brushes of a tile come before all others, because the first trace looks at every one of them.
fn missing(resources: &Resources, views: &[View], at: Vec3, reach: f32) -> VecDeque<Piece> {
    let mut found = Vec::new();
    for view in views {
        let Some(tile) = resources.loaded_tile(&view.level) else { continue };
        for shape in &tile.actors {
            let Some(actor) = view.level.actors.get(shape.index) else { continue };
            let transform = super::transform::actor(actor.placement, actor.scale, shape.pre_pivot);
            match &shape.primitive {
                Primitive::Model(path) => if !resources.has_model(path) { found.push((-1.0, Piece::Model(path.clone()))); },
                Primitive::Mesh(path) => {
                    let Some(bounds) = resources.known_bounds(path) else { continue };
                    let (low, high) = world_box(bounds.bounds, transform);
                    let distance = (at.clamp(low, high) - at).truncate().length();
                    if distance > reach { continue; }
                    if let Some(model) = &bounds.model && !resources.has_model(model) { found.push((distance, Piece::Model(model.clone()))); }
                    if !resources.has_mesh(path) { found.push((distance, Piece::Mesh(path.clone()))); }
                }
                Primitive::Cylinder { .. } => {}
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut listed = HashSet::new();
    found.into_iter().map(|(_, piece)| piece).filter(|piece| listed.insert(piece.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::resources::{Actor, Bounds, PreparedTile, Tile};
    use std::sync::Arc;
    use ue2_level::Level;

    fn actor(index: usize, primitive: Primitive) -> Actor {
        Actor { index, trace_flags: 0x80, primitive, pre_pivot: [0.0; 3], static_mesh_actor: true, immediately_stop: false, pushable_mass: None, placed: Default::default() }
    }

    #[test]
    fn what_is_near_is_read_first_and_what_is_far_not_at_all() {
        let mut level = Level::default();
        for x in [2_500.0, 500.0, 500.0, 9_000.0, 9_000.0, 4_000.0] {
            let actor = crate::scene::props::spawnable_static_mesh_actor("", ue2_level::Placement { location: [x, 0.0, 0.0], rotation: [0; 3] });
            level.actors.push(actor);
        }
        let level = Arc::new(level);
        let mesh = |index, path: &str| actor(index, Primitive::Mesh(path.into()));
        let tile = Tile {
            actors: vec![mesh(0, "s.Late"), mesh(1, "s.Soon"), mesh(2, "s.soon2"), mesh(3, "s.far"), actor(4, Primitive::Model("t.brush".into())), mesh(5, "s.wide"), mesh(1, "s.Soon")],
            volumes: Vec::new(), default_volume: None, music_volumes: Vec::new(), terrains: Vec::new(),
        };
        let bounds = |size: f32, model: Option<&str>| Bounds { bounds: [[-size; 3], [size; 3]], model: model.map(Into::into) };
        let bounds = vec![("s.late".into(), bounds(10.0, None)), ("s.soon".into(), bounds(10.0, Some("s.hull"))), ("s.soon2".into(), bounds(5.0, None)), ("s.far".into(), bounds(10.0, None)), ("s.wide".into(), bounds(1_500.0, None))];
        let mut resources = Resources::default();
        resources.install(&level, PreparedTile { tile, bounds });
        let views = [View { name: "22_22".into(), level, poses: Default::default() }];
        let list = |paths: &[&str]| paths.iter().map(|path| if path.contains("hull") || path.contains("brush") { Piece::Model((*path).into()) } else { Piece::Mesh((*path).into()) }).collect::<VecDeque<_>>();
        assert_eq!(missing(&resources, &views, Vec3::ZERO, REACH), list(&["t.brush", "s.hull", "s.Soon", "s.soon2", "s.Late", "s.wide"]));
        assert_eq!(missing(&resources, &views, Vec3::ZERO, ARRIVAL), list(&["t.brush"]), "nothing stands that near");
        resources.keep_mesh("S.SOON", l2_catalog::StaticCollision { bounding_box: [[0.0; 3]; 2], simple_line: false, simple_box: false, positions: Vec::new(), triangles: Vec::new(), nodes: Vec::new(), model: None });
        assert!(!missing(&resources, &views, Vec3::ZERO, REACH).contains(&Piece::Mesh("s.Soon".into())), "whatever the letters look like");
    }

    #[test]
    fn elsewhere_the_reading_for_the_old_place_gives_way() {
        let mesh = |path: String| Piece::Mesh(path);
        let mut ahead = Ahead { reading: (0..TOGETHER).map(|index| (mesh(format!("s.old{index}")), Ticket::default())).collect(), ..Default::default() };
        ahead.want([mesh("s.new".into()), mesh("s.old3".into())].into());
        assert_eq!(ahead.reading.iter().map(|(piece, _)| piece).collect::<Vec<_>>(), [&mesh("s.old3".into())], "it is near here too");
        assert_eq!(ahead.wanted, [mesh("s.new".into())], "and isn't read twice");
    }
}
