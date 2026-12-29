use glam::Vec3;
use std::sync::Arc;
use killer_assets::client::Client;
use killer_assets::collision::resources::Resources;
use killer_assets::collision::world::{Spawned, Surface, Target, View, physics_volume_at, point_check, trace_spawned, water_surface};
use crate::ground::{SolidFloor, Stood, WALKABLE_FLOOR_Z};
use killer_assets::pickup::TraceQuery;
use killer_world::walk::{ControllerCall, HitActor, Sweep, SweepHit, WORLD_FLAGS};

pub struct WorldSweep<'a> {
    pub client: &'a mut Client,
    pub resources: &'a mut Resources,
    pub views: &'a [View],
    pub targets: Vec<Target>,
    pub spawned: Vec<Spawned>,
    pub error: Option<String>,
    pub current: i32,
    pub calls: Vec<(i32, ControllerCall)>,
}

impl<'a> WorldSweep<'a> {
    pub fn new(client: &'a mut Client, resources: &'a mut Resources, views: &'a [View]) -> Self {
        Self { client, resources, views, targets: Vec::new(), spawned: Vec::new(), error: None, current: 0, calls: Vec::new() }
    }
}

fn hit_actor(selection: &killer_assets::collision::world::Selection) -> HitActor {
    if selection.target.is_some() {
        HitActor::Pawn
    } else {
        HitActor::Other { immediately_stop: selection.immediately_stop, pushable_mass: selection.pushable_mass }
    }
}

impl Sweep for WorldSweep<'_> {
    fn water_surface_crossed(&mut self, from: Vec3, to: Vec3) -> bool {
        match killer_assets::collision::world::water_surface_crossed(self.client, self.resources, self.views, from, to) {
            Ok(crossed) => crossed,
            Err(error) => {
                self.error.get_or_insert(error);
                false
            }
        }
    }

    fn water_entry(&mut self, from: Vec3, to: Vec3) -> Option<Vec3> {
        match killer_assets::collision::world::water_entry(self.client, self.resources, self.views, from, to) {
            Ok(entry) => entry,
            Err(error) => {
                self.error.get_or_insert(error);
                None
            }
        }
    }

    fn sweep(&mut self, start: Vec3, end: Vec3, extent: Vec3, flags: u32) -> Option<SweepHit> {
        self.line_check(start, end, extent, flags).map(|(hit, _)| hit)
    }

    fn line_check(&mut self, start: Vec3, end: Vec3, extent: Vec3, _flags: u32) -> Option<(SweepHit, Vec3)> {
        let query = TraceQuery { start, end, extent, flags: WORLD_FLAGS };
        match trace_spawned(self.client, self.resources, self.views, query, &self.targets, &self.spawned) {
            Ok(selection) => selection.map(|selection| (SweepHit { time: selection.hit.time, normal: selection.hit.normal, actor: hit_actor(&selection) }, selection.hit.position)),
            Err(error) => {
                self.error.get_or_insert(error);
                None
            }
        }
    }

    fn encroaching(&mut self, location: Vec3, extent: Vec3) -> Option<bool> {
        match killer_assets::collision::world::point_check(self.client, self.resources, self.views, &self.spawned, location, extent) {
            Ok(blocked) => Some(blocked),
            Err(error) => {
                self.error.get_or_insert(error);
                None
            }
        }
    }

    fn controller_call(&mut self, call: ControllerCall) {
        self.calls.push((self.current, call));
    }
}

pub fn camera_hit(client: &mut Client, resources: &mut Resources, views: &[View], spawned: &[Spawned], from: Vec3, to: Vec3, extent: f32) -> Result<Option<crate::trace::Hit>, String> {
    let query = TraceQuery { start: from, end: to, extent: Vec3::splat(extent), flags: WORLD_FLAGS };
    let hit = trace_spawned(client, resources, views, query, &[], spawned)?;
    Ok(hit.map(|selection| crate::trace::Hit {
        distance: selection.hit.time * (to - from).length(),
        terrain: selection.surface == Some(Surface::Terrain),
    }))
}

/// A face steeper than this is a wall, or the underside of something: nobody stands on it, not even while sliding.
const FLOOR_NORMAL_Z: f32 = 0.1;

/// The first floor from one height down to another that the body of somebody at `position` comes to stand on, also one too
/// steep to walk on: `GroundGrid` has only the others. Over deep water it is the surface.
pub fn solid_floor(client: &mut Client, resources: &mut Resources, views: &[View], position: Vec3, extent: Vec3, top: f32, bottom: f32) -> Option<SolidFloor> {
    let floor = first_floor(position, extent, top, bottom, |query| {
        let found = trace_spawned(client, resources, views, query, &[], &[]).ok()??;
        let inside = point_check(client, resources, views, &[], query.start, query.extent).ok()?;
        Some(Stop { z: found.hit.position.z, normal_z: found.hit.normal.z, terrain: found.surface == Some(Surface::Terrain), inside })
    });
    over_water(position.z, extent.z, floor, bottom, |head, bed| water_surface(client, resources, views, position.with_z(head), bed).ok()?)
}

/// `floor`, or the surface of the water if the floor is further down than the server can mean. Without this whoever swims
/// appeared on the bed, from any depth.
/// `surface` gives the height at which a line down from the head reaches water, which is the head itself under water.
fn over_water(center: f32, height: f32, floor: Option<SolidFloor>, bottom: f32, surface: impl FnOnce(f32, f32) -> Option<f32>) -> Option<SolidFloor> {
    let (head, near) = (center + height, crate::ground::near(center - height, height));
    let bed = floor.map_or(bottom, |floor| floor.z);
    if bed >= near {
        return floor;
    }
    surface(head, bed).map(|z| SolidFloor { z, steep: false, terrain: false, water: true }).or(floor)
}

/// What stopped a body on its way down, and whether it was already in something where it began.
struct Stop {
    z: f32,
    normal_z: f32,
    terrain: bool,
    inside: bool,
}

/// A body that starts inside something, or that a wall or an overhang stops, says nothing about the floor. Then a line
/// through its middle has to find it.
fn first_floor(position: Vec3, extent: Vec3, top: f32, bottom: f32, mut look: impl FnMut(TraceQuery) -> Option<Stop>) -> Option<SolidFloor> {
    [extent, Vec3::splat(0.1)].into_iter().find_map(|extent| {
        let stop = look(TraceQuery { start: position.with_z(top + extent.z), end: position.with_z(bottom + extent.z), extent, flags: WORLD_FLAGS })?;
        let floor = stop.normal_z >= FLOOR_NORMAL_Z && !stop.inside;
        floor.then_some(SolidFloor { z: stop.z - extent.z, steep: stop.normal_z < WALKABLE_FLOOR_Z, terrain: stop.terrain, water: false })
    })
}

/// The first solid thing between two places, and whether it is a ship. Fails when nobody can tell, also because the map is not there yet.
pub fn floor_between(client: &mut Client, resources: &mut Resources, views: &[View], spawned: &[Spawned], from: Vec3, to: Vec3) -> Result<Option<crate::ferries::Floor>, String> {
    let query = TraceQuery { start: from, end: to, extent: Vec3::ONE, flags: WORLD_FLAGS };
    if let Some(selection) = trace_spawned(client, resources, views, query, &[], spawned)? {
        return Ok(Some(crate::ferries::Floor { z: selection.hit.position.z - 1.0, vehicle: selection.vehicle }));
    }
    let tile = killer_assets::tiles::tile_name(from.x, from.y);
    if views.iter().any(|view| view.name == tile) { Ok(None) } else { Err(format!("{tile} não carregado")) }
}

/// The ships whose deck is there to stand on.
pub fn decks(views: &[View], spawned: &[Spawned]) -> std::collections::HashSet<i32> {
    spawned.iter().filter(|piece| {
        let [x, y, _] = piece.placement.location;
        let tile = killer_assets::tiles::tile_name(x, y);
        views.iter().any(|view| view.name == tile)
    }).filter_map(|piece| piece.vehicle).collect()
}

/// A deck this far below somebody who falls catches them.
const DECK_BELOW: f32 = 200.0;

/// Server and client floors differ by less than this, except where the client lost the floor.
pub const LOST_HEIGHT: f32 = 150.0;
const RECOVER_ABOVE: f32 = 60.0;

/// The height at which a pawn far above or below the server's `server` stands again, or `None` when it is close enough
/// or there is no solid floor near that height to stand on. `floor` gives the first floor between two points.
pub fn recovered_height(position: Vec3, collision_height: f32, server: Vec3, floor: impl FnOnce(Vec3, Vec3) -> Option<f32>) -> Option<f32> {
    // The pawn may be behind the server, further down or up the same slope.
    let allowed = LOST_HEIGHT + killer_world::movement::planar_distance(position, server);
    if (position.z - server.z).abs() <= allowed {
        return None;
    }
    let stands = floor(position.with_z(server.z + RECOVER_ABOVE), position.with_z(server.z - allowed))? + collision_height + crate::ground::FLOOR_HOVER;
    ((stands - server.z).abs() < (position.z - server.z).abs()).then_some(stands)
}

fn packet_coords(v: Vec3) -> [i32; 3] {
    [v.x.round() as i32, v.y.round() as i32, v.z.round() as i32]
}

pub fn controller_commands(world: &mut killer_world::World, calls: &[(i32, ControllerCall)]) -> (Vec<killer_world::NetCommand>, bool) {
    use killer_world::NetCommand;
    let mut commands = Vec::new();
    let mut stopped = false;
    for &(object_id, call) in calls {
        let Some(me) = world.me.as_mut().filter(|me| me.object_id == object_id) else { continue };
        let heading = me.heading;
        let on_vehicle = me.vehicle.is_some();
        let base = me.vehicle.and_then(|id| world.vehicles.get(&id).map(|vehicle| (id, *vehicle)));
        match call {
            ControllerCall::CannotMoveAnymore { location, from_hit_wall } => match base {
                Some((vehicle_id, vehicle)) => commands.push(NetCommand::CannotMoveAnymoreInVehicle {
                    vehicle_id,
                    position: packet_coords(vehicle.local(location)),
                    heading,
                }),
                None if !from_hit_wall => commands.push(NetCommand::CannotMoveAnymore { position: packet_coords(location), heading }),
                None => {}
            },
            ControllerCall::NotifyJumpApex => {}
            ControllerCall::Stop { location } => {
                killer_world::movement::stop(me);
                stopped = true;
                match (on_vehicle, base) {
                    (false, _) => commands.push(NetCommand::Validate { position: packet_coords(location), heading }),
                    (true, Some((vehicle_id, vehicle))) => commands.push(NetCommand::ValidateInVehicle {
                        vehicle_id,
                        position: packet_coords(vehicle.local(location)),
                        heading,
                    }),
                    (true, None) => {}
                }
            }
        }
    }
    (commands, stopped)
}

pub const MAX_PLANAR_SPEED: f32 = 2000.0;

pub struct WalkPhysics {
    root: std::path::PathBuf,
    client: Option<Client>,
    resources: Resources,
    state: WalkState,
    disabled: bool,
    warned: std::collections::HashSet<String>,
}

impl WalkPhysics {
    pub fn new(root: std::path::PathBuf) -> Self {
        Self { root, client: None, resources: Resources::default(), state: WalkState::default(), disabled: false, warned: Default::default() }
    }

    fn open(&mut self) {
        if self.client.is_none() && !self.disabled {
            match Client::open(&self.root) {
                Ok(client) => self.client = Some(client),
                Err(error) => {
                    log::warn!("física de andar desligada: {error}");
                    self.disabled = true;
                }
            }
        }
    }

    /// Also before anybody took a step.
    pub fn solid_floor(&mut self, views: &[View], position: Vec3, extent: Vec3, top: f32, bottom: f32) -> Option<SolidFloor> {
        self.open();
        solid_floor(self.client.as_mut()?, &mut self.resources, views, position, extent, top, bottom)
    }

    pub fn stood(&mut self, object_id: i32, stood: Stood, own: bool) {
        self.state.stood(object_id, stood, own);
    }

    pub fn absorb(&mut self, resources: Resources) {
        self.resources.absorb(resources);
    }

    pub fn camera_hit(&mut self, views: &[View], spawned: &[Spawned], from: Vec3, to: Vec3, extent: f32) -> Option<Option<crate::trace::Hit>> {
        if self.disabled {
            return None;
        }
        let client = self.client.as_mut()?;
        match camera_hit(client, &mut self.resources, views, spawned, from, to, extent) {
            Ok(hit) => Some(hit),
            Err(error) => {
                if self.warned.insert(error.clone()) {
                    log::warn!("colisão da câmera: {error}");
                }
                None
            }
        }
    }

    pub fn music_zone(&mut self, views: &[View], point: Vec3) -> Option<killer_assets::collision::world::MusicZone> {
        if self.disabled {
            return None;
        }
        let client = self.client.as_mut()?;
        match killer_assets::collision::world::music_volume_at(client, &mut self.resources, views, point) {
            Ok(zone) => zone,
            Err(error) => {
                if self.warned.insert(error.clone()) {
                    log::warn!("zona de música: {error}");
                }
                None
            }
        }
    }

    pub fn veil_at(&mut self, views: &[View], point: Vec3) -> Option<[u8; 4]> {
        if self.disabled {
            return None;
        }
        let client = self.client.as_mut()?;
        match killer_assets::collision::world::physics_volume_at(client, &mut self.resources, views, point) {
            Ok(props) => props.veil,
            Err(error) => {
                if self.warned.insert(error.clone()) {
                    log::warn!("véu do volume: {error}");
                }
                None
            }
        }
    }

    pub fn forget(&mut self, object_id: i32) {
        self.state.forget(object_id);
    }

    pub fn floor(&mut self, views: &[View], spawned: &[Spawned], from: Vec3, to: Vec3) -> Result<Option<crate::ferries::Floor>, String> {
        let Some(client) = self.client.as_mut().filter(|_| !self.disabled) else { return Err("sem física".into()) };
        floor_between(client, &mut self.resources, views, spawned, from, to)
    }

    pub fn foot_volumes(&self) -> &std::collections::HashMap<i32, FootVolume> {
        &self.state.foot
    }

    pub fn swim_ticks(&self) -> &std::collections::HashMap<i32, f32> {
        &self.state.swim
    }

    pub fn is_swimming(&self, object_id: i32) -> bool {
        self.state.is_swimming(object_id)
    }

    #[cfg(test)]
    pub fn mark_swimming(&mut self, object_id: i32) {
        self.state.mark_swimming(object_id);
    }

    pub fn snapshot(&self, world: &killer_world::World) -> Vec<(i32, Vec3)> {
        self.state.snapshot(world)
    }

    pub fn sort_out_groundless(&mut self, world: &mut killer_world::World, before: &mut Vec<(i32, Vec3)>, covered: impl Fn(Vec3) -> bool) -> Vec<i32> {
        self.state.sort_out_groundless(world, before, covered)
    }

    pub fn take_calls(&mut self) -> Vec<(i32, ControllerCall)> {
        std::mem::take(&mut self.state.calls)
    }

    pub fn apply(&mut self, world: &mut killer_world::World, before: &[(i32, Vec3)], views: &[View], spawned: &[Spawned], dt: f32, options: &killer_assets::options::ClientOptions) -> Vec<i32> {
        let handled = Vec::new();
        self.state.retain_present(world);
        if self.disabled || before.is_empty() || views.is_empty() || dt <= 0.0 {
            return handled;
        }
        self.open();
        let Some(client) = self.client.as_mut() else { return handled };
        let started = killer_platform::time::Instant::now();
        let (handled, error) = walk_entities(client, &mut self.resources, &mut self.state, world, Frame { before, views, spawned, dt, options });
        if started.elapsed().as_millis() > 100 {
            log::warn!("física de andar levou {:?} com {} tile(s): {}", started.elapsed(), views.len(), views.iter().map(|view| view.name.as_str()).collect::<Vec<_>>().join(","));
        }
        if let Some(error) = error
            && self.warned.insert(error.clone())
        {
            log::warn!("física de andar: {error}");
        }
        handled
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FootVolume {
    pub grass: bool,
    pub water: bool,
    pub step: bool,
    pub step_sound_id: i32,
}

#[derive(Default)]
pub struct WalkState {
    falling: std::collections::HashMap<i32, Vec3>,
    pub foot: std::collections::HashMap<i32, FootVolume>,
    pub swim: std::collections::HashMap<i32, f32>,
    grounded: std::collections::HashSet<i32>,
    /// Who stands on something steep because the server says so. They stay until they walk.
    steep: std::collections::HashSet<i32>,
    swimming: std::collections::HashSet<i32>,
    surfaced: std::collections::HashSet<i32>,
    pub calls: Vec<(i32, ControllerCall)>,
    decks: std::collections::HashSet<i32>,
    rand: Option<crate::world_sound::CrtRand>,
    grass: Option<(std::sync::Weak<ue2_level::Level>, bool, killer_assets::scene::deco::GrassField)>,
    /// What the grass of a new tile still waits for.
    grass_files: Option<killer_platform::deferred_io::Ticket>,
}

impl WalkState {
    /// Takes the plants of a level that somebody has read already.
    #[cfg(target_arch = "wasm32")]
    pub fn know_grass(&mut self, level: &Arc<ue2_level::Level>, options: &killer_assets::options::ClientOptions, field: killer_assets::scene::deco::GrassField) {
        self.grass = Some((Arc::downgrade(level), options.render_deco, field));
    }

    pub fn forget(&mut self, object_id: i32) {
        self.falling.remove(&object_id);
        self.grounded.remove(&object_id);
        self.steep.remove(&object_id);
        self.swimming.remove(&object_id);
        self.surfaced.remove(&object_id);
    }

    pub fn retain_present(&mut self, world: &killer_world::World) {
        let present = |id: &i32| world.entities.contains_key(id) || world.me.as_ref().is_some_and(|me| me.object_id == *id);
        self.falling.retain(|id, _| present(id));
        self.foot.retain(|id, _| present(id));
        self.swim.retain(|id, _| present(id));
        self.grounded.retain(|id| present(id));
        self.steep.retain(|id| present(id));
        self.swimming.retain(|id| present(id));
        self.surfaced.retain(|id| present(id));
    }

    /// Where the server has just put somebody. The player's own character is left to the physics, as in the game: the server
    /// follows it, and not the other way round.
    pub fn stood(&mut self, object_id: i32, stood: Stood, own: bool) {
        if stood == Stood::Steep && !own { self.steep.insert(object_id); } else { self.steep.remove(&object_id); }
        if stood == Stood::Afloat { self.grounded.remove(&object_id); }
    }

    #[cfg(test)]
    pub fn is_grounded(&self, object_id: i32) -> bool {
        self.grounded.contains(&object_id)
    }

    #[cfg(test)]
    pub fn is_falling(&self, object_id: i32) -> bool {
        self.falling.contains_key(&object_id)
    }

    pub fn is_swimming(&self, object_id: i32) -> bool {
        self.swimming.contains(&object_id)
    }

    #[cfg(test)]
    pub fn mark_swimming(&mut self, object_id: i32) {
        self.swimming.insert(object_id);
    }

    /// Between a frame's step and its physics: takes whoever has no ground out of `before`, so that they don't fall. Gives those
    /// who have some now. They are to be put onto it, and walk from there in the next frame.
    pub fn sort_out_groundless(&mut self, world: &mut killer_world::World, before: &mut Vec<(i32, Vec3)>, covered: impl Fn(Vec3) -> bool) -> Vec<i32> {
        let landing = world.people_with_new_ground(covered);
        for id in world.groundless.iter().chain(&landing) {
            // A swimmer goes on swimming.
            self.falling.remove(id);
            self.grounded.remove(id);
            self.steep.remove(id);
        }
        let left_out: std::collections::HashSet<i32> = world.groundless.iter().chain(&landing).copied().collect();
        before.retain(|(id, _)| !left_out.contains(id));
        landing
    }

    /// Everybody who may move or fall in this frame, also whoever a pending correction may start to move. Passengers only when their deck is known.
    pub fn snapshot(&self, world: &killer_world::World) -> Vec<(i32, Vec3)> {
        world.me.iter().chain(world.entities.values().filter(|entity| entity.vehicle.is_none_or(|id| self.decks.contains(&id))).filter(|entity| entity.dest.is_some() || entity.rest.is_some() || !self.grounded.contains(&entity.object_id) || self.swimming.contains(&entity.object_id))).map(|entity| (entity.object_id, entity.position)).collect()
    }
}

/// Share of a frame's step below which a swimmer is stalled; a fixed length could exceed the whole step.
pub const SWIM_STALLED: f32 = 0.25;

fn swim_move_over(entity: &killer_world::Entity, walker: &killer_world::walk::Walker, from: Vec3, dt: f32) -> bool {
    let Some(dest) = entity.dest else { return false };
    if (dest - walker.location).length() <= entity.collision_radius.min(killer_world::movement::REACHED_RADIUS_CAP) {
        return true;
    }
    if !walker.head_in_water {
        return false;
    }
    (walker.location - from).length() < SWIM_STALLED * walker.move_speed * dt
}

pub const HEAD_OFFSET: f32 = 13.0;
pub const STEP_SOUND_ID_MAX: i32 = 1000;
pub const LANDING_RAND_SEED: u32 = 0x2545_f491;

pub fn step_sound_entry(musicinfo: &std::collections::HashMap<u32, Vec<String>>, step_sound_id: i32) -> Option<&[String]> {
    if !(1..=STEP_SOUND_ID_MAX).contains(&step_sound_id) {
        return None;
    }
    musicinfo.get(&step_sound_id.unsigned_abs()).map(Vec::as_slice).filter(|names| !names.is_empty())
}

pub fn step_sound_name(names: Option<&[String]>, mut rand: impl FnMut() -> i32) -> Option<&String> {
    let names = names?;
    let count = i32::try_from(names.len()).ok()?;
    names.get(usize::try_from(rand().rem_euclid(count)).ok()?)
}

fn volume_of(props: &killer_assets::collision::resources::PhysicsProps) -> killer_world::walk::Volume {
    killer_world::walk::Volume {
        gravity: Vec3::from(props.gravity),
        zone_velocity: Vec3::from(props.zone_velocity),
        terminal_velocity: props.terminal_velocity,
        ground_friction: props.ground_friction,
        fluid_friction: props.fluid_friction,
        water: props.l2_water,
    }
}

pub struct Frame<'a> {
    pub before: &'a [(i32, Vec3)],
    pub views: &'a [View],
    pub spawned: &'a [Spawned],
    pub dt: f32,
    pub options: &'a killer_assets::options::ClientOptions,
}

pub fn walk_entities(client: &mut Client, resources: &mut Resources, state: &mut WalkState, world: &mut killer_world::World, frame: Frame<'_>) -> (Vec<i32>, Option<String>) {
    let Frame { before, views, spawned, dt, options } = frame;
    use killer_world::walk::{AI_CONTROLLER_MIN_HIT_WALL, CONTROLLER_MIN_HIT_WALL, Controller, Landing, Outcome, Walker, enter_swimming, floor_probe, phys_falling, phys_swimming, phys_walking, process_landed, safe_normal};
    let mut handled = Vec::new();
    state.swim.clear();
    state.calls.clear();
    let world_me = world.me.as_ref().map(|me| me.object_id);
    let safe_direction = safe_normal;
    state.decks = decks(views, spawned);
    let mut sweep = WorldSweep::new(client, resources, views);
    sweep.spawned.extend_from_slice(spawned);
    let started: std::collections::HashMap<i32, Vec3> = before.iter().copied().collect();
    let mut bodies: std::collections::HashMap<i32, Target> = world
        .me
        .iter()
        .chain(world.entities.values())
        .filter(|entity| !entity.dead && entity.collision_radius > 0.0 && entity.collision_height > 0.0)
        .map(|entity| {
            let position = started.get(&entity.object_id).copied().unwrap_or(entity.position);
            (entity.object_id, Target { object_id: entity.object_id, spawned: entity.spawned, position, radius: entity.collision_radius, height: entity.collision_height })
        })
        .collect();
    let mut previous: Option<i32> = None;
    for &(object_id, from) in before {
        if let Some(done) = previous.replace(object_id) {
            let moved = if world_me == Some(done) { world.me.as_ref() } else { world.entities.get(&done) };
            if let (Some(entity), Some(body)) = (moved, bodies.get_mut(&done)) {
                body.position = entity.position;
            }
        }
        let found = if world_me == Some(object_id) { world.me.as_mut() } else { world.entities.get_mut(&object_id) };
        let Some(entity) = found else { continue };
        if entity.vehicle.is_some_and(|id| !state.decks.contains(&id)) {
            // carried along, with nothing to stand on yet
            state.forget(object_id);
            entity.swimming = false;
            continue;
        }
        if entity.collision_radius <= 0.0 || entity.collision_height <= 0.0 {
            continue;
        }
        let velocity = (entity.position - from).with_z(0.0) / dt;
        // whoever was put somewhere has not walked there
        if velocity.length() > MAX_PLANAR_SPEED || entity.rest.is_some_and(|rest| rest.put) {
            state.grounded.remove(&object_id);
            state.falling.remove(&object_id);
            continue;
        }
        sweep.current = object_id;
        sweep.targets.clear();
        if killer_world::walk::pawn_blocks_mover(killer_world::walk::LINEAGE_PAWN_CAN_IGNORE_COLLISION, killer_world::walk::LINEAGE_PAWN_CAN_BE_IGNORED_COLLISION) {
            sweep.targets.extend(bodies.iter().filter(|(id, _)| **id != object_id).map(|(_, target)| *target));
        }
        let mut walker = Walker::new(from, entity.collision_radius, entity.collision_height);
        walker.on_world = state.grounded.contains(&object_id);
        walker.velocity = velocity;
        walker.acceleration = velocity;
        let around = match (
            physics_volume_at(sweep.client, sweep.resources, views, from),
            physics_volume_at(sweep.client, sweep.resources, views, from + Vec3::Z * HEAD_OFFSET),
            physics_volume_at(sweep.client, sweep.resources, views, from - Vec3::Z * entity.collision_height),
        ) {
            (Ok(body), Ok(head), Ok(foot)) => Some((body, head, foot)),
            (Err(error), ..) | (_, Err(error), _) | (.., Err(error)) => {
                sweep.error.get_or_insert(error);
                None
            }
        };
        let Some((body, head, foot)) = around else { continue };
        if state.steep.contains(&object_id) {
            if entity.dest.is_none() && entity.rest.is_none() && !body.l2_water && !head.l2_water {
                entity.position = from;
                continue;
            }
            state.steep.remove(&object_id);
        }
        walker.volume = volume_of(&body);
        walker.head_in_water = head.l2_water;
        let mut grass = false;
        if world_me == Some(object_id) && let Some(view) = views.first() {
            let mut fresh = state.grass.as_ref().is_some_and(|(level, deco, _)| *deco == options.render_deco && level.upgrade().is_some_and(|level| Arc::ptr_eq(&level, &view.level)));
            // Until its files are there the steps sound as they do without grass.
            if !fresh && state.grass_files.as_ref().is_none_or(killer_platform::deferred_io::ready) {
                match sweep.client.attempt(|client| killer_assets::scene::decoration_points(client, &view.level, options)) {
                    Ok(field) => {
                        (state.grass, state.grass_files) = (Some((Arc::downgrade(&view.level), options.render_deco, field)), None);
                        fresh = true;
                    }
                    Err(missing) => {
                        state.grass_files = Some(missing);
                        killer_platform::deferred_io::dispatch();
                    }
                }
            }
            grass = fresh && state.grass.as_ref().is_some_and(|(_, _, field)| field.count_within(from.x, from.y, killer_assets::scene::deco::GrassField::RADIUS) > 1);
        }
        state.foot.insert(object_id, FootVolume { grass, water: foot.l2_water, step: foot.l2_step, step_sound_id: foot.step_sound_id });
        let mut remaining = dt;
        walker.human = world_me == Some(object_id);
        walker.controller = if walker.human { Controller::Player } else { Controller::Ai };
        walker.my_controller = walker.human;
        walker.moving = entity.dest.is_some();
        walker.min_hit_wall = if walker.human { CONTROLLER_MIN_HIT_WALL } else { AI_CONTROLLER_MIN_HIT_WALL };
        walker.move_speed = entity.speed();
        walker.destination = entity.dest;
        walker.acceleration = entity.dest.map_or(Vec3::ZERO, |dest| safe_direction(dest - from));
        let mut swimming = state.swimming.contains(&object_id);
        // As in the engine, a swimmer with its head out of the water alternates swim and fall steps, staying a swimmer.
        let surfaced = swimming && state.surfaced.remove(&object_id);
        if surfaced {
            swimming = false;
            state.swim.insert(object_id, dt);
        }
        if swimming {
            walker.velocity = state.falling.get(&object_id).copied().unwrap_or(Vec3::ZERO);
            entity.swimming = true;
            state.swim.insert(object_id, dt);
            match phys_swimming(&mut sweep, &mut walker, dt) {
                Outcome::Surfaced { .. } => {
                    entity.on_water_floor = walker.on_water_floor;
                    state.surfaced.insert(object_id);
                    state.falling.insert(object_id, walker.velocity);
                    entity.position = walker.location;
                    handled.push(object_id);
                    continue;
                }
                _ => {
                    entity.on_water_floor = walker.on_water_floor;
                    state.falling.insert(object_id, walker.velocity);
                    if swim_move_over(entity, &walker, from, dt) {
                        entity.dest = None;
                        if let Some(heading) = entity.stop_heading.take() {
                            entity.set_heading(heading);
                        }
                    }
                    entity.position = walker.location;
                    handled.push(object_id);
                    continue;
                }
            }
        }
        if !swimming && (surfaced || !state.grounded.contains(&object_id)) {
            let fall_velocity = state.falling.get(&object_id).copied().unwrap_or(Vec3::ZERO);
            walker.velocity = fall_velocity;
            let old_velocity = walker.velocity;
            match phys_falling(&mut sweep, &mut walker, dt, 0) {
                Outcome::Landed { remaining: left, .. } => {
                    state.swimming.remove(&object_id);
                    entity.swimming = false;
                    entity.on_water_floor = false;
                    let landing = {
                        let generator = state.rand.get_or_insert(crate::world_sound::CrtRand::seeded(LANDING_RAND_SEED));
                        let mut frand = || generator.fraction();
                        process_landed(&mut sweep, &mut walker, !entity.dead, &mut frand)
                    };
                    match landing {
                        Landing::Respotted => {
                            state.falling.insert(object_id, walker.velocity);
                            entity.position = walker.location;
                            handled.push(object_id);
                            continue;
                        }
                        Landing::Stopped => {
                            state.falling.remove(&object_id);
                            state.grounded.insert(object_id);
                            entity.position = walker.location;
                            handled.push(object_id);
                            continue;
                        }
                        Landing::Landed => {}
                    }
                    state.falling.remove(&object_id);
                    state.grounded.insert(object_id);
                    walker.on_world = true;
                    remaining = left;
                    walker.velocity = velocity;
                }
                Outcome::Swimming { remaining: left } => {
                    // Whoever fell in from above is at the surface already. This would lift them to where the frame began.
                    if body.l2_water {
                        enter_swimming(&mut sweep, &mut walker, from, old_velocity, dt, left, 0);
                    }
                    state.swimming.insert(object_id);
                    entity.swimming = true;
                    entity.on_water_floor = false;
                    state.falling.insert(object_id, walker.velocity);
                    entity.position = walker.location;
                    handled.push(object_id);
                    continue;
                }
                _ => {
                    state.swimming.remove(&object_id);
                    entity.swimming = false;
                    entity.on_water_floor = false;
                    state.falling.insert(object_id, walker.velocity);
                    entity.position = walker.location;
                    handled.push(object_id);
                    continue;
                }
            }
        }
        match phys_walking(&mut sweep, &mut walker, remaining) {
            Outcome::Walking | Outcome::Halted => {
                entity.position = walker.location;
                entity.blocked = walker.location.truncate() == from.truncate();
                handled.push(object_id);
            }
            Outcome::Swimming { remaining: left } => {
                let old_velocity = velocity;
                if matches!(enter_swimming(&mut sweep, &mut walker, from, old_velocity, dt, left, 0), Outcome::Swimming { .. }) {
                    state.swimming.insert(object_id);
                    entity.swimming = true;
                    entity.on_water_floor = false;
                    state.grounded.remove(&object_id);
                    state.falling.insert(object_id, walker.velocity);
                }
                entity.position = walker.location;
                handled.push(object_id);
            }
            Outcome::Blocked => {
                entity.blocked = walker.location.truncate() == from.truncate();
                let mut start = Walker::new(from, entity.collision_radius, entity.collision_height);
                start.on_world = true;
                if floor_probe(&mut sweep, &start).time >= 1.0 {
                    state.grounded.remove(&object_id);
                }
                entity.position = walker.location;
                handled.push(object_id);
            }
            Outcome::Falling { .. } => {
                state.grounded.remove(&object_id);
                state.falling.insert(object_id, walker.velocity);
                entity.position = walker.location;
                handled.push(object_id);
            }
            Outcome::Landed { .. } | Outcome::Surfaced { .. } => {}
        }
    }
    for &(object_id, from) in before {
        if !state.falling.contains_key(&object_id) {
            continue;
        }
        let mine = world_me == Some(object_id);
        let found = if mine { world.me.as_ref() } else { world.entities.get(&object_id) };
        let Some((vehicle_id, height)) = found.and_then(|entity| Some((entity.vehicle?, entity.collision_height))) else { continue };
        // From a ship that lies still I may step ashore, or fall into the water.
        if mine && world.vehicles.get(&vehicle_id).is_none_or(|vehicle| vehicle.dest.is_none()) {
            continue;
        }
        let deck = floor_between(sweep.client, sweep.resources, views, spawned, from, from - Vec3::Z * (height + DECK_BELOW)).ok().flatten();
        if deck.is_some_and(|floor| floor.vehicle == Some(vehicle_id)) {
            continue;
        }
        let entity = if mine { world.me.as_mut() } else { world.entities.get_mut(&object_id) };
        if let Some(entity) = entity {
            entity.position = from;
            entity.swimming = false;
            entity.on_water_floor = false;
            killer_world::movement::stop(entity);
        }
        state.forget(object_id);
        state.grounded.insert(object_id);
    }
    state.calls.append(&mut sweep.calls);
    (handled, sweep.error.take())
}

#[cfg(test)]
mod tests {
    /// Between a tile's last height sample and the next tile the ground was drawn but not solid: whoever stood there or
    /// crossed it fell to whatever lay below.
    #[test]
    #[ignore]
    fn the_ground_is_solid_across_the_edge_between_two_tiles() {
        let root = std::path::PathBuf::from(std::env::var_os("KILLER_CLIENT_DIR").expect("KILLER_CLIENT_DIR"));
        let mut client = Client::open(&root).unwrap();
        let options = killer_assets::options::ClientOptions::load(&mut client).unwrap();
        let mut load = |name: &str| {
            let level = client.load_level(name).unwrap().level;
            let ground = crate::ground::GroundGrid::build(&killer_assets::scene::build_scene_with(&mut client, &level, &options, Default::default()));
            (View { name: name.into(), level: Arc::new(level), poses: Default::default() }, ground)
        };
        let ((north, mut north_ground), (south, south_ground)) = (load("22_18"), load("22_19"));
        let zones = killer_assets::scene::zone_lighting(&north.level);
        let stitched = killer_assets::scene::Neighbours { top: Some(&south.level), ..Default::default() };
        north_ground.reseam(&killer_assets::scene::terrain_draws(&mut client, &north.level, &zones, stitched));
        let edge = 32768.0;
        let mut resources = Resources::default();
        let mut crossed = 0;
        // Oren's northern fields. `alone`: the tile to the south has not arrived yet.
        for (alone, x) in [false, true].into_iter().flat_map(|alone| (0..40).map(move |i| (alone, 82000.0 + i as f32 * 100.0))) {
            let mut views = vec![View { name: north.name.clone(), level: north.level.clone(), poses: Default::default() }];
            if !alone {
                views.push(View { name: south.name.clone(), level: south.level.clone(), poses: Default::default() });
            }
            let start = Vec3::new(x, edge - 500.0, -3200.0);
            let mut me = crate::characters::demo_entity(1, killer_world::EntityKind::Npc { npc_id: 1, rhand: 0, chest: 0, lhand: 0, attackable: false }, start, 0, 22.8);
            me.collision_radius = 7.5;
            assert!(north_ground.place(&mut me));
            me.dest = Some(start.with_y(if alone { edge - 20.0 } else { edge + 300.0 }));
            let mut world = killer_world::World { spectating: true, me: Some(me), ..Default::default() };
            let mut state = WalkState::default();
            for _ in 0..300 {
                let before = state.snapshot(&world);
                world.tick(1.0 / 30.0);
                let at = world.me.as_ref().unwrap().position;
                if let Some(current) = views.iter().position(|view| view.name == killer_assets::tiles::tile_name(at.x, at.y)) {
                    views.swap(0, current);
                }
                let (_, error) = walk_entities(&mut client, &mut resources, &mut state, &mut world, Frame { before: &before, views: &views, spawned: &[], dt: 1.0 / 30.0, options: &options });
                assert_eq!(error, None);
                let at = world.me.as_ref().unwrap().position;
                let ground = if at.y < edge { &north_ground } else { &south_ground };
                let floor = ground.ground_at(at.x, at.y, at.z + 2000.0, at.z - 100.0);
                // Without the next tile the drawn strip is the stitched one and the solid one is not, so allow a slope there.
                let allowed = if alone { 90.0 } else { 45.0 };
                assert!(floor.is_none_or(|floor| at.z - 22.8 > floor - allowed), "under the ground at {at:?}, drawn at {floor:?}, alone {alone}");
            }
            crossed += usize::from(world.me.unwrap().position.y > edge);
        }
        assert!(crossed >= 30, "{crossed} of 40 crossed the edge");
    }

    const BODY: Vec3 = Vec3::new(9.0, 9.0, 23.0);

    /// Boxes, each with its lowest and highest corner. Like the game's trace: a body that starts in one is stopped at once.
    fn boxes(solids: &[(Vec3, Vec3)]) -> impl Fn(TraceQuery) -> Option<Stop> + '_ {
        move |query| {
            let (start, end, size) = (query.start, query.end, query.extent);
            let beside = |(lo, hi): &&(Vec3, Vec3)| (start + size).truncate().cmpgt(lo.truncate()).all() && (start - size).truncate().cmplt(hi.truncate()).all();
            solids.iter().filter(beside).filter_map(|(lo, hi)| {
                let inside = start.z - size.z < hi.z && start.z + size.z > lo.z;
                let landed = start.z - size.z >= hi.z && end.z - size.z <= hi.z;
                (inside || landed).then_some(Stop { z: if inside { start.z } else { hi.z + size.z }, normal_z: if inside { 0.0 } else { 1.0 }, terrain: false, inside })
            }).max_by(|a, b| a.z.total_cmp(&b.z))
        }
    }

    #[test]
    fn a_wall_beside_a_drop_is_no_floor() {
        let wall = (Vec3::new(5.0, -500.0, -900.0), Vec3::new(50.0, 500.0, 900.0));
        let ground = (Vec3::new(-500.0, -500.0, -650.0), Vec3::new(500.0, 500.0, -600.0));
        assert_eq!(first_floor(Vec3::ZERO, BODY, 23.0, -400.0, boxes(&[wall, ground])), None);
        assert_eq!(first_floor(Vec3::ZERO, BODY, 23.0, -900.0, boxes(&[wall, ground])).map(|floor| floor.z.round()), Some(-600.0));
        // Also when the wall only comes in the way further down.
        let slanted = |query: TraceQuery| Some(Stop { z: if query.extent == BODY { -100.0 } else { -599.9 }, normal_z: if query.extent == BODY { 0.02 } else { 1.0 }, terrain: false, inside: false });
        assert_eq!(first_floor(Vec3::ZERO, BODY, 23.0, -900.0, slanted).map(|floor| floor.z.round()), Some(-600.0));
    }

    #[test]
    fn a_swimmer_under_an_overhang_stays_in_the_water() {
        let overhang = (Vec3::new(-500.0, -500.0, 40.0), Vec3::new(500.0, 500.0, 300.0));
        let mut swimmer = crate::characters::demo_entity(1, killer_world::EntityKind::Npc { npc_id: 1, rhand: 0, chest: 0, lhand: 0, attackable: false }, Vec3::ZERO, 0, 23.0);
        let before = swimmer.position;
        let underside = |_: TraceQuery| Some(Stop { z: 63.0, normal_z: -1.0, terrain: false, inside: false });
        for look in [&boxes(&[overhang]) as &dyn Fn(TraceQuery) -> Option<Stop>, &underside] {
            assert_eq!(crate::ground::GroundGrid::default().unbury_with(&mut swimmer, 0.0, |top, bottom| first_floor(before, BODY, top, bottom, look)), Stood::Nowhere);
            assert_eq!(swimmer.position, before);
        }
    }

    #[test]
    fn a_floor_keeps_its_slope() {
        let steep = |terrain, normal_z| first_floor(Vec3::ZERO, BODY, 23.0, -90.0, |_| Some(Stop { z: 0.0, normal_z, terrain, inside: false })).map(|floor| (floor.steep, floor.terrain));
        assert_eq!([steep(true, 0.6), steep(true, 0.8), steep(false, 0.6)], [Some((true, true)), Some((false, true)), Some((true, false))]);
    }

    #[test]
    fn deep_water_hides_the_bed_from_whoever_swims_at_its_surface() {
        let bed = |z| Some(SolidFloor { z, steep: false, terrain: true, water: false });
        let sea = |surface: f32| move |head: f32, bottom: f32| (bottom < surface).then_some(surface.min(head));
        // Heine's canal: the server's height is 40 over the water, and the bed 210 under it.
        let height = |center, floor, surface: f32| over_water(center, 23.0, floor, -870.0, sea(surface)).map(|floor| (floor.z, floor.water));
        assert_eq!(height(40.0, bed(-210.0), 0.0), Some((0.0, true)));
        assert_eq!(height(-10.0, bed(-210.0), 0.0), Some((0.0, true)), "up to the neck");
        assert_eq!(height(40.0, None, 0.0), Some((0.0, true)), "a bed nobody finds");
        assert_eq!(height(-100.0, bed(-900.0), 0.0), Some((-77.0, true)), "far above a deep bed");
        assert_eq!(height(-22.0, bed(-210.0), 0.0), Some((0.0, true)), "the head just over the surface");
        assert_eq!(height(-24.0, bed(-210.0), 0.0), Some((-1.0, true)), "just under it");
        assert_eq!(height(-100.0, bed(-210.0), 0.0), Some((-77.0, true)), "halfway down");
        assert_eq!(height(-150.0, bed(-210.0), 0.0), Some((-127.0, true)), "over the bed");
        assert_eq!(height(-180.0, bed(-210.0), 0.0), Some((-210.0, false)), "a monster on the bed, at the server's height");
        assert_eq!(height(500.0, bed(-210.0), 0.0), Some((0.0, true)), "falling from high above");
        assert_eq!(height(-20.0, bed(-60.0), 0.0), Some((-60.0, false)), "wading");
        assert_eq!(height(40.0, bed(-210.0), -300.0), Some((-210.0, false)), "the water is below the ground");
        assert_eq!(over_water(40.0, 23.0, bed(-210.0), -870.0, |_, _| None), bed(-210.0));
    }

    /// Where the bot of Nikamura/l2c6-cn#366 fished, seen standing on the bed of the canal.
    #[test]
    #[ignore = "needs the Interlude client: swims in its canal of Heine"]
    fn a_bot_on_the_canal_of_heine_floats_and_does_not_sink_to_the_bed() {
        let root = std::path::PathBuf::from(std::env::var_os("KILLER_INTERLUDE_DIR").expect("KILLER_INTERLUDE_DIR"));
        let mut client = Client::open(&root).unwrap();
        let options = killer_assets::options::ClientOptions::load(&mut client).unwrap();
        let level = client.load_level("23_24").unwrap().level;
        let ground = crate::ground::GroundGrid::build(&killer_assets::scene::build_scene_with(&mut client, &level, &options, Default::default()));
        let views = [View { name: "23_24".into(), level: Arc::new(level), poses: Default::default() }];
        let mut resources = Resources::default();
        let surface = -3780.0;
        let spot = Vec3::new(106900.0, 217656.0, surface);
        let bed = ground.ground_at(spot.x, spot.y, surface, surface - 400.0).unwrap();
        assert!(bed < surface - 100.0, "the canal is deep there");
        let on_bed = bed + BODY.z + crate::ground::FLOOR_HOVER;
        // The server's height, how they stand after the first packet and where they may be from then on.
        for (server, first, highest, lowest) in [
            (surface + 40.0, Stood::Afloat, surface + BODY.z, surface - 2.0 * BODY.z),
            (surface - BODY.z - 1.0, Stood::Afloat, surface + BODY.z, surface - 3.0 * BODY.z),
            ((surface + bed) / 2.0, Stood::Afloat, (surface + bed) / 2.0 + 5.0, (surface + bed) / 2.0 - 5.0),
            (on_bed + 5.0, Stood::Ground, on_bed + 10.0, on_bed - 5.0),
        ] {
            let server = spot.with_z(server);
            let mut bot = crate::characters::demo_entity(1, killer_world::EntityKind::Npc { npc_id: 1, rhand: 0, chest: 0, lhand: 0, attackable: false }, server, 0, BODY.z);
            bot.collision_radius = BODY.x;
            let (mut world, mut state) = (killer_world::World { me: Some(bot), ..Default::default() }, WalkState::default());
            for round in 0..3 {
                // The server repeats its height from time to time.
                let me = world.me.as_mut().unwrap();
                me.position = server;
                let body = me.body();
                let solid = |top, bottom| solid_floor(&mut client, &mut resources, &views, server, body, top, bottom);
                let stood = match (round, state.is_swimming(1)) {
                    (0, _) => ground.place_with(me, solid),
                    (_, true) => ground.unbury_with(me, 0.0, solid),
                    (_, false) => ground.settle_with(me, 0.0, solid),
                };
                if round == 0 { assert_eq!(stood, first, "placed at {server}"); }
                state.stood(1, stood, false);
                for frame in 0..200 {
                    let before = state.snapshot(&world);
                    world.tick(1.0 / 60.0);
                    let (_, error) = walk_entities(&mut client, &mut resources, &mut state, &mut world, Frame { before: &before, views: &views, spawned: &[], dt: 1.0 / 60.0, options: &options });
                    assert_eq!(error, None);
                    let z = world.me.as_ref().unwrap().position.z;
                    assert!(z > lowest, "from {server} down to {z} in frame {frame}");
                }
                let z = world.me.as_ref().unwrap().position.z;
                assert!(state.is_swimming(1) && z < highest, "from {server} at {z}");
            }
        }
        // From high above they fall into it, and aren't put there.
        let server = spot.with_z(surface + 500.0);
        let mut bot = crate::characters::demo_entity(1, killer_world::EntityKind::Npc { npc_id: 1, rhand: 0, chest: 0, lhand: 0, attackable: false }, server, 0, BODY.z);
        bot.collision_radius = BODY.x;
        let stood = ground.place_with(&mut bot, |top, bottom| solid_floor(&mut client, &mut resources, &views, server, BODY, top, bottom));
        assert_eq!((stood, bot.position), (Stood::Afloat, server));
        let (mut world, mut state) = (killer_world::World { me: Some(bot), ..Default::default() }, WalkState::default());
        state.stood(1, stood, false);
        let mut heights = vec![server.z];
        for _ in 0..300 {
            let before = state.snapshot(&world);
            world.tick(1.0 / 60.0);
            walk_entities(&mut client, &mut resources, &mut state, &mut world, Frame { before: &before, views: &views, spawned: &[], dt: 1.0 / 60.0, options: &options });
            heights.push(world.me.as_ref().unwrap().position.z);
        }
        assert!(heights.windows(2).all(|pair| pair[0] - pair[1] < 60.0), "jumped: {heights:?}");
        assert!(state.is_swimming(1) && heights[300] > bed + 50.0, "ends at {}", heights[300]);
        // Also when a frame is long enough to get from the air to the bed: my own character and somebody else, from several
        // heights, so that they meet the water at different moments of the frame.
        for (own, above) in [true, false].into_iter().flat_map(|own| (300..700).step_by(20).map(move |above| (own, above as f32))) {
            let server = spot.with_z(surface + above);
            let mut bot = crate::characters::demo_entity(1, killer_world::EntityKind::Npc { npc_id: 1, rhand: 0, chest: 0, lhand: 0, attackable: false }, server, 0, BODY.z);
            bot.collision_radius = BODY.x;
            let mut world = killer_world::World::default();
            if own { world.me = Some(bot); } else { world.entities.insert(1, bot); }
            let mut state = WalkState::default();
            let mut swam = false;
            for frame in 0..30 {
                let before = state.snapshot(&world);
                world.tick(0.2);
                let (_, error) = walk_entities(&mut client, &mut resources, &mut state, &mut world, Frame { before: &before, views: &views, spawned: &[], dt: 0.2, options: &options });
                assert_eq!(error, None);
                let z = world.me.as_ref().or(world.entities.get(&1)).unwrap().position.z;
                swam |= state.is_swimming(1);
                assert!(if swam { (z - surface).abs() < 5.0 } else { z > surface - 1.0 }, "own {own}, from {above} above: at {} of the surface in frame {frame}", z - surface);
            }
            assert!(state.is_swimming(1), "own {own}, from {above} above");
        }
    }

    /// The hill in the Forest of the Dead (Nikamura/l2c6-cn#199) is too steep to walk on, but the server lets people fight
    /// there. They were left inside it, fell through and stood on the plane under the map, or under a rock beside it.
    /// They may slide down the hill, but not into it.
    #[test]
    #[ignore = "needs the Interlude client: checks what is in its map of the Forest of the Dead"]
    fn whoever_the_server_puts_on_a_steep_hill_does_not_fall_through_it() {
        let root = std::path::PathBuf::from(std::env::var_os("KILLER_INTERLUDE_DIR").expect("KILLER_INTERLUDE_DIR"));
        let mut client = Client::open(&root).unwrap();
        let options = killer_assets::options::ClientOptions::load(&mut client).unwrap();
        let level = client.load_level("21_16").unwrap().level;
        let ground = crate::ground::GroundGrid::build(&killer_assets::scene::build_scene_with(&mut client, &level, &options, Default::default()));
        let views = [View { name: "21_16".into(), level: Arc::new(level), poses: Default::default() }];
        let mut resources = Resources::default();
        // Floors of the server's geodata: the fight of the issue, other places on the hill, and rocks with ground below them.
        for (x, y, z) in [(53369.0, -39602.0, -2184.0), (51369.0, -40102.0, -2208.0), (51569.0, -40102.0, -2304.0), (52169.0, -40002.0, -1896.0), (52069.0, -40102.0, -2120.0)] {
            let feet = Vec3::new(x, y, z);
            let mut me = crate::characters::demo_entity(1, killer_world::EntityKind::Npc { npc_id: 1, rhand: 0, chest: 0, lhand: 0, attackable: false }, feet, 0, 23.0);
            me.collision_radius = 9.0;
            let body = me.body();
            let stood = ground.place_with(&mut me, |top, bottom| solid_floor(&mut client, &mut resources, &views, feet, body, top, bottom));
            assert_eq!(stood, Stood::Steep);
            assert!((me.position.z - 23.0 - z).abs() < 80.0, "put at {} instead of {feet}", me.position);
            // The player's own character may slide down the hill. Everybody else stays where the server has them.
            for own in [true, false] {
                let (placed, mut world, mut state) = (me.position, killer_world::World { me: Some(me.clone()), ..Default::default() }, WalkState::default());
                state.stood(1, stood, own);
                for _ in 0..90 {
                    let before = state.snapshot(&world);
                    world.tick(1.0 / 30.0);
                    let (_, error) = walk_entities(&mut client, &mut resources, &mut state, &mut world, Frame { before: &before, views: &views, spawned: &[], dt: 1.0 / 30.0, options: &options });
                    assert_eq!(error, None);
                }
                let at = world.me.unwrap().position;
                assert!(own || at == placed, "moved from {placed} to {at}");
                assert!(at.z > -3300.0, "fell from {feet} to {at}");
                let sky = TraceQuery { start: at.with_z(at.z + 3000.0), end: at + Vec3::Z * 60.0, extent: Vec3::splat(0.1), flags: WORLD_FLAGS };
                assert!(trace_spawned(&mut client, &mut resources, &views, sky, &[], &[]).unwrap().is_none(), "under the hill at {at}");
            }
        }
    }

    /// A lift in the Tower of Insolence, somewhere on its way: only the collision knows where it is.
    #[test]
    #[ignore = "needs the Interlude client: rides a lift of its Tower of Insolence"]
    fn a_lift_takes_along_whoever_the_server_puts_on_it() {
        let root = std::path::PathBuf::from(std::env::var_os("KILLER_INTERLUDE_DIR").expect("KILLER_INTERLUDE_DIR"));
        let mut client = Client::open(&root).unwrap();
        let options = killer_assets::options::ClientOptions::load(&mut client).unwrap();
        let level = Arc::new(client.load_level("23_18").unwrap().level);
        let ground = crate::ground::GroundGrid::build(&killer_assets::scene::build_scene_with(&mut client, &level, &options, Default::default()));
        let mut resources = Resources::default();
        let views = |lift: f32| {
            let mut placement = level.actors.iter().find(|actor| actor.name == "Mover1").unwrap().placement;
            placement.location[2] += lift;
            [View { name: "23_18".into(), level: level.clone(), poses: [("Mover1".into(), killer_assets::collision::world::Pose { placement, mesh: None, disabled: false })].into_iter().collect() }]
        };
        let feet = Vec3::new(113252.88, 15914.121, 4594.0);
        assert_eq!(ground.ground_at(feet.x, feet.y, feet.z + 100.0, feet.z - 100.0), None);
        let mut me = crate::characters::demo_entity(1, killer_world::EntityKind::Npc { npc_id: 1, rhand: 0, chest: 0, lhand: 0, attackable: false }, feet, 0, BODY.z);
        me.collision_radius = BODY.x;
        let stood = ground.place_with(&mut me, |top, bottom| solid_floor(&mut client, &mut resources, &views(300.0), feet, BODY, top, bottom));
        assert_eq!(stood, Stood::Ground);
        let (mut world, mut state) = (killer_world::World { me: Some(me), ..Default::default() }, WalkState::default());
        state.stood(1, stood, false);
        for frame in 1..=60 {
            let before = state.snapshot(&world);
            world.tick(1.0 / 30.0);
            let (_, error) = walk_entities(&mut client, &mut resources, &mut state, &mut world, Frame { before: &before, views: &views(300.0 - 2.0 * frame as f32), spawned: &[], dt: 1.0 / 30.0, options: &options });
            assert_eq!(error, None);
        }
        let left = world.me.unwrap().position.z - BODY.z - (feet.z - 120.0);
        assert!((0.0..12.0).contains(&left), "{left} over the lift");
    }

    /// The server says somebody stands on the far side of a wall in Giran. Lying or standing, they are stopped by the wall
    /// and then put there, however little further it is: the wall must not catch them again in the same step.
    #[test]
    #[ignore]
    fn a_correction_collides_and_ends_at_the_real_place_behind_a_wall() {
        let root = std::path::PathBuf::from(std::env::var_os("KILLER_CLIENT_DIR").expect("KILLER_CLIENT_DIR"));
        let mut client = Client::open(&root).unwrap();
        let options = killer_assets::options::ClientOptions::load(&mut client).unwrap();
        let level = client.load_level("22_22").unwrap().level;
        let mut ground = crate::ground::GroundGrid::build(&killer_assets::scene::build_scene_with(&mut client, &level, &options, Default::default()));
        let views = [View { name: "22_22".into(), level: Arc::new(level), poses: Default::default() }];
        let mut resources = Resources::default();
        let extent = Vec3::new(8.0, 8.0, 23.0);
        let (mut near, mut far, mut against) = (0, 0, 0);
        for i in 0..400 {
            let from = Vec3::new(82000.0 + (i % 20) as f32 * 75.0, 147900.0 + (i / 20) as f32 * 75.0, -3440.0);
            let mut someone = crate::characters::demo_entity(2, killer_world::EntityKind::Npc { npc_id: 1, rhand: 0, chest: 0, lhand: 0, attackable: false }, from, 0, 23.0);
            (someone.collision_radius, someone.running, someone.run_speed) = (8.0, true, 120);
            if !ground.place(&mut someone) {
                continue;
            }
            let from = someone.position;
            let off = [55.0, 150.0][i % 2];
            let place = from + Vec3::X * off;
            let wall = trace_spawned(&mut client, &mut resources, &views, TraceQuery { start: from, end: place, extent, flags: WORLD_FLAGS }, &[], &[]).unwrap();
            let free = !killer_assets::collision::world::point_check(&mut client, &mut resources, &views, &[], place, extent).unwrap();
            if wall.is_none_or(|wall| wall.hit.time > 0.6) || !free {
                continue;
            }
            let lying = i % 4 < 2;
            let mut world = killer_world::World::default();
            let mut state = WalkState::default();
            if lying {
                // against the wall and long on the ground: the very first step has to collide
                killer_world::movement::add_move_to(&mut someone, from, place);
            }
            world.entities.insert(2, someone);
            for _ in 0..if lying { 45 } else { 0 } {
                let before = state.snapshot(&world);
                world.tick(1.0 / 30.0);
                walk_entities(&mut client, &mut resources, &mut state, &mut world, Frame { before: &before, views: &views, spawned: &[], dt: 1.0 / 30.0, options: &options });
            }
            let someone = world.entities.get_mut(&2).unwrap();
            let blocked = someone.blocked;
            killer_world::movement::stop(someone);
            someone.fake_dead = lying;
            killer_world::movement::rest_at(someone, place);
            let start = someone.position;
            let touching = blocked && state.is_grounded(2);
            against += usize::from(touching);
            let mut first = true;
            let mut put = false;
            for _ in 0..240 {
                let before = state.snapshot(&world);
                let at = world.entities[&2].position;
                world.tick(1.0 / 30.0);
                put |= world.entities[&2].rest.is_some_and(|rest| rest.put);
                let (_, error) = walk_entities(&mut client, &mut resources, &mut state, &mut world, Frame { before: &before, views: &views, spawned: &[], dt: 1.0 / 30.0, options: &options });
                assert_eq!(error, None);
                let step = killer_world::movement::planar_distance(at, world.entities[&2].position);
                assert!(put || step < 10.0, "{step} in one step from {at}");
                if std::mem::take(&mut first) && touching {
                    assert!(world.entities[&2].position.x - start.x < 1.0, "{} into the wall", world.entities[&2].position.x - start.x);
                }
            }
            let end = world.entities[&2].position;
            assert!(killer_world::movement::planar_distance(end, place) <= 20.0, "{end} instead of {place}, put {put}");
            if put {
                *(if off < 60.0 { &mut near } else { &mut far }) += 1;
            }
        }
        println!("{near} near and {far} far places behind a wall, {against} from against it");
        assert!(near > 0 && far > 0 && against > 0);
    }

    #[test]
    fn a_pawn_far_from_the_server_height_returns_to_the_floor_there() {
        let server = Vec3::new(0.0, 0.0, -3248.0);
        let floor = |_: Vec3, _: Vec3| Some(-3272.0);
        let at = |x: f32, z: f32| Vec3::new(x, 0.0, z);
        let stands = -3272.0 + 23.0 + crate::ground::FLOOR_HOVER;
        assert_eq!(recovered_height(at(0.0, -3781.0), 23.0, server, floor), Some(stands), "fell through");
        assert_eq!(recovered_height(at(0.0, -2500.0), 23.0, server, floor), Some(stands), "lifted onto the ground above");
        assert_eq!(recovered_height(at(0.0, -3340.0), 23.0, server, floor), None, "stairs and slopes differ a little");
        assert_eq!(recovered_height(at(190.0, -3580.0), 23.0, server, floor), None, "behind the server on a slope");
        assert_eq!(recovered_height(at(0.0, -3781.0), 23.0, server, |_, _| None), None, "no floor to stand on");
    }

    #[test]
    fn walk_state_forgets_the_actors_that_left_the_world() {
        let mut state = WalkState::default();
        let mut world = killer_world::World::default();
        world.entities.insert(7, crate::characters::demo_entity(7, killer_world::EntityKind::Npc { npc_id: 1, rhand: 0, chest: 0, lhand: 0, attackable: true }, Vec3::ZERO, 0, 20.0));
        for id in [7, 8] {
            state.falling.insert(id, Vec3::ZERO);
            state.foot.insert(id, FootVolume::default());
            state.swim.insert(id, 0.0);
            state.grounded.insert(id);
            state.swimming.insert(id);
        }
        state.retain_present(&world);
        assert_eq!(state.falling.keys().copied().collect::<Vec<_>>(), [7]);
        assert_eq!(state.foot.keys().copied().collect::<Vec<_>>(), [7]);
        assert_eq!(state.swim.keys().copied().collect::<Vec<_>>(), [7]);
        assert_eq!(state.grounded.iter().copied().collect::<Vec<_>>(), [7]);
        assert_eq!(state.swimming.iter().copied().collect::<Vec<_>>(), [7]);
    }

    #[test]
    fn whoever_stands_on_the_ground_is_swept_from_the_first_step_of_a_correction() {
        let mut state = WalkState::default();
        state.grounded.insert(7);
        let mut world = killer_world::World::default();
        let mut someone = crate::characters::demo_entity(7, killer_world::EntityKind::Npc { npc_id: 1, rhand: 0, chest: 0, lhand: 0, attackable: true }, Vec3::ZERO, 0, 20.0);
        world.entities.insert(7, someone.clone());
        assert_eq!(state.snapshot(&world), []);
        killer_world::movement::rest_at(&mut someone, Vec3::X * 100.0);
        world.entities.insert(7, someone);
        assert_eq!(state.snapshot(&world), [(7, Vec3::ZERO)]);
    }

    use super::*;

    #[test]
    fn step_sound_name_reads_music_info_ids_one_to_a_thousand_and_rolls_rand_modulo_the_count() {
        let mut musicinfo = std::collections::HashMap::new();
        musicinfo.insert(0, vec!["INTRO".to_owned()]);
        musicinfo.insert(7, vec!["S.a".to_owned(), "S.b".to_owned(), "S.c".to_owned()]);
        musicinfo.insert(1000, vec!["S.last".to_owned()]);
        musicinfo.insert(1001, vec!["S.out".to_owned()]);
        musicinfo.insert(9, Vec::new());
        assert_eq!(step_sound_entry(&musicinfo, 0), None);
        assert_eq!(step_sound_entry(&musicinfo, -7), None);
        assert_eq!(step_sound_entry(&musicinfo, 1001), None);
        assert_eq!(step_sound_entry(&musicinfo, 9), None);
        assert_eq!(step_sound_entry(&musicinfo, 8), None);
        assert_eq!(step_sound_entry(&musicinfo, 1000).map(<[String]>::len), Some(1));
        let names = step_sound_entry(&musicinfo, 7);
        assert_eq!(step_sound_name(names, || 32767).map(String::as_str), Some("S.b"));
        assert_eq!(step_sound_name(names, || 5).map(String::as_str), Some("S.c"));
        let mut rolled = false;
        assert_eq!(step_sound_name(None, || { rolled = true; 0 }), None);
        assert!(!rolled);
    }
}
