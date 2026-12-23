//! The ferries: their mesh, the deck to stand on, and going aboard and ashore.

use crate::items::{Geometry, views};
use crate::loader::LoadRequest;
use crate::server_objects::{PIECE_CLASS, SPAWNED_ACTOR_BASE};
use glam::Vec3;
use killer_assets::client::Client;
use killer_assets::collision::{resources::Resources, world::{Spawned, View}};
use killer_assets::options::ClippingRange;
use killer_assets::scene::MeshDraw;
use killer_assets::scene::props::{SpawnedMesh, build_spawned};
use killer_assets::textures::{BankSource, TextureBank};
use killer_assets::tiles::TileId;
use killer_render::renderer::Renderer;
use killer_world::movement::planar_distance;
use killer_world::state::Vehicle;
use killer_world::{NetCommand, World};
use std::collections::{HashMap, HashSet};
use ue2_level::Placement;

/// `LineageVehicle.PassengerShip`: the hull is all that is solid of it.
const HULL: &str = "L2_ship_L01_S.L2_ship_L01_base";
const MAST: &str = "L2_ship_L01_S.L2_ship_L01_mast";
/// Apart from the keys of the server's own objects, which count from one.
const KEY_BASE: u64 = 1 << 40;
/// The server lets nobody board from further away.
const BOARDING_DISTANCE: f32 = 1000.0;
/// Within this of the edge of the pier, the server's walk ends there and mine goes on to the deck.
const AT_EDGE: f32 = 50.0;
/// This far behind the edge of the deck I stand on it.
const PAST_EDGE: f32 = 2.0;
/// Between two requests to board or to leave, in seconds.
const ASK_AGAIN: f32 = 1.0;
/// Whoever gets nowhere for this long will not reach the deck, and must not sail along beside it.
const STUCK: f32 = 1.5;
/// Feet this close to a floor stand on it.
const STANDING: f32 = 12.0;
/// In the water beside the ship for this long, and I am no longer aboard. A step down takes less.
const ADRIFT: f32 = 0.5;
/// How far ahead held keys look for the deck, and in which steps.
const KEYS_LOOK: f32 = 200.0;
const KEYS_STEP: f32 = 25.0;
/// How far along a walk the edge of the pier is looked for, in steps of `KEYS_STEP`, and how much the ground may rise or fall in one.
const EDGE_LOOK: f32 = 2000.0;
const EDGE_DROP: f32 = 30.0;
/// Where a floor is looked for around a place somebody walks to.
const FLOOR_ABOVE: f32 = 60.0;
const FLOOR_BELOW: f32 = 250.0;

/// The first solid thing below a place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Floor {
    pub z: f32,
    pub vehicle: Option<i32>,
}

pub struct Request {
    pub vehicle_id: i32,
    pub main_tile: String,
    pub clipping: ClippingRange,
    pub placement: Placement,
    pub views: Vec<View>,
}

pub struct Built {
    /// The tile it was made for, by the name the renderer has for it.
    pub tile: String,
    pub placement: Placement,
    pub draws: Vec<MeshDraw>,
    pub bank: TextureBank,
}

pub fn key(vehicle_id: i32) -> u64 {
    KEY_BASE | u64::from(vehicle_id as u32)
}

pub fn placement(vehicle: &Vehicle) -> Placement {
    Placement { location: vehicle.position.to_array(), rotation: [0, vehicle.yaw(), 0] }
}

fn tile_of(vehicle: &Vehicle) -> TileId {
    TileId::of(vehicle.position.x, vehicle.position.y)
}

pub fn build(client: &mut Client, resources: &mut Resources, request: &Request) -> Result<Built, String> {
    let [x, y, _] = request.placement.location;
    let name = TileId::of(x, y).name();
    // out at sea there may be no tile, then the main one keeps it
    let view = request.views.iter().find(|view| view.name == name).or_else(|| request.views.iter().find(|view| view.name == request.main_tile))
        .ok_or_else(|| "nenhum nível carregado".to_string())?;
    let actor_id = SPAWNED_ACTOR_BASE | (request.vehicle_id as u32 & !SPAWNED_ACTOR_BASE);
    let pieces = [HULL, MAST].map(|mesh| SpawnedMesh { mesh: mesh.into(), placement: request.placement, actor_id, max_lights: 0 });
    let draws: Vec<_> = build_spawned(client, &view.level, &request.clipping, &pieces).into_iter().flatten().filter(|draw| !draw.indices.is_empty()).collect();
    if draws.is_empty() {
        return Err(format!("malha original não carregada: {HULL}"));
    }
    resources.bounds(client, HULL)?;
    resources.mesh(client, HULL)?;
    let mut bank = TextureBank::new();
    for path in draws.iter().flat_map(|draw| draw.material.texture_paths()) {
        bank.texture(client.catalog(), path);
    }
    let tile = if view.name == request.main_tile { String::new() } else { view.name.clone() };
    Ok(Built { tile, placement: request.placement, draws, bank })
}

#[derive(Default)]
struct Ship {
    pending: bool,
    failed: bool,
    installed: bool,
    /// Its mesh could be read, so it is there to stand on.
    solid: bool,
    /// The tile it is drawn with, by the renderer's name.
    tile: Option<String>,
}

/// What I asked the server for, and where I was going.
#[derive(Default)]
struct Boarding {
    wait: f32,
    vehicle: Option<i32>,
    onward: Option<Vec3>,
    /// Turned to somebody since I asked, so a walk that has ended stays ended.
    turned: bool,
    /// I asked to leave. Any move in the ship's own frame would put me back aboard, so there is none until the answer.
    leaving: bool,
    /// Whether the last move came from a held direction.
    keys: bool,
    /// From the shore towards a deck. For the server this is an ordinary walk until I stand on the ship.
    embark: Option<Embark>,
    /// Where I was when I last got on with the walk, and how long ago.
    progress: (Vec3, f32),
    /// How long there has been nothing to stand on.
    adrift: f32,
}

#[derive(Clone, Copy)]
struct Embark {
    vehicle_id: i32,
    /// Where the walk was sent.
    asked: Vec3,
    /// Where it has to go for me to come to rest on the deck.
    to: Vec3,
    /// As far as the server walks along.
    edge: Vec3,
}

#[derive(Default)]
pub struct Ferries {
    ships: HashMap<i32, Ship>,
    boarding: Boarding,
}

impl Ferries {
    pub fn clear(&mut self) {
        self.ships.clear();
        self.boarding = Boarding::default();
    }

    /// Before the renderer's movers, or the ship trails its passengers by a frame.
    pub fn sync(&mut self, world: &World, renderer: &mut Renderer) {
        self.ships.retain(|id, _| {
            let known = world.vehicles.contains_key(id);
            if !known {
                renderer.remove_spawned(key(*id));
            }
            known
        });
        for (id, vehicle) in &world.vehicles {
            let ship = self.ships.entry(*id).or_default();
            if ship.installed && !renderer.has_spawned(key(*id)) {
                ship.installed = false;
            }
            if ship.installed {
                renderer.place_spawned(key(*id), placement(vehicle));
            }
        }
    }

    /// Also when a ship has come to another tile, whose light and visibility it takes on.
    pub fn request_with(&mut self, world: &World, view: &impl Geometry, renderer: &Renderer, clipping: ClippingRange, mut send: impl FnMut(LoadRequest) -> bool) {
        let main = view.neighbours().window.main;
        for (id, vehicle) in &world.vehicles {
            let Some(ship) = self.ships.get_mut(id).filter(|ship| !ship.pending && !ship.failed) else { continue };
            let tile = tile_of(vehicle);
            let tile = if tile == main || !view.neighbours().is_loaded(tile) { String::new() } else { tile.name() };
            if ship.installed && ship.tile.as_ref() == Some(&tile) || !renderer.has_tile(&tile) {
                continue;
            }
            let request = Request { vehicle_id: *id, main_tile: main.name(), clipping, placement: placement(vehicle), views: views(view, None, vehicle.position) };
            ship.pending = send(LoadRequest::Ship { request });
        }
    }

    pub fn retry_pending(&mut self) {
        for ship in self.ships.values_mut() {
            ship.pending = false;
        }
    }

    pub fn install(&mut self, vehicle_id: i32, built: Result<Built, String>, renderer: &mut Renderer, client: &mut Client) {
        let Some(ship) = self.ships.get_mut(&vehicle_id).filter(|ship| ship.pending) else { return };
        ship.pending = false;
        match built {
            Ok(mut built) => {
                ship.solid = true;
                // without its tile it is asked for again
                if renderer.add_moving_spawned(key(vehicle_id), &built.tile, &built.draws, built.placement, &mut BankSource { bank: &mut built.bank, catalog: client.catalog() }) {
                    ship.installed = true;
                    ship.tile = Some(built.tile);
                }
            }
            Err(reason) => {
                ship.failed = true;
                log::warn!("navio {vehicle_id}: {reason}");
            }
        }
        client.catalog().release_files();
    }

    pub fn colliders(&self, world: &World) -> Vec<Spawned> {
        world.vehicles.iter().filter(|(id, _)| self.ships.get(id).is_some_and(|ship| ship.solid))
            .map(|(id, vehicle)| Spawned { class: PIECE_CLASS.into(), mesh: HULL.into(), placement: placement(vehicle), vehicle: Some(*id) }).collect()
    }

    /// Whether a floor has to be looked for at all: only near a ship that lies still, or aboard one.
    fn concerns(&self, world: &World) -> bool {
        world.me.as_ref().is_some_and(|me| me.vehicle.is_some()
            || world.vehicles.values().any(|vehicle| vehicle.dest.is_none() && vehicle.position.distance(me.position) < BOARDING_DISTANCE))
    }

    /// Whoever attacks, casts or turns to somebody on the way to a ship no longer wants aboard.
    pub fn heed(&mut self, command: &NetCommand) {
        if matches!(command, NetCommand::Action { .. } | NetCommand::AttackRequest { .. } | NetCommand::UseSkill { .. }) {
            self.boarding.embark = None;
            self.boarding.turned = true;
        }
    }

    /// What the server is told instead of a move when a ship is involved, or nothing while it still has to let me go.
    /// `keys`: a held direction, whose target only says where to.
    pub fn move_command(&mut self, world: &World, command: NetCommand, keys: bool, mut floor: impl FnMut(Vec3, Vec3) -> Result<Option<Floor>, String>) -> Option<NetCommand> {
        let NetCommand::MoveTo { target, origin } = command else { return Some(command) };
        self.boarding.onward = None;
        self.boarding.embark = None;
        self.boarding.keys = keys;
        if !self.concerns(world) {
            return Some(command);
        }
        let Some(me) = &world.me else { return Some(command) };
        let to = Vec3::from(target.map(|v| v as f32));
        if target != origin && self.boarding.wait > 0.0 {
            self.boarding.onward = Some(to);
        }
        if self.boarding.leaving && me.vehicle.is_some() {
            return None;
        }
        let mut below = |at: Vec3| floor(at + Vec3::Z * FLOOR_ABOVE, at - Vec3::Z * FLOOR_BELOW).ok().flatten();
        let stop = target == origin;
        let end = if stop { None } else if keys {
            let ahead = (to - me.position).with_z(0.0).normalize_or_zero();
            let steps = (KEYS_LOOK / KEYS_STEP) as i32;
            (1..=steps).filter_map(|step| below(me.position + ahead * (step as f32 * KEYS_STEP))).find(|floor| floor.vehicle.is_some())
        } else {
            below(to)
        };
        let deck = end.and_then(|floor| floor.vehicle);
        let Some(vehicle_id) = me.vehicle else {
            // A move aboard would board at once, from wherever I am. So I only board once I stand on the deck.
            let Some(vehicle_id) = deck.filter(|id| world.vehicles.get(id).is_some_and(|vehicle| vehicle.dest.is_none())) else { return Some(command) };
            // The server's map has water where the ship lies, and it would look for a way around. It only gets the part on land.
            let way = (to - me.position).with_z(0.0);
            let steps = (way.length().min(EDGE_LOOK) / KEYS_STEP).ceil() as i32;
            let (mut edge, mut ground) = (me.position, None);
            for step in 0..=steps {
                let at = me.position + way.normalize_or_zero() * (step as f32 * KEYS_STEP).min(way.length());
                let Some(floor) = below(at.with_z(edge.z)).filter(|floor| floor.vehicle.is_none()) else { break };
                if ground.is_some_and(|z: f32| (z - floor.z).abs() > EDGE_DROP) {
                    break;
                }
                ground = Some(floor.z);
                edge = at.with_z(floor.z + me.collision_height);
            }
            // A walk is over a body's radius short of its end, which for the first bit of the deck is still on the pier.
            let ahead = way.normalize_or_zero() * (me.collision_radius + PAST_EDGE);
            let mut on_deck = |at: Vec3| below(at).is_some_and(|floor| floor.vehicle == Some(vehicle_id));
            let aboard = if !keys && !on_deck(to - ahead) && on_deck(to + ahead) { to + ahead } else { to };
            self.boarding.embark = Some(Embark { vehicle_id, asked: to, to: aboard, edge });
            self.boarding.progress.1 = 0.0;
            return Some(NetCommand::MoveTo { target: coords(edge), origin });
        };
        let Some(vehicle) = world.vehicles.get(&vehicle_id) else { return Some(command) };
        if stop {
            // The server takes the end of a walk for the place where somebody stands, so it must be told the real one.
            return Some(NetCommand::CannotMoveAnymoreInVehicle { vehicle_id, position: coords(vehicle.local(me.position)), heading: me.heading });
        }
        let height = end.map_or(me.position.z, |floor| floor.z + me.collision_height);
        Some(NetCommand::MoveToInVehicle { vehicle_id, local_target: coords(vehicle.local(to.with_z(height))), local_origin: coords(vehicle.local(me.position)) })
    }

    /// Asks to board when I stand on a deck and to leave when I stand on something else. `decks` are those that are there
    /// to stand on, and `floor` looks between two places.
    pub fn step(&mut self, world: &mut World, dt: f32, decks: &HashSet<i32>, mut floor: impl FnMut(Vec3, Vec3) -> Result<Option<Floor>, String>) -> Vec<NetCommand> {
        let mut commands = Vec::new();
        self.boarding.wait = (self.boarding.wait - dt).max(0.0);
        let Some((position, vehicle, dest)) = world.me.as_ref().map(|me| (me.position, me.vehicle, me.dest)) else {
            self.boarding = Boarding::default();
            return commands;
        };
        if vehicle != self.boarding.vehicle {
            self.boarding.wait = 0.0;
            self.boarding.vehicle = vehicle;
            self.boarding.leaving = false;
            // the answer ended the walk, or never heard of its end
            if let Some(onward) = self.boarding.onward.take().filter(|onward| planar_distance(*onward, position) < BOARDING_DISTANCE * 3.0) {
                match vehicle.and_then(|id| world.vehicles.get(&id).map(|vehicle| (id, *vehicle))) {
                    // the ship may have carried the end of the walk along since
                    Some((vehicle_id, vehicle)) if let Some(dest) = dest => commands.push(NetCommand::MoveToInVehicle {
                        vehicle_id, local_target: coords(vehicle.local(dest)), local_origin: coords(vehicle.local(position)) }),
                    None => {
                        world.walk_ahead(onward);
                        // it may lead back to the ship by now
                        let walk = NetCommand::MoveTo { target: coords(onward), origin: coords(position) };
                        commands.extend(self.move_command(world, walk, self.boarding.keys, &mut floor));
                    }
                    // the answer came so late that it took me back to where I boarded
                    Some((vehicle_id, vehicle)) if vehicle.dest.is_none() && !self.boarding.turned && planar_distance(onward, position) > 1.0 => {
                        world.walk_ahead(onward);
                        commands.push(NetCommand::MoveToInVehicle {
                            vehicle_id, local_target: coords(vehicle.local(onward)), local_origin: coords(vehicle.local(position)) });
                    }
                    Some(_) => {}
                }
            }
        }
        if vehicle.is_none_or(|id| world.vehicles.get(&id).is_none_or(|vehicle| vehicle.dest.is_some())) {
            // she has left with me
            commands.extend(self.stay_aboard(world));
        }
        self.keep_embarking(world, &mut commands);
        let dest = world.me.as_ref().and_then(|me| me.dest);
        let (since, still) = &mut self.boarding.progress;
        if planar_distance(*since, position) > 1.0 {
            (*since, *still) = (position, 0.0);
        } else {
            *still += dt;
        }
        let stuck = *still >= STUCK;
        if self.boarding.wait > 0.0 || !self.concerns(world) {
            return commands;
        }
        let Some(me) = &world.me else { return commands };
        if me.vehicle.is_some_and(|id| !decks.contains(&id)) {
            // not loaded, so there is no telling what I stand on
            self.boarding.adrift = 0.0;
            return commands;
        }
        let Ok(floor) = floor(position, position - Vec3::Z * (me.collision_height + STANDING)) else { return commands };
        self.boarding.adrift = if floor.is_some() { 0.0 } else { self.boarding.adrift + dt };
        if floor.is_none() && self.boarding.adrift < ADRIFT {
            return commands;
        }
        let at_rest = |id: i32| world.vehicles.get(&id).filter(|vehicle| vehicle.dest.is_none());
        let command = match (me.vehicle, floor.and_then(|floor| floor.vehicle)) {
            (None, Some(id)) => at_rest(id).map(|vehicle| NetCommand::GetOnVehicle { vehicle_id: id, position: coords(vehicle.local(position)) }),
            (Some(id), under) if under != Some(id) =>
                at_rest(id).map(|_| NetCommand::GetOffVehicle { vehicle_id: id, position: coords(position) }),
            (Some(_), _) => {
                commands.extend(self.stay_aboard(world));
                None
            }
            _ => None,
        };
        if let Some(command) = command {
            self.boarding.wait = ASK_AGAIN;
            self.boarding.leaving = matches!(command, NetCommand::GetOffVehicle { .. });
            self.boarding.onward = dest.filter(|_| !stuck);
            self.boarding.turned = false;
            commands.push(command);
        }
        commands
    }

    /// The server did not let me go, so it hears of the walk it was not told about.
    fn stay_aboard(&mut self, world: &World) -> Option<NetCommand> {
        if !std::mem::take(&mut self.boarding.leaving) {
            return None;
        }
        self.boarding.onward.take()?;
        let me = world.me.as_ref()?;
        let vehicle_id = me.vehicle?;
        let vehicle = world.vehicles.get(&vehicle_id)?;
        Some(NetCommand::MoveToInVehicle { vehicle_id, local_target: coords(vehicle.local(me.dest?)), local_origin: coords(vehicle.local(me.position)) })
    }

    /// Walks on to the deck where the server ends the walk at the edge of the pier, which it repeats every second, and stops ashore when the ship leaves first.
    fn keep_embarking(&mut self, world: &mut World, commands: &mut Vec<NetCommand>) {
        let Some(embark) = &mut self.boarding.embark else { return };
        let Some(me) = world.me.as_mut().filter(|me| me.vehicle.is_none() && !me.dead && !me.sitting) else {
            self.boarding.embark = None;
            return;
        };
        if world.vehicles.get(&embark.vehicle_id).is_none_or(|vehicle| vehicle.dest.is_some()) {
            self.boarding.embark = None;
            if me.dest.is_some() {
                killer_world::movement::stop(me);
                commands.push(NetCommand::MoveTo { target: coords(me.position), origin: coords(me.position) });
            }
            return;
        }
        let Embark { asked, to, edge, .. } = *embark;
        let at_edge = |place: Vec3| planar_distance(place, edge) < AT_EDGE;
        let (ended, other) = match me.dest {
            Some(dest) if planar_distance(dest, to) <= 1.0 => (false, false),
            Some(dest) if planar_distance(dest, asked) <= 1.0 => (true, false),
            // on the server's way to the edge, every turn is nearer to it
            Some(dest) => (at_edge(dest), planar_distance(dest, edge) >= planar_distance(me.position, edge)),
            None => (at_edge(me.position), true),
        };
        let arrived = planar_distance(me.position, to) <= 1.0;
        if me.follow.is_some() || arrived || self.boarding.progress.1 >= STUCK || (other && !ended) {
            self.boarding.embark = None;
        } else if ended {
            me.dest = Some(to);
        }
    }
}

/// The place reported to the server: aboard, it is the one on the ship, and otherwise `ashore`.
pub fn validate_command(world: &World, ashore: [i32; 3], heading: i32) -> NetCommand {
    let me = world.me.as_ref();
    match me.and_then(|me| Some((me, me.vehicle?))).and_then(|(me, id)| Some((id, world.vehicles.get(&id)?.local(me.position)))) {
        Some((vehicle_id, place)) => NetCommand::ValidateInVehicle { vehicle_id, position: coords(place), heading },
        None => NetCommand::Validate { position: ashore, heading },
    }
}

fn coords(place: Vec3) -> [i32; 3] {
    place.round().to_array().map(|v| v as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::walk_world::{Frame, WalkState, floor_between, walk_entities};
    use killer_world::WorldEvent;
    use l2_net::game::{VehicleBoarding, VehicleDeparture, VehicleInfo};
    use std::sync::Arc;

    const ID: i32 = 500;
    const DOCK: [i32; 3] = [-96622, 261660, -3610];

    fn info() -> WorldEvent {
        WorldEvent::VehicleInfo(VehicleInfo { object_id: ID, x: DOCK[0], y: DOCK[1], z: DOCK[2], heading: 32768 })
    }

    fn departure(to: [i32; 2]) -> WorldEvent {
        WorldEvent::VehicleDeparture(VehicleDeparture { object_id: ID, move_speed: 150, rotation_speed: 800, to_x: to[0], to_y: to[1], to_z: DOCK[2] })
    }

    fn world_at(position: Vec3) -> World {
        let mut me = crate::characters::demo_entity(1, killer_world::EntityKind::Npc { npc_id: 1, rhand: 0, chest: 0, lhand: 0, attackable: false }, position, 0, 23.0);
        me.collision_radius = 9.0;
        let mut world = World { me: Some(me), ..World::default() };
        world.apply_world(&info());
        world
    }

    fn on(vehicle: Option<i32>) -> impl FnMut(Vec3, Vec3) -> Result<Option<Floor>, String> {
        move |from, _| Ok(Some(Floor { z: from.z - 100.0, vehicle }))
    }

    /// Land up to `edge`, then a gap with the sea floor, then the ship.
    fn pier_until(edge: f32) -> impl FnMut(Vec3, Vec3) -> Result<Option<Floor>, String> {
        move |from, _| Ok(Some(match from.y - edge {
            past if past < 0.0 => Floor { z: -3646.0, vehicle: None },
            past if past < 30.0 => Floor { z: -3780.0, vehicle: None },
            _ => Floor { z: -3656.0, vehicle: Some(ID) },
        }))
    }

    fn loaded() -> HashSet<i32> {
        HashSet::from([ID])
    }

    fn move_to(world: &World, to: Vec3) -> NetCommand {
        NetCommand::MoveTo { target: coords(to), origin: coords(world.me.as_ref().unwrap().position) }
    }

    #[test]
    fn every_move_ashore_stays_as_it_was() {
        let dock = Vec3::new(-96622.0, 261160.0, -3623.0);
        let mut world = world_at(dock);
        let mut ferries = Ferries::default();
        let command = move_to(&world, world.vehicles[&ID].position);
        assert_eq!(ferries.move_command(&world, command.clone(), false, on(None)), Some(command.clone()));
        assert_eq!(ferries.move_command(&world, command.clone(), false, |_, _| Ok(None)), Some(command.clone()));
        // towards the deck, also with held keys, it is an ordinary walk that ends where the pier does
        for (command, keys) in [(command.clone(), false), (move_to(&world, dock + Vec3::Y * 5000.0), true)] {
            let Some(NetCommand::MoveTo { target: [x, y, _], origin }) = ferries.move_command(&world, command, keys, pier_until(261300.0)) else { panic!() };
            assert_eq!((x, origin), (-96622, coords(dock)));
            assert!((261260..261300).contains(&y), "{y}");
        }
        // not from afar, not once it sails, and nothing looks for a floor without a ship
        world.me.as_mut().unwrap().position.y -= 2000.0;
        assert_eq!(ferries.move_command(&world, command.clone(), false, |_, _| panic!()), Some(command.clone()));
        world.me.as_mut().unwrap().position = dock;
        world.apply_world(&departure([-121385, 261660]));
        assert_eq!(ferries.move_command(&world, command.clone(), false, |_, _| panic!()), Some(command.clone()));
        world.vehicles.clear();
        assert_eq!(ferries.move_command(&world, command.clone(), false, |_, _| panic!()), Some(command.clone()));
        assert!(ferries.step(&mut world, 0.1, &loaded(), |_, _| panic!()).is_empty());
    }

    #[test]
    fn aboard_moves_stops_and_places_are_told_in_the_ships_own_frame() {
        let mut world = world_at(Vec3::ZERO);
        let ship = world.vehicles[&ID];
        world.apply_world(&WorldEvent::GetOnVehicle(VehicleBoarding { object_id: 1, vehicle_id: ID, x: 10, y: -200, z: 0 }));
        let place = world.me.as_ref().unwrap().position;
        world.apply_world(&departure([-121385, 261660]));
        let mut ferries = Ferries::default();
        let command = move_to(&world, ship.world(Vec3::new(50.0, 100.0, 0.0)));
        assert!(matches!(ferries.move_command(&world, command, false, on(Some(ID))),
            Some(NetCommand::MoveToInVehicle { vehicle_id: ID, local_target: [50, 100, _], local_origin: [10, -200, 0] })));
        let heading = world.me.as_ref().unwrap().heading;
        let stop = move_to(&world, place);
        assert_eq!(ferries.move_command(&world, stop, true, on(None)), Some(NetCommand::CannotMoveAnymoreInVehicle { vehicle_id: ID, position: [10, -200, 0], heading }));
        assert!(matches!(validate_command(&world, [0; 3], 7), NetCommand::ValidateInVehicle { vehicle_id: ID, heading: 7, .. }));
        world.me.as_mut().unwrap().vehicle = None;
        assert_eq!(validate_command(&world, [1, 2, -3], 7), NetCommand::Validate { position: [1, 2, -3], heading: 7 });
    }

    #[test]
    fn whoever_stands_on_a_deck_asks_to_board_and_on_the_pier_to_leave() {
        let mut world = world_at(Vec3::from(DOCK.map(|v| v as f32)));
        let mut ferries = Ferries::default();
        let place = world.me.as_ref().unwrap().position;
        assert!(ferries.step(&mut world, 0.1, &loaded(), on(None)).is_empty());
        assert_eq!(ferries.step(&mut world, 0.1, &loaded(), on(Some(ID))), [NetCommand::GetOnVehicle { vehicle_id: ID, position: [0; 3] }]);
        assert!(ferries.step(&mut world, 0.1, &loaded(), on(Some(ID))).is_empty(), "one question at a time");
        assert_eq!(ferries.step(&mut world, ASK_AGAIN, &loaded(), on(Some(ID))).len(), 1);
        world.apply_world(&WorldEvent::GetOnVehicle(VehicleBoarding { object_id: 1, vehicle_id: ID, x: 0, y: 0, z: 0 }));
        assert!(ferries.step(&mut world, 0.1, &loaded(), on(Some(ID))).is_empty());
        // on the way ashore the walk goes on after the answer
        let onward = place + Vec3::Y * -300.0;
        world.me.as_mut().unwrap().dest = Some(onward);
        assert_eq!(ferries.step(&mut world, 0.1, &loaded(), on(None)), [NetCommand::GetOffVehicle { vehicle_id: ID, position: DOCK }]);
        world.apply_world(&WorldEvent::GetOffVehicle(VehicleBoarding { object_id: 1, vehicle_id: ID, x: DOCK[0], y: DOCK[1], z: DOCK[2] }));
        assert_eq!(ferries.step(&mut world, 0.1, &loaded(), on(None)), [move_to(&world, onward)]);
        assert_eq!(world.me.as_ref().unwrap().dest, Some(onward));
        // under way there is no way off
        world.me.as_mut().unwrap().vehicle = Some(ID);
        world.apply_world(&departure([-121385, 261660]));
        assert!(ferries.step(&mut world, 5.0, &loaded(), on(None)).is_empty());
    }

    /// The server ends the walk at the edge of the pier, where its own map does.
    #[test]
    fn a_walk_to_the_deck_boards_only_on_it_and_then_goes_on() {
        let pier = Vec3::new(-96762.0, 261340.0, -3620.0);
        let mut world = world_at(pier);
        let mut ferries = Ferries::default();
        let to = Vec3::new(-96762.0, 261660.0, -3633.0);
        let command = move_to(&world, to);
        assert!(matches!(ferries.move_command(&world, command, false, pier_until(261420.0)), Some(NetCommand::MoveTo { target: [-96762, 261380..261420, _], .. })));
        world.walk_ahead(to);
        for answer in [Some(pier + Vec3::Y * 60.0), Some(pier + Vec3::Y * 40.0)] {
            world.me.as_mut().unwrap().dest = answer;
            assert!(ferries.step(&mut world, 0.1, &loaded(), on(None)).is_empty());
            assert_eq!(world.me.as_ref().unwrap().dest, Some(to));
            assert_eq!(world.me.as_ref().unwrap().vehicle, None);
        }
        // the server repeats its shorter walk for as long as it takes, and then it ends
        for answer in [Some(pier + Vec3::Y * 60.0), Some(pier + Vec3::Y * 70.0), None] {
            let me = world.me.as_mut().unwrap();
            (me.position.y, me.dest) = (me.position.y + 20.0, answer);
            assert!(ferries.step(&mut world, 1.0, &loaded(), on(None)).is_empty());
            assert_eq!(world.me.as_ref().unwrap().dest, Some(to));
        }
        world.me.as_mut().unwrap().position.y += 100.0;
        let commands = ferries.step(&mut world, 0.1, &loaded(), on(Some(ID)));
        let [NetCommand::GetOnVehicle { vehicle_id: ID, position: [x, y, z] }] = commands[..] else { panic!("{commands:?}") };
        world.apply_world(&WorldEvent::GetOnVehicle(VehicleBoarding { object_id: 1, vehicle_id: ID, x, y, z }));
        let commands = ferries.step(&mut world, 0.1, &loaded(), on(Some(ID)));
        assert_eq!(commands, [NetCommand::MoveToInVehicle { vehicle_id: ID, local_target: coords(world.vehicles[&ID].local(to)), local_origin: [x, y, z] }]);
        assert!(ferries.step(&mut world, 0.1, &loaded(), on(Some(ID))).is_empty());
    }

    #[test]
    fn a_click_on_the_first_bit_of_the_deck_goes_on_until_i_stand_on_it() {
        let pier = Vec3::new(-96762.0, 261340.0, -3620.0);
        // the deck begins at 261450
        for (click, end) in [(261452.0, 261463.0), (261480.0, 261480.0)] {
            let mut world = world_at(pier);
            let mut ferries = Ferries::default();
            let to = Vec3::new(-96762.0, click, -3656.0);
            let command = move_to(&world, to);
            assert!(matches!(ferries.move_command(&world, command, false, pier_until(261420.0)), Some(NetCommand::MoveTo { target: [-96762, 261380..261420, _], .. })));
            world.walk_ahead(to);
            assert!(ferries.step(&mut world, 0.1, &loaded(), on(None)).is_empty());
            assert_eq!(world.me.as_ref().unwrap().dest.map(|dest| dest.y), Some(end));
        }
    }

    #[test]
    fn whoever_is_still_on_the_way_when_the_ship_leaves_stays_ashore() {
        let pier = Vec3::new(-96762.0, 261340.0, -3620.0);
        let mut world = world_at(pier);
        let mut ferries = Ferries::default();
        let to = Vec3::new(-96762.0, 261660.0, -3633.0);
        let command = move_to(&world, to);
        ferries.move_command(&world, command, false, pier_until(261420.0));
        world.walk_ahead(to);
        assert!(ferries.step(&mut world, 0.1, &loaded(), on(None)).is_empty());
        world.apply_world(&departure([-121385, 261660]));
        assert_eq!(ferries.step(&mut world, 0.1, &loaded(), on(None)), [NetCommand::MoveTo { target: coords(pier), origin: coords(pier) }]);
        let me = world.me.as_ref().unwrap();
        assert_eq!((me.dest, me.vehicle), (None, None));
        assert!(ferries.step(&mut world, 0.1, &loaded(), on(None)).is_empty());
    }

    #[test]
    fn whoever_goes_elsewhere_on_the_way_to_a_ship_is_not_drawn_back() {
        let pier = Vec3::new(-96762.0, 261340.0, -3620.0);
        let npc = Some(pier - Vec3::Y * 300.0);
        let to = Vec3::new(-96762.0, 261660.0, -3633.0);
        for (command, dest) in [(None, npc), (Some(NetCommand::MoveTo { target: coords(npc.unwrap()), origin: coords(pier) }), npc), (None, None)] {
            let mut world = world_at(pier);
            let mut ferries = Ferries::default();
            let walk = move_to(&world, to);
            ferries.move_command(&world, walk, false, pier_until(261420.0));
            world.walk_ahead(to);
            ferries.step(&mut world, 1.0, &loaded(), on(None));
            if let Some(command) = command {
                ferries.move_command(&world, command, false, on(None));
            }
            // to somebody I clicked on, to another place, or stopped by the server
            world.me.as_mut().unwrap().dest = dest;
            ferries.step(&mut world, 0.1, &loaded(), on(None));
            assert_eq!(world.me.as_ref().unwrap().dest, dest);
        }
    }

    /// On the pier, with the question to leave still open, and walking on.
    fn leaving() -> (World, Ferries, Vec3) {
        let mut world = world_at(Vec3::from(DOCK.map(|v| v as f32)));
        let mut ferries = Ferries::default();
        world.apply_world(&WorldEvent::GetOnVehicle(VehicleBoarding { object_id: 1, vehicle_id: ID, x: 0, y: 0, z: 0 }));
        let onward = world.me.as_ref().unwrap().position - Vec3::Y * 300.0;
        world.walk_ahead(onward);
        assert!(matches!(ferries.step(&mut world, 0.1, &loaded(), on(None))[..], [NetCommand::GetOffVehicle { .. }]));
        (world, ferries, onward)
    }

    fn let_go(world: &mut World) {
        world.apply_world(&WorldEvent::GetOffVehicle(VehicleBoarding { object_id: 1, vehicle_id: ID, x: DOCK[0], y: DOCK[1], z: DOCK[2] }));
    }

    #[test]
    fn no_move_of_the_ship_is_sent_until_she_has_let_me_go() {
        // held keys and clicks: only the last place counts, and it is an ordinary walk
        let (mut world, mut ferries, onward) = leaving();
        for (keys, side) in [(true, 10.0), (true, 20.0), (false, 30.0)] {
            let to = onward + Vec3::X * side;
            let command = move_to(&world, to);
            world.walk_ahead(to);
            assert_eq!(ferries.move_command(&world, command, keys, on(None)), None);
            assert!(ferries.step(&mut world, 0.1, &loaded(), on(None)).is_empty());
        }
        let_go(&mut world);
        assert_eq!(ferries.step(&mut world, 0.1, &loaded(), on(None)), [move_to(&world, onward + Vec3::X * 30.0)]);
        assert_eq!(world.me.as_ref().unwrap().dest, Some(onward + Vec3::X * 30.0));
        // whoever stops in the meantime stays there
        let (mut world, mut ferries, _) = leaving();
        let stop = move_to(&world, world.me.as_ref().unwrap().position);
        world.me.as_mut().unwrap().dest = None;
        assert_eq!(ferries.move_command(&world, stop, true, on(None)), None);
        let_go(&mut world);
        assert!(ferries.step(&mut world, 0.1, &loaded(), on(None)).is_empty());
        assert_eq!(world.me.as_ref().unwrap().dest, None);
        // she sails first and keeps me, so the walk goes on aboard
        let (mut world, mut ferries, onward) = leaving();
        let command = move_to(&world, onward);
        assert_eq!(ferries.move_command(&world, command, true, on(None)), None);
        world.apply_world(&departure([-121385, 261660]));
        assert!(matches!(ferries.step(&mut world, 0.1, &loaded(), on(None))[..], [NetCommand::MoveToInVehicle { vehicle_id: ID, .. }]));
        let command = move_to(&world, onward);
        assert!(matches!(ferries.move_command(&world, command, true, on(None)), Some(NetCommand::MoveToInVehicle { .. })));
    }

    #[test]
    fn whoever_does_something_else_on_the_way_to_a_ship_stays_with_it() {
        let pier = Vec3::new(-96762.0, 261340.0, -3620.0);
        let to = Vec3::new(-96762.0, 261660.0, -3633.0);
        let origin = coords(pier);
        for command in [
            NetCommand::AttackRequest { object_id: 9, origin, shift: false },
            NetCommand::Action { object_id: 9, origin, shift: false },
            NetCommand::UseSkill { skill_id: 1177, ctrl: false, shift: false },
        ] {
            // also right at the edge, where the server's own end of the walk would be
            for ahead in [0.0, 60.0] {
                let mut world = world_at(pier);
                let mut ferries = Ferries::default();
                let walk = move_to(&world, to);
                ferries.move_command(&world, walk, false, pier_until(261420.0));
                world.walk_ahead(to);
                assert!(ferries.step(&mut world, 0.1, &loaded(), on(None)).is_empty());
                ferries.heed(&command);
                let me = world.me.as_mut().unwrap();
                (me.position.y, me.dest) = (me.position.y + ahead, None);
                assert!(ferries.step(&mut world, 0.1, &loaded(), on(None)).is_empty());
                assert_eq!(world.me.as_ref().unwrap().dest, None);
            }
        }
        // stopped by the server halfway: the ship's departure leaves the next walk alone
        let mut world = world_at(pier - Vec3::Y * 200.0);
        let mut ferries = Ferries::default();
        let walk = move_to(&world, to);
        ferries.move_command(&world, walk, false, pier_until(261420.0));
        world.me.as_mut().unwrap().dest = None;
        ferries.step(&mut world, 0.1, &loaded(), on(None));
        let elsewhere = Some(pier - Vec3::Y * 500.0);
        world.me.as_mut().unwrap().dest = elsewhere;
        world.apply_world(&departure([-121385, 261660]));
        assert!(ferries.step(&mut world, 0.1, &loaded(), on(None)).is_empty());
        assert_eq!(world.me.as_ref().unwrap().dest, elsewhere);
    }

    #[test]
    fn a_late_answer_to_boarding_does_not_end_the_walk_on_the_deck() {
        for turned in [false, true] {
            let mut world = world_at(Vec3::from(DOCK.map(|v| v as f32)));
            let mut ferries = Ferries::default();
            let ship = world.vehicles[&ID];
            let start = ship.world(Vec3::new(0.0, -200.0, 0.0));
            let to = ship.world(Vec3::new(0.0, 200.0, 0.0));
            let me = world.me.as_mut().unwrap();
            (me.position, me.dest) = (start, Some(to));
            assert!(matches!(ferries.step(&mut world, 0.1, &loaded(), on(Some(ID)))[..], [NetCommand::GetOnVehicle { .. }]));
            // I am further along than what counts as the same place
            world.me.as_mut().unwrap().position = ship.world(Vec3::new(0.0, -50.0, 0.0));
            if turned {
                ferries.heed(&NetCommand::UseSkill { skill_id: 1177, ctrl: false, shift: false });
            }
            world.apply_world(&WorldEvent::GetOnVehicle(VehicleBoarding { object_id: 1, vehicle_id: ID, x: 0, y: -200, z: 0 }));
            assert_eq!(world.me.as_ref().unwrap().dest, None, "back where I boarded");
            let commands = ferries.step(&mut world, 0.1, &loaded(), on(Some(ID)));
            if turned {
                assert!(commands.is_empty(), "{commands:?}");
                assert_eq!(world.me.as_ref().unwrap().dest, None);
            } else {
                assert!(matches!(commands[..], [NetCommand::MoveToInVehicle { vehicle_id: ID, local_target: [0, 200, _], local_origin: [0, -200, _] }]), "{commands:?}");
                assert_eq!(world.me.as_ref().unwrap().dest, Some(to));
            }
        }
    }

    #[test]
    fn nobody_leaves_a_ship_whose_deck_is_not_there_to_look_at() {
        let mut world = world_at(Vec3::from(DOCK.map(|v| v as f32)));
        let mut ferries = Ferries::default();
        world.apply_world(&WorldEvent::GetOnVehicle(VehicleBoarding { object_id: 1, vehicle_id: ID, x: 0, y: 0, z: 0 }));
        for _ in 0..20 {
            assert!(ferries.step(&mut world, 0.1, &HashSet::new(), |_, _| Ok(None)).is_empty(), "the ship is not loaded");
        }
        for _ in 0..20 {
            assert!(ferries.step(&mut world, 0.1, &loaded(), |_, _| Err("no trace".into())).is_empty(), "the look failed");
        }
        // with both there, this is the water
        let left: Vec<_> = (0..10).flat_map(|_| ferries.step(&mut world, 0.1, &loaded(), |_, _| Ok(None))).collect();
        assert!(matches!(left[..], [NetCommand::GetOffVehicle { vehicle_id: ID, .. }]), "{left:?}");
    }

    /// Talking Island with its real pier, deck and sea, and me in front of the ship's entrance.
    struct Harbour {
        client: Client,
        options: killer_assets::options::ClientOptions,
        views: Vec<View>,
        resources: Resources,
        ferries: Ferries,
        world: World,
        walk: WalkState,
        now: f32,
        /// On the deck behind the entrance, and on the pier in front of it.
        deck: Vec3,
        pier: Vec3,
    }

    impl Harbour {
        fn open() -> Harbour {
            let root = std::path::PathBuf::from(std::env::var_os("KILLER_CLIENT_DIR").expect("KILLER_CLIENT_DIR"));
            let mut client = Client::open(&root).unwrap();
            let options = killer_assets::options::ClientOptions::load(&mut client).unwrap();
            let views: Vec<View> = ["17_25", "16_25"].map(|name| View { name: name.into(), level: Arc::new(client.load_level(name).unwrap().level), poses: Default::default() }).into();
            let mut resources = Resources::default();
            let mut ferries = Ferries::default();
            let world = world_at(Vec3::ZERO);
            let ship = world.vehicles[&ID];
            let built = build(&mut client, &mut resources, &Request { vehicle_id: ID, main_tile: "17_25".into(), clipping: options.clipping, placement: placement(&ship), views: views.iter().map(|view| View { name: view.name.clone(), level: view.level.clone(), poses: Default::default() }).collect() }).unwrap();
            assert!(built.tile.is_empty() && built.draws.len() > 20, "{}", built.draws.len());
            ferries.ships.insert(ID, Ship { solid: true, ..Ship::default() });
            let deck = Vec3::new(-96622.0 - 140.0, 261660.0, -3640.0);
            let mut harbour = Harbour { client, options, views, resources, ferries, world, walk: WalkState::default(), now: 0.0, deck, pier: Vec3::ZERO };
            let hit = harbour.floor(deck).unwrap();
            assert_eq!(hit.vehicle, Some(ID));
            let pier = (0..60).map(|step| deck - Vec3::Y * (250.0 + step as f32 * 10.0))
                .find(|at| (0..5).all(|n| harbour.floor(*at - Vec3::Y * (n as f32 * 10.0)).is_some_and(|hit| hit.vehicle.is_none() && hit.z > -3700.0)))
                .expect("pier") - Vec3::Y * 40.0;
            let z = harbour.floor(pier).unwrap().z;
            harbour.pier = pier.with_z(z + 25.0);
            println!("pier {pier} floor {z}, deck {hit:?}");
            harbour.stand(harbour.pier);
            harbour
        }

        fn me(&self) -> &killer_world::Entity {
            self.world.me.as_ref().unwrap()
        }

        fn local(&self) -> Vec3 {
            self.world.vehicles[&ID].local(self.me().position)
        }

        fn floor(&mut self, at: Vec3) -> Option<Floor> {
            let spawned = self.ferries.colliders(&self.world);
            floor_between(&mut self.client, &mut self.resources, &self.views, &spawned, at + Vec3::Z * 60.0, at - Vec3::Z * 250.0).unwrap()
        }

        /// Ashore, at rest.
        fn stand(&mut self, at: Vec3) {
            let me = self.world.me.as_mut().unwrap();
            (me.position, me.dest, me.swimming, me.vehicle) = (at, None, false, None);
            self.walk.forget(1);
        }

        fn run(&mut self, seconds: f32) {
            let Harbour { client, options, views, resources, ferries, world, walk, now, .. } = self;
            for _ in 0..(seconds * 30.0) as i32 {
                let dt = 1.0 / 30.0;
                *now += dt;
                let sailed = world.vehicles[&ID].sailed;
                world.tick_vehicles(sailed + std::time::Duration::from_secs_f32(dt));
                let before = walk.snapshot(world);
                world.tick(dt);
                let spawned = ferries.colliders(world);
                let (_, error) = walk_entities(client, resources, walk, world, Frame { before: &before, views, spawned: &spawned, dt, options });
                assert_eq!(error, None);
                let calls = std::mem::take(&mut walk.calls);
                crate::walk_world::controller_commands(world, &calls);
                for command in ferries.step(world, dt, &loaded(), |from, to| floor_between(client, resources, views, &spawned, from, to)) {
                    println!("{now:.1} s: {command:?} at {}", world.me.as_ref().unwrap().position);
                    answer(world, &command);
                }
            }
        }

        fn go(&mut self, to: Vec3) {
            let Harbour { client, views, resources, ferries, world, .. } = self;
            let spawned = ferries.colliders(world);
            let command = ferries.move_command(world, move_to(world, to), false, |from, to| floor_between(client, resources, views, &spawned, from, to)).unwrap();
            println!("go: {command:?}");
            world.walk_ahead(to);
            answer(world, &command);
        }

        /// Stands on the deck, not in or above it.
        fn stands(&mut self, what: &str) {
            let me = self.me().position;
            let spawned = self.ferries.colliders(&self.world);
            let under = floor_between(&mut self.client, &mut self.resources, &self.views, &spawned, me, me - Vec3::Z * 60.0).unwrap();
            println!("{what}: {me} local {} on {under:?}", self.local());
            assert_eq!(under.and_then(|floor| floor.vehicle), Some(ID), "{what}");
            assert_eq!(self.me().vehicle, Some(ID), "{what}");
        }
    }

    /// Boards with a click, sails, turns, walks about on the deck and goes ashore again.
    #[test]
    #[ignore]
    fn a_passenger_boards_at_talking_island_sails_on_the_deck_and_goes_ashore() {
        let mut harbour = Harbour::open();
        let (deck, pier) = (harbour.deck, harbour.pier);
        harbour.run(1.0);
        // past the entrance, into the water between the ship and the pier: never aboard
        harbour.world.me.as_mut().unwrap().position -= Vec3::X * 200.0;
        harbour.go(deck - Vec3::X * 200.0);
        assert_eq!(harbour.me().vehicle, None);
        harbour.run(6.0);
        println!("beside the ship: {}", harbour.me().position);
        assert_eq!(harbour.me().vehicle, None);
        harbour.stand(pier);
        harbour.run(1.0);
        harbour.go(deck);
        harbour.run(12.0);
        harbour.stands("boarded");
        let local = harbour.local();
        // off to the west, over the edge of the map tile
        harbour.world.apply_world(&departure([-103000, 261660]));
        harbour.run(44.0);
        harbour.stands("under way");
        let still = harbour.local();
        assert!(still.distance(local) < 2.0, "slid from {local} to {still}");
        // walks forward while she turns north
        harbour.world.apply_world(&departure([-103000, 255000]));
        let forward = harbour.world.vehicles[&ID].world(local - Vec3::Y * 150.0);
        harbour.go(forward);
        harbour.run(25.0);
        harbour.stands("after a turn");
        let walked = harbour.local();
        assert!((walked - (local - Vec3::Y * 150.0)).truncate().length() < 15.0, "{walked}");
        // walks over the side as far as the railing lets them, and does not fall into the sea
        let over = harbour.world.vehicles[&ID].world(walked + Vec3::X * 900.0);
        harbour.go(over);
        harbour.run(8.0);
        assert!(harbour.local().z > -60.0, "fell overboard");
        // back at the pier, and ashore
        harbour.world.apply_world(&info());
        harbour.world.me.as_mut().unwrap().position = harbour.world.vehicles[&ID].world(local);
        harbour.run(1.0);
        harbour.go(pier);
        harbour.run(12.0);
        let me = harbour.me();
        assert_eq!(me.vehicle, None, "{}", me.position);
        assert!((me.position - pier).truncate().length() < 15.0, "{}", me.position);
    }

    /// From right beside the ship, on to the first bit of the deck.
    #[test]
    #[ignore]
    fn one_click_on_the_near_edge_of_the_deck_from_beside_the_ship_leads_aboard() {
        let mut harbour = Harbour::open();
        let (mut clicks, mut failed) = (0, Vec::new());
        for x in [-96822.0, -96792.0, -96762.0] {
            let column = |y: f32| Vec3::new(x, y, -3640.0);
            let profile: Vec<_> = (0..60).map(|step| 261300.0 + step as f32 * 5.0).map(|y| (y, harbour.floor(column(y)))).collect();
            let Some(near) = profile.iter().find(|(_, floor)| floor.is_some_and(|floor| floor.vehicle == Some(ID))).map(|(y, _)| *y) else { panic!("no deck at {x}") };
            for start in [261340.0, 261360.0, 261380.0, 261400.0] {
                let Some(floor) = harbour.floor(column(start)).filter(|floor| floor.vehicle.is_none() && floor.z > -3700.0) else { continue };
                for behind in [0.0, 2.0, 5.0, 10.0, 30.0] {
                    for side in [-20.0, 0.0, 20.0] {
                        let to = column(near + behind) + Vec3::X * side;
                        let Some(deck) = harbour.floor(to).filter(|floor| floor.vehicle == Some(ID)) else { continue };
                        harbour.stand(Vec3::new(x, start, floor.z + 25.0));
                        harbour.run(0.5);
                        println!("from {} to {to}", harbour.me().position);
                        harbour.go(to.with_z(deck.z));
                        harbour.run(5.0);
                        clicks += 1;
                        println!("ended at {} aboard {:?}", harbour.me().position, harbour.me().vehicle);
                        if harbour.me().vehicle != Some(ID) { failed.push((x, start, behind, side, harbour.me().position)); }
                    }
                }
            }
        }
        assert!(clicks > 100, "{clicks}");
        assert!(failed.is_empty(), "{} of {clicks}: {failed:?}", failed.len());
    }

    /// As the server answers.
    fn answer(world: &mut World, command: &NetCommand) {
        let event = match *command {
            NetCommand::GetOnVehicle { vehicle_id, position: [x, y, z] } => WorldEvent::GetOnVehicle(VehicleBoarding { object_id: 1, vehicle_id, x, y, z }),
            NetCommand::GetOffVehicle { vehicle_id, position: [x, y, z] } => WorldEvent::GetOffVehicle(VehicleBoarding { object_id: 1, vehicle_id, x, y, z }),
            NetCommand::MoveToInVehicle { vehicle_id, local_target: to, local_origin: at } => WorldEvent::MoveToLocationInVehicle(l2_net::game::MoveToLocationInVehicle {
                object_id: 1, vehicle_id, to_x: to[0], to_y: to[1], to_z: to[2], x: at[0], y: at[1], z: at[2] }),
            // it repeats its own end of the walk
            NetCommand::MoveTo { target: to, origin: at } if to != at => WorldEvent::MoveToLocation(l2_net::game::MoveToLocation {
                object_id: 1, to_x: to[0], to_y: to[1], to_z: to[2], x: at[0], y: at[1], z: at[2] }),
            _ => return,
        };
        world.apply_world(&event);
    }
}
