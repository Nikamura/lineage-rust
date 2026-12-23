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
use std::collections::HashMap;
use ue2_level::Placement;

/// `LineageVehicle.PassengerShip`: the hull is all that is solid of it.
const HULL: &str = "L2_ship_L01_S.L2_ship_L01_base";
const MAST: &str = "L2_ship_L01_S.L2_ship_L01_mast";
/// Apart from the keys of the server's own objects, which count from one.
const KEY_BASE: u64 = 1 << 40;
/// The server lets nobody board from further away.
const BOARDING_DISTANCE: f32 = 1000.0;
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
    /// The walk ends on the ship, so the pier under my feet is no reason to leave it.
    bound_aboard: bool,
    /// Where I was when I last got on with the walk, and how long ago.
    progress: (Vec3, f32),
    /// How long there has been nothing to stand on.
    adrift: f32,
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

    /// What the server is told instead of a move when a ship is involved. `keys`: a held direction, whose target only says where to.
    pub fn move_command(&mut self, world: &World, command: NetCommand, keys: bool, mut floor: impl FnMut(Vec3, Vec3) -> Option<Floor>) -> NetCommand {
        let NetCommand::MoveTo { target, origin } = command else { return command };
        self.boarding.onward = None;
        self.boarding.bound_aboard = false;
        if !self.concerns(world) {
            return command;
        }
        let Some(me) = &world.me else { return command };
        let to = Vec3::from(target.map(|v| v as f32));
        let mut below = |at: Vec3| floor(at + Vec3::Z * FLOOR_ABOVE, at - Vec3::Z * FLOOR_BELOW);
        let stop = target == origin;
        let end = if stop { None } else if keys {
            let ahead = (to - me.position).with_z(0.0).normalize_or_zero();
            let steps = (KEYS_LOOK / KEYS_STEP) as i32;
            (1..=steps).filter_map(|step| below(me.position + ahead * (step as f32 * KEYS_STEP))).find(|floor| floor.vehicle.is_some())
        } else {
            below(to)
        };
        let deck = end.and_then(|floor| floor.vehicle);
        self.boarding.bound_aboard = deck.is_some();
        // whoever is ashore boards with the first step towards the deck
        let near = |id: &i32| world.vehicles.get(id).is_some_and(|vehicle| vehicle.dest.is_none() && vehicle.position.distance(me.position) < BOARDING_DISTANCE);
        let Some(vehicle_id) = me.vehicle.or(deck.filter(near)) else { return command };
        let Some(vehicle) = world.vehicles.get(&vehicle_id) else { return command };
        if stop {
            // The server takes the end of a walk for the place where somebody stands, so it must be told the real one.
            return NetCommand::CannotMoveAnymoreInVehicle { vehicle_id, position: coords(vehicle.local(me.position)), heading: me.heading };
        }
        let height = end.map_or(me.position.z, |floor| floor.z + me.collision_height);
        NetCommand::MoveToInVehicle { vehicle_id, local_target: coords(vehicle.local(to.with_z(height))), local_origin: coords(vehicle.local(me.position)) }
    }

    /// Asks to board when I stand on a deck and to leave when I stand on something else. `floor` looks between two places.
    pub fn step(&mut self, world: &mut World, dt: f32, mut floor: impl FnMut(Vec3, Vec3) -> Option<Floor>) -> Vec<NetCommand> {
        let mut commands = Vec::new();
        self.boarding.wait = (self.boarding.wait - dt).max(0.0);
        let Some((position, vehicle, dest)) = world.me.as_ref().map(|me| (me.position, me.vehicle, me.dest)) else {
            self.boarding = Boarding::default();
            return commands;
        };
        if vehicle != self.boarding.vehicle {
            self.boarding.wait = 0.0;
            self.boarding.vehicle = vehicle;
            // the answer ended the walk, or never heard of its end
            if let Some(onward) = self.boarding.onward.take().filter(|onward| planar_distance(*onward, position) < BOARDING_DISTANCE * 3.0) {
                match vehicle.and_then(|id| world.vehicles.get(&id).map(|vehicle| (id, *vehicle))) {
                    Some((vehicle_id, vehicle)) if dest.is_some() => commands.push(NetCommand::MoveToInVehicle {
                        vehicle_id, local_target: coords(vehicle.local(onward)), local_origin: coords(vehicle.local(position)) }),
                    None => {
                        world.walk_ahead(onward);
                        commands.push(NetCommand::MoveTo { target: coords(onward), origin: coords(position) });
                    }
                    Some(_) => {}
                }
            }
        }
        let (since, still) = &mut self.boarding.progress;
        if planar_distance(*since, position) > 1.0 {
            (*since, *still) = (position, 0.0);
        } else {
            *still += dt;
        }
        let stuck = *still >= STUCK;
        let arriving = self.boarding.bound_aboard && dest.is_some() && !stuck;
        if self.boarding.wait > 0.0 || !self.concerns(world) {
            return commands;
        }
        let Some(me) = &world.me else { return commands };
        let floor = floor(position, position - Vec3::Z * (me.collision_height + STANDING));
        self.boarding.adrift = if floor.is_some() { 0.0 } else { self.boarding.adrift + dt };
        if floor.is_none() && self.boarding.adrift < ADRIFT {
            return commands;
        }
        let at_rest = |id: i32| world.vehicles.get(&id).filter(|vehicle| vehicle.dest.is_none());
        let arriving = arriving && floor.is_some();
        let command = match (me.vehicle, floor.and_then(|floor| floor.vehicle)) {
            (None, Some(id)) => at_rest(id).map(|vehicle| NetCommand::GetOnVehicle { vehicle_id: id, position: coords(vehicle.local(position)) }),
            (Some(id), under) if under != Some(id) && !arriving =>
                at_rest(id).map(|_| NetCommand::GetOffVehicle { vehicle_id: id, position: coords(position) }),
            _ => None,
        };
        if let Some(command) = command {
            self.boarding.wait = ASK_AGAIN;
            self.boarding.onward = dest.filter(|_| !stuck);
            commands.push(command);
        }
        commands
    }
}

/// The place reported to the server: aboard, it is the one on the ship.
pub fn validate_command(world: &World, position: Vec3, heading: i32) -> NetCommand {
    let ship = world.me.as_ref().and_then(|me| me.vehicle).and_then(|id| world.vehicles.get(&id).map(|vehicle| (id, vehicle)));
    match ship {
        Some((vehicle_id, vehicle)) => NetCommand::ValidateInVehicle { vehicle_id, position: vehicle.local(position).to_array().map(|v| v as i32), heading },
        None => NetCommand::Validate { position: position.to_array().map(|v| v as i32), heading },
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

    fn on(vehicle: Option<i32>) -> impl FnMut(Vec3, Vec3) -> Option<Floor> {
        move |from, _| Some(Floor { z: from.z - 100.0, vehicle })
    }

    fn move_to(world: &World, to: Vec3) -> NetCommand {
        NetCommand::MoveTo { target: coords(to), origin: coords(world.me.as_ref().unwrap().position) }
    }

    #[test]
    fn a_step_towards_the_deck_boards_and_every_other_move_ashore_stays_as_it_was() {
        let dock = Vec3::new(-96622.0, 261160.0, -3623.0);
        let mut world = world_at(dock);
        let mut ferries = Ferries::default();
        let ship = world.vehicles[&ID];
        let command = move_to(&world, ship.position);
        assert_eq!(ferries.move_command(&world, command.clone(), false, on(None)), command);
        assert_eq!(ferries.move_command(&world, command.clone(), false, |_, _| None), command);
        let NetCommand::MoveToInVehicle { vehicle_id: ID, local_target, local_origin } = ferries.move_command(&world, command.clone(), false, on(Some(ID))) else { panic!() };
        assert_eq!(&local_target[..2], [0, 0]);
        assert_eq!(local_origin, coords(ship.local(dock)));
        // held keys point far past the deck
        assert!(matches!(ferries.move_command(&world, move_to(&world, dock + Vec3::Y * 5000.0), true, on(Some(ID))), NetCommand::MoveToInVehicle { .. }));
        // not from afar, not once it sails, and nothing looks for a floor without a ship
        world.me.as_mut().unwrap().position.y -= 2000.0;
        assert_eq!(ferries.move_command(&world, command.clone(), false, |_, _| panic!()), command);
        world.me.as_mut().unwrap().position = dock;
        world.apply_world(&departure([-121385, 261660]));
        assert_eq!(ferries.move_command(&world, command.clone(), false, |_, _| panic!()), command);
        world.vehicles.clear();
        assert_eq!(ferries.move_command(&world, command.clone(), false, |_, _| panic!()), command);
        assert!(ferries.step(&mut world, 0.1, |_, _| panic!()).is_empty());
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
            NetCommand::MoveToInVehicle { vehicle_id: ID, local_target: [50, 100, _], local_origin: [10, -200, 0] }));
        let heading = world.me.as_ref().unwrap().heading;
        let stop = move_to(&world, place);
        assert_eq!(ferries.move_command(&world, stop, true, on(None)), NetCommand::CannotMoveAnymoreInVehicle { vehicle_id: ID, position: [10, -200, 0], heading });
        assert!(matches!(validate_command(&world, place, 7), NetCommand::ValidateInVehicle { vehicle_id: ID, heading: 7, .. }));
        world.me.as_mut().unwrap().vehicle = None;
        assert_eq!(validate_command(&world, Vec3::new(1.9, 2.0, -3.9), 7), NetCommand::Validate { position: [1, 2, -3], heading: 7 });
    }

    #[test]
    fn whoever_stands_on_a_deck_asks_to_board_and_on_the_pier_to_leave() {
        let mut world = world_at(Vec3::from(DOCK.map(|v| v as f32)));
        let mut ferries = Ferries::default();
        let place = world.me.as_ref().unwrap().position;
        assert!(ferries.step(&mut world, 0.1, on(None)).is_empty());
        assert_eq!(ferries.step(&mut world, 0.1, on(Some(ID))), [NetCommand::GetOnVehicle { vehicle_id: ID, position: [0; 3] }]);
        assert!(ferries.step(&mut world, 0.1, on(Some(ID))).is_empty(), "one question at a time");
        assert_eq!(ferries.step(&mut world, ASK_AGAIN, on(Some(ID))).len(), 1);
        world.apply_world(&WorldEvent::GetOnVehicle(VehicleBoarding { object_id: 1, vehicle_id: ID, x: 0, y: 0, z: 0 }));
        assert!(ferries.step(&mut world, 0.1, on(Some(ID))).is_empty());
        // on the way ashore the walk goes on after the answer
        let onward = place + Vec3::Y * -300.0;
        world.me.as_mut().unwrap().dest = Some(onward);
        assert_eq!(ferries.step(&mut world, 0.1, on(None)), [NetCommand::GetOffVehicle { vehicle_id: ID, position: DOCK }]);
        world.apply_world(&WorldEvent::GetOffVehicle(VehicleBoarding { object_id: 1, vehicle_id: ID, x: DOCK[0], y: DOCK[1], z: DOCK[2] }));
        assert_eq!(ferries.step(&mut world, 0.1, on(None)), [move_to(&world, onward)]);
        assert_eq!(world.me.as_ref().unwrap().dest, Some(onward));
        // under way there is no way off
        world.me.as_mut().unwrap().vehicle = Some(ID);
        world.apply_world(&departure([-121385, 261660]));
        assert!(ferries.step(&mut world, 5.0, on(None)).is_empty());
    }

    /// The real pier, deck and sea. Boards with a click, sails, turns, walks about on the deck and goes ashore again.
    #[test]
    #[ignore]
    fn a_passenger_boards_at_talking_island_sails_on_the_deck_and_goes_ashore() {
        let root = std::path::PathBuf::from(std::env::var_os("KILLER_CLIENT_DIR").expect("KILLER_CLIENT_DIR"));
        let mut client = Client::open(&root).unwrap();
        let options = killer_assets::options::ClientOptions::load(&mut client).unwrap();
        let views: Vec<View> = ["17_25", "16_25"].map(|name| View { name: name.into(), level: Arc::new(client.load_level(name).unwrap().level), poses: Default::default() }).into();
        let mut resources = Resources::default();
        let mut ferries = Ferries::default();
        let mut world = world_at(Vec3::ZERO);
        let ship = world.vehicles[&ID];
        let built = build(&mut client, &mut resources, &Request { vehicle_id: ID, main_tile: "17_25".into(), clipping: options.clipping, placement: placement(&ship), views: views.iter().map(|view| View { name: view.name.clone(), level: view.level.clone(), poses: Default::default() }).collect() }).unwrap();
        assert!(built.tile.is_empty() && built.draws.len() > 20, "{}", built.draws.len());
        ferries.ships.insert(ID, Ship { solid: true, ..Ship::default() });
        let floor = |client: &mut Client, resources: &mut Resources, spawned: &[Spawned], at: Vec3| floor_between(client, resources, &views, spawned, at + Vec3::Z * 60.0, at - Vec3::Z * 250.0);
        // the entrance and the pier in front of it
        let deck = Vec3::new(-96622.0 - 140.0, 261660.0, -3640.0);
        let hit = floor(&mut client, &mut resources, &ferries.colliders(&world), deck).unwrap();
        assert_eq!(hit.vehicle, Some(ID));
        let pier = (0..60).map(|step| deck - Vec3::Y * (250.0 + step as f32 * 10.0))
            .find(|at| (0..5).all(|n| floor(&mut client, &mut resources, &ferries.colliders(&world), *at - Vec3::Y * (n as f32 * 10.0)).is_some_and(|hit| hit.vehicle.is_none() && hit.z > -3700.0)))
            .expect("pier") - Vec3::Y * 40.0;
        let z = floor(&mut client, &mut resources, &[], pier).unwrap().z;
        world.me.as_mut().unwrap().position = pier.with_z(z + 25.0);
        println!("pier {pier} floor {z}, deck {hit:?}");
        let state = std::cell::RefCell::new(WalkState::default());
        let mut now = 0.0;
        let mut run = |world: &mut World, ferries: &mut Ferries, client: &mut Client, resources: &mut Resources, seconds: f32| {
            for _ in 0..(seconds * 30.0) as i32 {
                let dt = 1.0 / 30.0;
                now += dt;
                world.tick_vehicles(dt);
                let before = state.borrow().snapshot(world);
                world.tick(dt);
                let spawned = ferries.colliders(world);
                let (_, error) = walk_entities(client, resources, &mut state.borrow_mut(), world, Frame { before: &before, views: &views, spawned: &spawned, dt, options: &options });
                assert_eq!(error, None);
                let calls = std::mem::take(&mut state.borrow_mut().calls);
                crate::walk_world::controller_commands(world, &calls);
                for command in ferries.step(world, dt, |from, to| floor_between(client, resources, &views, &spawned, from, to)) {
                    println!("{now:.1} s: {command:?} at {}", world.me.as_ref().unwrap().position);
                    answer(world, &command);
                }
            }
        };
        let mut go = |world: &mut World, ferries: &mut Ferries, client: &mut Client, resources: &mut Resources, to: Vec3| {
            let spawned = ferries.colliders(world);
            let command = ferries.move_command(world, move_to(world, to), false, |from, to| floor_between(client, resources, &views, &spawned, from, to));
            println!("go: {command:?}");
            world.walk_ahead(to);
            answer(world, &command);
        };
        // stands on the deck, not in or above it
        let stands = |world: &World, client: &mut Client, resources: &mut Resources, spawned: &[Spawned], what: &str| {
            let me = world.me.as_ref().unwrap();
            let under = floor_between(client, resources, &views, spawned, me.position, me.position - Vec3::Z * 60.0);
            println!("{what}: {} local {} on {under:?}", me.position, world.vehicles[&ID].local(me.position));
            assert_eq!(under.and_then(|floor| floor.vehicle), Some(ID), "{what}");
            assert_eq!(me.vehicle, Some(ID), "{what}");
        };
        run(&mut world, &mut ferries, &mut client, &mut resources, 1.0);
        // past the entrance, into the water between the ship and the pier: boards for the server at first, and is let off again
        world.me.as_mut().unwrap().position -= Vec3::X * 200.0;
        go(&mut world, &mut ferries, &mut client, &mut resources, deck - Vec3::X * 200.0);
        assert_eq!(world.me.as_ref().unwrap().vehicle, Some(ID));
        run(&mut world, &mut ferries, &mut client, &mut resources, 6.0);
        println!("beside the ship: {}", world.me.as_ref().unwrap().position);
        assert_eq!(world.me.as_ref().unwrap().vehicle, None);
        let me = world.me.as_mut().unwrap();
        (me.position, me.dest, me.swimming) = (pier.with_z(z + 25.0), None, false);
        state.borrow_mut().forget(1);
        run(&mut world, &mut ferries, &mut client, &mut resources, 1.0);
        go(&mut world, &mut ferries, &mut client, &mut resources, deck);
        run(&mut world, &mut ferries, &mut client, &mut resources, 12.0);
        let solid = ferries.colliders(&world);
        stands(&world, &mut client, &mut resources, &solid, "boarded");
        let local = world.vehicles[&ID].local(world.me.as_ref().unwrap().position);
        // off to the west, over the edge of the map tile
        world.apply_world(&departure([-103000, 261660]));
        run(&mut world, &mut ferries, &mut client, &mut resources, 44.0);
        let solid = ferries.colliders(&world);
        stands(&world, &mut client, &mut resources, &solid, "under way");
        let still = world.vehicles[&ID].local(world.me.as_ref().unwrap().position);
        assert!(still.distance(local) < 2.0, "slid from {local} to {still}");
        // walks forward while she turns north
        world.apply_world(&departure([-103000, 255000]));
        let forward = world.vehicles[&ID].world(local - Vec3::Y * 150.0);
        go(&mut world, &mut ferries, &mut client, &mut resources, forward);
        run(&mut world, &mut ferries, &mut client, &mut resources, 25.0);
        let solid = ferries.colliders(&world);
        stands(&world, &mut client, &mut resources, &solid, "after a turn");
        let walked = world.vehicles[&ID].local(world.me.as_ref().unwrap().position);
        assert!((walked - (local - Vec3::Y * 150.0)).truncate().length() < 15.0, "{walked}");
        // walks over the side as far as the railing lets them, and does not fall into the sea
        let over = world.vehicles[&ID].world(walked + Vec3::X * 900.0);
        go(&mut world, &mut ferries, &mut client, &mut resources, over);
        run(&mut world, &mut ferries, &mut client, &mut resources, 8.0);
        assert!(world.vehicles[&ID].local(world.me.as_ref().unwrap().position).z > -60.0, "fell overboard");
        // back at the pier, and ashore
        world.apply_world(&info());
        world.me.as_mut().unwrap().position = world.vehicles[&ID].world(local);
        run(&mut world, &mut ferries, &mut client, &mut resources, 1.0);
        go(&mut world, &mut ferries, &mut client, &mut resources, pier.with_z(z));
        run(&mut world, &mut ferries, &mut client, &mut resources, 12.0);
        let me = world.me.as_ref().unwrap();
        assert_eq!(me.vehicle, None, "{}", me.position);
        assert!((me.position - pier).truncate().length() < 15.0, "{}", me.position);
    }

    /// As the server answers.
    fn answer(world: &mut World, command: &NetCommand) {
        let event = match *command {
            NetCommand::GetOnVehicle { vehicle_id, position: [x, y, z] } => WorldEvent::GetOnVehicle(VehicleBoarding { object_id: 1, vehicle_id, x, y, z }),
            NetCommand::GetOffVehicle { vehicle_id, position: [x, y, z] } => WorldEvent::GetOffVehicle(VehicleBoarding { object_id: 1, vehicle_id, x, y, z }),
            NetCommand::MoveToInVehicle { vehicle_id, local_target: to, local_origin: at } => WorldEvent::MoveToLocationInVehicle(l2_net::game::MoveToLocationInVehicle {
                object_id: 1, vehicle_id, to_x: to[0], to_y: to[1], to_z: to[2], x: at[0], y: at[1], z: at[2] }),
            _ => return,
        };
        world.apply_world(&event);
    }
}
