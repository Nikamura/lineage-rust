use crate::background::Background;
use crate::characters::{self, ArrowModel, ArrowSpawn, AppearanceKey, CharacterCache, TransientSpawn, WorldSpawn};
use crate::effect_library::{EffectLibrary, PROJECTILE_DEFAULT_ACC_SPEED};
use killer_assets::{projectile::Projectile, characters::CharacterMesh, client::Client, options::ClientOptions, pawn::PawnEffect, textures::{BankSource, TextureBank}};
use killer_platform::deferred_io::Ticket;
use killer_platform::time::Instant;
use killer_render::renderer::{Renderer, EffectId, EffectPlacement};
use killer_render::skinned::{CharacterId, CharacterInstance};
use killer_world::World;
use killer_world::enter_event::EnterEffect;
use std::collections::HashMap;
use std::task::Poll;
use std::time::Duration;

/// How late an effect may start when its files were not there in time. One that comes later belongs to a spell that is
/// over. An effect that lasts starts whenever it can.
const LATEST_START: Duration = Duration::from_secs(1);

/// What still waits for the files of its effect, and since when.
struct Waiting<T>(Vec<(T, Instant)>);

impl<T> Default for Waiting<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Waiting<T> {
    /// Everything that wants to start in this frame. What still has to wait goes back into the list.
    fn take_with(&mut self, fresh: impl IntoIterator<Item = T>) -> Vec<(T, Instant)> {
        let now = Instant::now();
        let mut all = std::mem::take(&mut self.0);
        all.extend(fresh.into_iter().map(|spawn| (spawn, now)));
        all
    }
}

#[derive(Default)]
pub struct Effects {
    pub library: EffectLibrary,
    waiting: Waiting<TransientSpawn>,
    waiting_camera: Waiting<String>,
    waiting_world: Waiting<WorldSpawn>,
    waiting_enter: Waiting<EnterEffect>,
    waiting_arrows: Vec<ArrowSpawn>,
    waiting_firecrackers: Vec<i32>,
    weapons: HashMap<(i32, usize), (AppearanceKey, EffectId)>,
    active: HashMap<u64, EffectId>,
    spawned: HashMap<u64, TransientSpawn>,
    respawn: Vec<TransientSpawn>,
    loose: Vec<(EffectId, characters::EffectModifiers)>,
    camera: Vec<EffectId>,
    viewer: Option<(glam::Vec3, [i32; 3], u8)>,
    flights: Vec<Flight>,
    arrow_meshes: Background<ArrowModel, ArrowMesh>,
    arrow_bank: TextureBank,
    arrows: Vec<ArrowFlight>,
    firecrackers: Vec<Firecracker>,
    enter_events: Vec<EffectId>,
    quest_arrow: Option<EffectId>,
}

pub const BANK_TRIM_BYTES: usize = 128 * 1024 * 1024;

impl Effects {
    pub fn trim_banks(&mut self) -> usize {
        self.library.trim_over(BANK_TRIM_BYTES) + self.arrow_bank.trim_over(BANK_TRIM_BYTES)
    }
}

const FIRECRACKER_SEED: &str = "LineageEffect.e_u519_fireseed_";
const FIRECRACKER_BOOM: &str = "LineageEffect.e_u519_firecracker_";
const FIRECRACKER_ROCKETS: usize = 8;
const FIRECRACKER_ACCELERATION: f32 = -200.0;
const FIRECRACKER_MAX_RISE: f32 = 4.0;

struct Rocket {
    start: f32,
    speed: f32,
    ceiling: f32,
    offset: glam::Vec3,
    class: usize,
    rise_from: f32,
    z: f32,
    yaw: i32,
    effect: Option<EffectId>,
    done: bool,
}

struct Firecracker {
    owner: i32,
    origin: Option<glam::Vec3>,
    elapsed: f32,
    count: usize,
    rockets: Vec<Rocket>,
}

impl Firecracker {
    fn new(owner: i32, mut rand: impl FnMut() -> i32) -> Self {
        let count = (3 + rand() % 3) as usize;
        let rockets = (0..FIRECRACKER_ROCKETS)
            .map(|_| {
                let start = (rand() % 5) as f32 * 0.4;
                let speed = (rand() % 50 + 200) as f32;
                let ceiling = (rand() % 15 + 20) as f32 * 4.5;
                let x = ((rand() % 7) * 8 - 24) as f32;
                let y = ((rand() % 7) * 8 - 24) as f32;
                let class = (rand() % 4) as usize;
                Rocket { start, speed, ceiling, offset: glam::Vec3::new(x, y, 0.0), class, rise_from: 0.0, z: 0.0, yaw: 0, effect: None, done: false }
            })
            .collect();
        Self { owner, origin: None, elapsed: 0.0, count, rockets }
    }
}

const ARROW_CLASS: &str = "LineageEffect.NArrow";

struct ArrowMesh {
    id: CharacterId,
    mesh: CharacterMesh,
}

struct ArrowFlight {
    model: ArrowModel,
    projectile: Projectile,
    attacker: i32,
    light: bool,
    victim: i32,
    scale: f32,
    effects: Vec<crate::characters::WorldSpawn>,
    launched: bool,
    hit: killer_world::anim::Hit,
    victim_pawn: bool,
    curvature: i32,
}

/// The drain orbs: spawned on the victim with the caster as owner, so they fly back to the caster.
const MOVER_PROJECTILES: [&str; 3] = ["LineageEffect.m_u003_b", "LineageEffect.s_u019_c", "LineageEffect.s_u020_c"];

/// How a projectile looks. It flies and hits the same while the files of its effect are on their way.
enum Look {
    Waiting { class: String, modifiers: characters::EffectModifiers },
    Shown(EffectId),
}

impl Look {
    fn shown(&self) -> Option<EffectId> {
        match self {
            Look::Waiting { .. } => None,
            Look::Shown(effect) => Some(*effect),
        }
    }
}

struct Flight {
    projectile: Projectile,
    look: Look,
    shot: crate::characters::ProjectileSpawn,
    target: i32,
    explodes: bool,
    zone: u8,
    launched: bool,
}

fn flight_course(class: &str, shot: &crate::characters::ProjectileSpawn) -> (i32, bool) {
    if MOVER_PROJECTILES.iter().any(|mover| mover.eq_ignore_ascii_case(class)) { (shot.caster, false) } else { (shot.target, true) }
}

fn target_point(cache: &CharacterCache, world: &World, object_id: i32) -> Option<glam::Vec3> {
    cache.effect_target(object_id).or_else(|| {
        let entity = world.me.iter().find(|me| me.object_id == object_id).or_else(|| world.entities.get(&object_id))?;
        Some(entity.position + glam::Vec3::Z * (entity.collision_height * 0.5))
    })
}

impl Effects {
    pub fn arrow_instances(&self, view: &impl crate::items::Geometry) -> Vec<CharacterInstance> {
        use killer_assets::scene::actor_lighting::{Bounds, Query};
        self.arrows
            .iter()
            .filter(|flight| flight.launched)
            .filter_map(|flight| {
                let arrow = self.arrow_meshes.held(&flight.model)?;
                let position = flight.projectile.location;
                let world = killer_assets::collision::transform::actor(
                    ue2_level::Placement { location: position.to_array(), rotation: flight.projectile.rotation },
                    [flight.scale, 1.0, 1.0],
                    [0.0; 3],
                ) * arrow.mesh.local;
                let bounds = Bounds::transformed(arrow.mesh.bounding_box, world);
                let center = world.transform_point3(glam::Vec3::from_slice(&arrow.mesh.bounding_sphere[..3]));
                let radius = arrow.mesh.bounding_sphere[3] * arrow.mesh.scale.abs().max_element();
                let lighting = view.actor_lighting(Query { position, center, radius, bounds });
                Some(CharacterInstance {
                    overlay: [0.0; 4],
                    actor_id: 0,
                    actor_position: position,
                    collision_height: 0.0,
                    shadow_caster: false,
                    light_sphere: [center.x, center.y, center.z, radius],
                    mesh: arrow.id,
                    world,
                    palette: vec![glam::Mat4::IDENTITY; arrow.mesh.bones.len()].into(),
                    zone: view.zone_at(position),
                    lights: lighting.lights,
                    pawn_lights: Vec::new(),
                    ambient: lighting.ambient,
                    sun_affect: lighting.sun_affect,
                })
            })
            .collect()
    }

    fn spawn_arrows(&mut self, renderer: &mut Renderer, cache: &mut CharacterCache, client: &mut Client) {
        let Self { arrow_meshes, arrow_bank, .. } = self;
        arrow_meshes.poll(|model| read_arrow(client, renderer, arrow_bank, model));
        let mut spawns = std::mem::take(&mut self.waiting_arrows);
        spawns.extend(cache.take_arrow_spawns());
        if spawns.is_empty() {
            return;
        }
        let Poll::Ready(class) = self.library.class(client, ARROW_CLASS) else {
            self.waiting_arrows = spawns;
            return;
        };
        let (acc_speed, directional) = class.map_or((PROJECTILE_DEFAULT_ACC_SPEED, false), |class| (class.acc_speed, class.directional));
        for spawn in spawns {
            let Self { arrow_meshes, arrow_bank, .. } = self;
            let mesh = spawn.model.as_ref().map(|model| arrow_meshes.get(model, |model| read_arrow(client, renderer, arrow_bank, model)).map(|mesh| mesh.is_some()));
            let (Some(model), Some(Poll::Pending | Poll::Ready(true))) = (spawn.model, mesh) else {
                log::warn!("flecha de {}: sem modelo do item", spawn.attacker);
                for effect in spawn.effects {
                    cache.push_world_spawn(effect);
                }
                cache.push_arrow_impact(spawn.victim, spawn.hit);
                if spawn.victim_pawn && characters::arrow_damage_act(spawn.hit, true) {
                    cache.attacked(spawn.victim);
                }
                continue;
            };
            self.arrows.push(ArrowFlight {
                model,
                projectile: Projectile::new(spawn.start, [0; 3], acc_speed, directional),
                attacker: spawn.attacker,
                light: spawn.light,
                victim: spawn.victim,
                scale: spawn.scale,
                effects: spawn.effects,
                launched: false,
                hit: spawn.hit,
                victim_pawn: spawn.victim_pawn,
                curvature: spawn.curvature,
            });
        }
    }

    fn fly_arrows(&mut self, cache: &mut CharacterCache, world: &World, dt: f32) {
        let mut arrived = Vec::new();
        let mut lights = Vec::new();
        let mut struck = Vec::new();
        let mut impacts = Vec::new();
        self.arrows.retain_mut(|flight| {
            let Some(point) = target_point(cache, world, flight.victim) else { return false };
            if !flight.launched {
                if flight.curvature > 0 {
                    flight.projectile.prepare_interpolation(flight.curvature, point - flight.projectile.location);
                }
                flight.projectile.launch(point);
                flight.launched = true;
            }
            if flight.projectile.tick(dt, point).is_some() {
                impacts.push((flight.attacker, flight.victim, flight.hit));
                arrived.append(&mut flight.effects);
                if flight.victim_pawn {
                    struck.push((flight.attacker, flight.victim, flight.hit));
                }
                if flight.light {
                    lights.push((flight.attacker, flight.victim));
                }
                return false;
            }
            true
        });
        for effect in arrived {
            cache.push_world_spawn(effect);
        }
        let find = |id: i32| world.me.iter().find(|me| me.object_id == id).or_else(|| world.entities.get(&id));
        for (attacker, victim, hit) in impacts {
            if find(attacker).is_some_and(|entity| characters::is_pawn(&entity.kind)) {
                cache.push_arrow_impact(victim, hit);
            }
        }
        for (attacker, victim, hit) in struck {
            let attacker_pawn = find(attacker).is_some_and(|entity| characters::is_pawn(&entity.kind));
            if characters::arrow_damage_act(hit, attacker_pawn) {
                cache.attacked(victim);
            }
        }
        for (attacker, victim) in lights {
            let (Some(attacker), Some(victim)) = (find(attacker), find(victim)) else { continue };
            if characters::is_pawn(&attacker.kind) && characters::is_pawn(&victim.kind) {
                characters::add_hit_light(cache.pawn_lights_mut(victim.object_id), attacker.position, victim.position, victim.collision_radius);
            }
        }
    }

    pub fn fly(&mut self, renderer: &mut Renderer, cache: &mut CharacterCache, world: &World, dt: f32) {
        self.fly_arrows(cache, world, dt);
        let mut arrivals = Vec::new();
        self.flights.retain_mut(|flight| {
            let shown = flight.look.shown();
            let Some(point) = target_point(cache, world, flight.target) else {
                if let Some(effect) = shown {
                    renderer.remove_effect(effect);
                }
                return false;
            };
            if !flight.launched {
                flight.projectile.launch(point);
                flight.launched = true;
            }
            let hit = flight.projectile.tick(dt, point);
            if let Some(effect) = shown {
                renderer.place_effect(
                    effect,
                    EffectPlacement { location: flight.projectile.location, rotation: flight.projectile.rotation, zone: flight.zone, visible: true },
                );
            }
            if let Some(hit) = &hit
                && flight.explodes
            {
                arrivals.push(crate::characters::Arrival { shot: flight.shot.clone(), location: flight.projectile.location, rotation: flight.projectile.rotation, normal: hit.normal });
            }
            if hit.is_none() && shown.is_none_or(|effect| !renderer.effect_finished(effect)) {
                return true;
            }
            if let Some(effect) = shown {
                renderer.remove_effect(effect);
            }
            false
        });
        for arrival in arrivals {
            cache.push_arrival(arrival);
        }
    }

    pub fn firecrackers(&mut self, renderer: &mut Renderer, cache: &mut CharacterCache, client: &mut Client, world: &mut World, options: &ClientOptions, dt: f32) {
        self.start_firecrackers(cache, client, world, options);
        self.launch_firecrackers(renderer, cache, client, world, options, dt);
    }

    pub fn enter_events(&mut self, renderer: &mut Renderer, client: &mut Client, world: &mut World, options: &ClientOptions) {
        self.enter_events.retain(|id| {
            let finished = renderer.effect_finished(*id);
            if finished {
                renderer.remove_effect(*id);
            }
            !finished
        });
        for (spawn, since) in self.waiting_enter.take_with(world.effects.take_enter_effects()) {
            if self.too_late(client, &spawn.class, since) {
                continue;
            }
            match self.library.start(renderer, client, options, &spawn.class, |definition| killer_assets::weapon_effects::set_size_scale(definition, spawn.scale)) {
                Poll::Pending => self.waiting_enter.0.push((spawn, since)),
                Poll::Ready(None) => {}
                Poll::Ready(Some(id)) => {
                    renderer.place_effect(id, EffectPlacement { location: glam::Vec3::from(spawn.location), rotation: [0, spawn.yaw, 0], zone: 0, visible: true });
                    self.enter_events.push(id);
                }
            }
        }
    }

    fn start_firecrackers(&mut self, cache: &mut CharacterCache, client: &mut Client, world: &mut World, options: &ClientOptions) {
        let mut owners = std::mem::take(&mut self.waiting_firecrackers);
        owners.extend(world.effects.take_firecrackers());
        owners.retain(|owner| world.entity(*owner).is_some());
        if owners.is_empty() {
            return;
        }
        // Every rocket has to be there before the first one flies.
        let rockets: Vec<Poll<bool>> = [FIRECRACKER_SEED, FIRECRACKER_BOOM]
            .iter()
            .flat_map(|class| (0..4).map(move |i| format!("{class}{i}")))
            .map(|class| self.library.asset(client, options, &class).map(|asset| asset.is_some()))
            .collect();
        if rockets.contains(&Poll::Pending) {
            self.waiting_firecrackers = owners;
        } else if rockets.iter().all(|rocket| *rocket == Poll::Ready(true)) {
            self.firecrackers.extend(owners.into_iter().map(|owner| Firecracker::new(owner, || cache.crt_rand())));
        }
    }

    fn launch_firecrackers(&mut self, renderer: &mut Renderer, cache: &mut CharacterCache, client: &mut Client, world: &World, options: &ClientOptions, dt: f32) {
        let mut firecrackers = std::mem::take(&mut self.firecrackers);
        firecrackers.retain_mut(|show| {
            let Some(owner) = world.me.as_ref().filter(|me| me.object_id == show.owner).or_else(|| world.entity(show.owner)) else {
                for effect in show.rockets.iter().filter_map(|rocket| rocket.effect) {
                    renderer.remove_effect(effect);
                }
                return false;
            };
            let origin = *show.origin.get_or_insert(owner.position);
            let height = owner.collision_height;
            show.elapsed += dt;
            for rocket in show.rockets.iter_mut().take(show.count).filter(|rocket| !rocket.done) {
                match rocket.effect {
                    None if show.elapsed >= rocket.start => {
                        let position = origin + rocket.offset;
                        let id = match self.library.start(renderer, client, options, &format!("{FIRECRACKER_SEED}{}", rocket.class), |_| {}) {
                            Poll::Pending => continue,
                            Poll::Ready(None) => {
                                rocket.done = true;
                                continue;
                            }
                            Poll::Ready(Some(id)) => id,
                        };
                        let yaw = cache.crt_rand() & 0xffff;
                        rocket.yaw = yaw;
                        rocket.rise_from = position.z + height;
                        rocket.z = position.z;
                        rocket.ceiling += rocket.rise_from;
                        renderer.place_effect(id, EffectPlacement { location: position, rotation: [0, yaw, 0], zone: 0, visible: true });
                        rocket.effect = Some(id);
                    }
                    Some(id) => {
                        let t = show.elapsed - rocket.start;
                        let position = origin + rocket.offset;
                        if rocket.z < rocket.ceiling && FIRECRACKER_ACCELERATION * t + rocket.speed >= 0.0 && t < FIRECRACKER_MAX_RISE {
                            rocket.z = 0.5 * FIRECRACKER_ACCELERATION * t * t + rocket.speed * t + rocket.rise_from;
                            renderer.place_effect(id, EffectPlacement { location: glam::Vec3::new(position.x, position.y, rocket.z), rotation: [0, rocket.yaw, 0], zone: 0, visible: true });
                        } else {
                            renderer.remove_effect(id);
                            if let Poll::Ready(Some(boom)) = self.library.start(renderer, client, options, &format!("{FIRECRACKER_BOOM}{}", rocket.class), |_| {}) {
                                renderer.place_effect(boom, EffectPlacement { location: glam::Vec3::new(position.x, position.y, rocket.z), rotation: [0, 0, 0], zone: 0, visible: true });
                                self.loose.push((boom, Default::default()));
                            }
                            rocket.done = true;
                        }
                    }
                    None => {}
                }
            }
            !show.rockets.iter().take(show.count).all(|rocket| rocket.done)
        });
        self.firecrackers = firecrackers;
    }

    /// Whether an effect that was asked for at `since` has to be left out.
    pub fn too_late(&mut self, client: &mut Client, class: &str, since: Instant) -> bool {
        since.elapsed() > LATEST_START && matches!(self.library.class(client, class), Poll::Ready(Some(class)) if !class.lasting)
    }

    pub fn sync(&mut self, renderer: &mut Renderer, cache: &mut CharacterCache, client: &mut Client, world: &World, options: &ClientOptions) {
        self.library.poll(client, options);
        self.spawn_arrows(renderer, cache, client);
        sync_weapon_effects(renderer, cache, &mut self.weapons, client, world);
        sync_transients(renderer, cache, self, client, world, options);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn quest_arrow(&mut self, renderer: &mut Renderer, cache: &mut CharacterCache, client: &mut Client, world: &mut World, options: &ClientOptions, arrow_option: bool, zone: u8) {
        use crate::quest_arrow::{ARRIVAL_CLASS, ARRIVAL_PHYSICS, ARROW_CLASS, Frame, frame};
        let Some(me) = world.me.as_ref().filter(|_| !world.observer.ctrl_observer) else { return };
        let radar = &world.windows.radar;
        let target = glam::Vec3::from(radar.target.unwrap_or_default());
        let step = frame(radar.enabled && arrow_option, self.quest_arrow.is_some(), me.position, me.collision_height, target);
        let owner = characters::entity_key(me).map(|key| (me.object_id, key));
        match step {
            Frame::Idle => {}
            Frame::Spawn { location } => {
                if let Poll::Ready(Some(id)) = self.library.start(renderer, client, options, ARROW_CLASS, |_| {}) {
                    renderer.place_effect(id, EffectPlacement { location, rotation: [0; 3], zone, visible: true });
                    self.quest_arrow = Some(id);
                }
            }
            Frame::Place { location, rotation, arrived } => {
                if let Some(id) = self.quest_arrow {
                    renderer.place_effect(id, EffectPlacement { location, rotation, zone, visible: true });
                }
                if arrived {
                    world.windows.radar.apply_control(2, 0, [0; 3]);
                }
            }
            Frame::Despawn { burst, pre_pivot } => {
                if let Some(id) = self.quest_arrow.take() {
                    renderer.remove_effect(id);
                }
                let same_rotation = matches!(self.library.class(client, ARRIVAL_CLASS), Poll::Ready(Some(class)) if class.trailer.same_rotation);
                cache.push_world_spawn(characters::WorldSpawn {
                    class: ARRIVAL_CLASS.to_owned(),
                    location: burst,
                    rotation: [0; 3],
                    zone,
                    modifiers: characters::EffectModifiers::default(),
                    owner: owner.map(|(object_id, key)| characters::OwnerSpawn { object_id, key, relative: false, pre_pivot }),
                    projectile: None,
                    trailer_physics: Some((ARRIVAL_PHYSICS, true, same_rotation)),
                });
            }
        }
    }

    pub fn set_viewer(&mut self, eye: glam::Vec3, rotation: [i32; 3], zone: u8) {
        self.viewer = Some((eye, rotation, zone));
    }

    pub fn clear(&mut self, renderer: &mut Renderer) {
        for effect in self.flights.drain(..).filter_map(|flight| flight.look.shown()) {renderer.remove_effect(effect);}
        self.arrows.clear();
        for id in self.camera.drain(..) {renderer.remove_effect(id);}
        for (_, (_, id)) in self.weapons.drain() {renderer.remove_effect(id);}
        for (handle, id) in self.active.drain() {
            renderer.remove_effect(id);
            if let Some(spawn) = self.spawned.remove(&handle) {
                self.respawn.push(spawn);
            }
        }
        self.spawned.clear();
        self.respawn.extend(self.waiting.0.drain(..).map(|(spawn, _)| spawn));
        self.waiting_camera.0.clear();
        self.waiting_world.0.clear();
        self.waiting_enter.0.clear();
        self.waiting_arrows.clear();
        self.waiting_firecrackers.clear();
        for (id, _) in self.loose.drain(..) {renderer.remove_effect(id);}
        if let Some(id) = self.quest_arrow.take() {renderer.remove_effect(id);}
        self.library.clear();
    }
}

fn sync_weapon_effects(renderer: &mut Renderer, cache: &mut CharacterCache, active: &mut HashMap<(i32, usize), (AppearanceKey, EffectId)>, client: &mut Client, world: &World) {
    let frames = cache.take_effect_frames();
    let mut seen = std::collections::HashSet::new();
    for frame in frames {
        let slot = (frame.object_id, frame.index);
        seen.insert(slot);
        if let Some((key, id)) = active.get(&slot).copied()
            && key != frame.key
        {
            renderer.remove_effect(id);
            active.remove(&slot);
        }
        if let std::collections::hash_map::Entry::Vacant(vacant) = active.entry(slot) {
            let Some(character) = cache.loaded_mut(frame.key) else { continue };
            let Some(loaded) = character.effect(frame.index) else { continue };
            let mut asset = loaded.asset.clone();
            match &loaded.effect {
                PawnEffect::Weapon(weapon) => killer_assets::weapon_effects::apply_weapon_scale(&mut asset.definition, weapon, frame.weapon_scale),
                PawnEffect::HeroAura => killer_assets::weapon_effects::set_size_scale(&mut asset.definition, frame.collision_radius * killer_assets::weapon_effects::HERO_AURA_SIZE_PER_RADIUS),
                // The class emitter keeps the size its exporter gave it: no pawn scaling.
                PawnEffect::Class => {},
            }
            let id = renderer.add_effect(&asset, &mut BankSource { bank: &mut character.effect_bank, catalog: client.catalog() });
            vacant.insert((frame.key, id));
        }
        if let Some((_, id)) = active.get(&slot) {
            renderer.place_effect(*id, EffectPlacement { location: frame.location, rotation: frame.rotation, zone: frame.zone, visible: frame.visible });
        }
    }
    active.retain(|slot, (key, id)| {
        if seen.contains(slot) {
            return true;
        }
        let entity = world.me.iter().find(|me| me.object_id == slot.0).or_else(|| world.entities.get(&slot.0));
        if entity.and_then(characters::entity_key) == Some(*key) {
            renderer.set_effect_visible(*id, false);
            true
        } else {
            renderer.remove_effect(*id);
            false
        }
    });
}

fn read_arrow(client: &mut Client, renderer: &mut Renderer, bank: &mut TextureBank, model: &ArrowModel) -> Result<Option<ArrowMesh>, Ticket> {
    let part = killer_assets::pawn::Part::new(&model.mesh, model.texture.iter().cloned().collect());
    let mut read = TextureBank::new();
    let mesh = client.attempt(|client| {
        let mesh = killer_assets::characters::load_part(client, &part)?;
        for path in mesh.sections.iter().flat_map(|section| section.material.texture_paths()) {
            read.texture(client.catalog(), path);
        }
        Some(mesh)
    })?;
    bank.absorb(read);
    log::info!("flecha item {:#x}: malha {} textura {:?} carregada={}", model.item, model.mesh, model.texture, mesh.is_some());
    Ok(mesh.map(|mesh| ArrowMesh { id: renderer.upload_character(&mesh, &mut BankSource { bank, catalog: client.catalog() }), mesh }))
}

/// A skill on its own caster plans a projectile with nowhere to fly; its class never ends by itself.
fn stranded(flying_class: bool, has_flight: bool) -> bool {
    flying_class && !has_flight
}

/// Takes away what `MagicStop` destroys, also what still waits for its files.
fn end_casts(renderer: &mut Renderer, cache: &mut CharacterCache, transients: &mut Effects) {
    let over = cache.take_casts_over();
    if over.is_empty() {
        return;
    }
    let ended = |modifiers: &characters::EffectModifiers| over.iter().any(|over| over.ends(modifiers));
    transients.waiting_world.0.retain(|(spawn, _)| !ended(&spawn.modifiers));
    transients.loose.retain(|(id, modifiers)| {
        let ended = ended(modifiers);
        if ended {
            renderer.remove_effect(*id);
        }
        !ended
    });
    let waiting = transients.waiting.0.iter().map(|(spawn, _)| spawn).chain(&transients.respawn).chain(transients.spawned.values());
    let handles: Vec<u64> = waiting.filter(|spawn| ended(&spawn.modifiers)).map(|spawn| spawn.handle).collect();
    for handle in handles {
        if let Some(id) = transients.active.remove(&handle) {
            renderer.remove_effect(id);
        }
        transients.spawned.remove(&handle);
        // what waits or is to come back asks the cache whether it is still wanted
        cache.forget_transient(handle);
    }
}

fn sync_transients(renderer: &mut Renderer, cache: &mut CharacterCache, transients: &mut Effects, client: &mut Client, world: &World, options: &ClientOptions) {
    let exists = |object_id: i32| world.me.iter().any(|me| me.object_id == object_id) || world.entities.contains_key(&object_id);
    end_casts(renderer, cache, transients);
    let respawn: Vec<TransientSpawn> = transients.respawn.drain(..).filter(|spawn| cache.transient_alive(spawn.handle, exists)).collect();
    for (spawn, since) in transients.waiting.take_with(respawn.into_iter().chain(cache.take_transient_spawns())) {
        // The status it belongs to may have ended in the meantime.
        if !cache.transient_alive(spawn.handle, exists) || transients.too_late(client, &spawn.class, since) {
            cache.forget_transient(spawn.handle);
            continue;
        }
        let started = transients.library.start(renderer, client, options, &spawn.class, |definition| {
            spawn.modifiers.apply(definition);
            if let Some(velocity) = spawn.stick_velocity {
                for sprite in definition.sprites.iter_mut().take(2) {
                    sprite.start_velocity[0] = [velocity, velocity];
                }
            }
        });
        let id = match started {
            Poll::Pending => {
                transients.waiting.0.push((spawn, since));
                continue;
            }
            Poll::Ready(None) => {
                cache.forget_transient(spawn.handle);
                continue;
            }
            Poll::Ready(Some(id)) => id,
        };
        if let Some(rate) = spawn.modifiers.speed_rate {
            renderer.set_effect_speed_rate(id, rate);
        }
        if let Some((trailer, bone)) = &spawn.trailer {
            renderer.attach_trailer(id, trailer, bone);
        }
        transients.active.insert(spawn.handle, id);
        transients.spawned.insert(spawn.handle, spawn);
    }
    for (class, since) in transients.waiting_camera.take_with(cache.take_camera_effects()) {
        if transients.too_late(client, &class, since) {
            continue;
        }
        match transients.library.start(renderer, client, options, &class, |_| {}) {
            Poll::Pending => transients.waiting_camera.0.push((class, since)),
            Poll::Ready(id) => transients.camera.extend(id),
        }
    }
    if let Some((eye, rotation, zone)) = transients.viewer {
        transients.camera.retain(|id| {
            if renderer.effect_finished(*id) {
                renderer.remove_effect(*id);
                return false;
            }
            renderer.place_effect(*id, EffectPlacement { location: eye, rotation, zone, visible: true });
            true
        });
    }
    for (mut spawn, since) in transients.waiting_world.take_with(cache.take_world_spawns()) {
        let class = match transients.library.class(client, &spawn.class) {
            Poll::Pending => {
                transients.waiting_world.0.push((spawn, since));
                continue;
            }
            Poll::Ready(None) => continue,
            Poll::Ready(Some(class)) => class,
        };
        if stranded(class.flying, spawn.projectile.is_some()) {
            log::debug!("projectile {} has no target to fly to, not spawned", spawn.class);
            continue;
        }
        if let Some(shot) = spawn.projectile.take_if(|shot| shot.flying_time.is_some() || class.flying) {
            let (target, explodes) = flight_course(&spawn.class, &shot);
            let mut projectile = Projectile::new(spawn.location, spawn.rotation, class.acc_speed, class.directional);
            projectile.flying_time = shot.flying_time;
            transients.flights.push(Flight {
                projectile,
                look: Look::Waiting { class: spawn.class, modifiers: spawn.modifiers },
                shot,
                target,
                explodes,
                zone: spawn.zone,
                launched: false,
            });
            continue;
        }
        let mut trailer = class.trailer;
        cache.note_trailer_class(&spawn.class, trailer);
        if let Some((physics, pre_pivot, same_rotation)) = spawn.trailer_physics {
            trailer.physics = physics;
            trailer.pre_pivot = pre_pivot;
            trailer.same_rotation = same_rotation;
        }
        let follow = match spawn.owner {
            Some(owner) if trailer.physics == killer_assets::client::PHYS_TRAILER => Some((owner, characters::OwnerFollow {
                pre_pivot: trailer.pre_pivot.then_some(owner.pre_pivot),
                rotation: (!trailer.same_rotation).then_some(spawn.rotation),
                relative_offset: trailer.relative_trail.then(|| glam::Vec3::from(trailer.relative_offset)),
            })),
            Some(owner) if owner.relative => continue,
            _ => None,
        };
        if transients.too_late(client, &spawn.class, since) {
            continue;
        }
        let id = match transients.library.start(renderer, client, options, &spawn.class, |definition| spawn.modifiers.apply(definition)) {
            Poll::Pending => {
                transients.waiting_world.0.push((spawn, since));
                continue;
            }
            Poll::Ready(None) => continue,
            Poll::Ready(Some(id)) => id,
        };
        if let Some(rate) = spawn.modifiers.speed_rate {
            renderer.set_effect_speed_rate(id, rate);
        }
        if let Some((owner, follow)) = follow {
            let handle = cache.follow_owner(owner.object_id, owner.key, follow);
            transients.active.insert(handle, id);
            let spawn = TransientSpawn { handle, class: spawn.class, stick_velocity: None, modifiers: spawn.modifiers, trailer: None };
            transients.spawned.insert(handle, spawn);
            continue;
        }
        renderer.place_effect(id, EffectPlacement { location: spawn.location, rotation: spawn.rotation, zone: spawn.zone, visible: true });
        transients.loose.push((id, spawn.modifiers));
    }
    for flight in &mut transients.flights {
        let Look::Waiting { class, modifiers } = &flight.look else { continue };
        let Poll::Ready(Some(id)) = transients.library.start(renderer, client, options, class, |definition| modifiers.apply(definition)) else { continue };
        if let Some(rate) = modifiers.speed_rate {
            renderer.set_effect_speed_rate(id, rate);
        }
        flight.look = Look::Shown(id);
    }
    transients.loose.retain(|(id, _)| {
        let finished = renderer.effect_finished(*id);
        if finished {
            renderer.remove_effect(*id);
        }
        !finished
    });
    let mut seen = std::collections::HashSet::new();
    for frame in cache.take_transient_frames() {
        if let Some(id) = transients.active.get(&frame.handle) {
            seen.insert(frame.handle);
            renderer.place_effect(*id, EffectPlacement { location: frame.location, rotation: frame.rotation, zone: frame.zone, visible: true });
            if let Some(ribbon) = frame.ribbon {
                renderer.set_effect_ribbon(*id, ribbon);
            }
        }
    }
    transients.active.retain(|handle, id| {
        let alive = cache.transient_alive(*handle, exists);
        if !alive || renderer.effect_finished(*id) {
            renderer.remove_effect(*id);
            cache.forget_transient(*handle);
            transients.spawned.remove(handle);
            return false;
        }
        if !seen.contains(handle) {
            renderer.set_effect_visible(*id, false);
        }
        true
    });
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_projectile_without_a_flight_is_not_left_in_the_world() {
        assert!(super::stranded(true, false));
        assert!(!super::stranded(true, true));
        assert!(!super::stranded(false, false));
        assert!(!super::stranded(false, true));
    }

    #[test]
    fn a_drain_orb_flies_back_to_the_caster_and_does_not_explode() {
        let shot = crate::characters::ProjectileSpawn { target: 2, caster: 1, skill_id: 1147, level: 1, area: Vec::new(), flying_time: None };
        assert_eq!(super::flight_course("LineageEffect.m_u003_b", &shot), (1, false));
        assert_eq!(super::flight_course("lineageeffect.S_U019_C", &shot), (1, false));
        assert_eq!(super::flight_course("LineageEffect.el_wind_strike_fl", &shot), (2, true));
    }

    #[test]
    fn firecracker_action_10471c60_draws_count_and_eight_rockets_from_rand() {
        let mut values = (0..).map(|i| i * 7 + 3);
        let show = Firecracker::new(1, || values.next().unwrap());
        assert_eq!(show.count, 3);
        let first = &show.rockets[0];
        assert_eq!((first.start, first.speed, first.ceiling), ((10 % 5) as f32 * 0.4, 217.0, (24 % 15 + 20) as f32 * 4.5));
        assert_eq!((first.offset.x, first.offset.y, first.class), (((31 % 7) * 8 - 24) as f32, ((38 % 7) * 8 - 24) as f32, (45 % 4) as usize));
        assert_eq!(show.rockets.len(), FIRECRACKER_ROCKETS);
    }

    const FRAME: f32 = 0.05;

    /// The effects of a real client over an empty world with one person, while their pictures are still on their way.
    struct Stage {
        client: Client,
        options: ClientOptions,
        gpu: killer_render::headless::Headless,
        cache: CharacterCache,
        world: World,
        effects: Effects,
    }

    impl Stage {
        fn new() -> Self {
            use killer_assets::scene::{Scene, ZoneLighting};
            let root = std::env::var_os("KILLER_CLIENT_DIR").expect("KILLER_CLIENT_DIR");
            let mut client = Client::open(std::path::Path::new(&root)).unwrap();
            let options = ClientOptions::load(&mut client).unwrap();
            let mut gpu = killer_render::headless::Headless::new(16, 16).unwrap();
            gpu.upload(&Scene { zones: vec![ZoneLighting::default()], ..Default::default() }, &mut BankSource { bank: &mut TextureBank::new(), catalog: client.catalog() });
            let mut effects = Effects::default();
            effects.library.offline = true;
            Self { client, options, gpu, cache: CharacterCache::default(), world: characters::demo_world(glam::Vec3::ZERO, 0, 0), effects }
        }

        /// Draws a frame and tells how many effects are shown in it.
        fn frame(&mut self) -> usize {
            let Self { client, options, gpu, cache, world, effects } = self;
            effects.sync(gpu.renderer_mut(), cache, client, world, options);
            let shown = gpu.renderer_mut().effect_count();
            effects.fly(gpu.renderer_mut(), cache, world, FRAME);
            shown
        }

        fn spawn(&mut self, class: &str, projectile: Option<characters::ProjectileSpawn>) {
            let location = if projectile.is_some() { glam::Vec3::X * 900.0 } else { glam::Vec3::ZERO };
            self.cache.push_world_spawn(WorldSpawn { class: class.into(), location, rotation: [0; 3], zone: 0, modifiers: Default::default(), owner: None, projectile, trailer_physics: None });
        }
    }

    #[test]
    #[ignore]
    fn a_projectile_hits_at_the_same_moment_with_or_without_its_picture() {
        let shown_in_each_frame = |arrives: usize| -> Vec<usize> {
            let mut stage = Stage::new();
            let me = stage.world.me.as_ref().unwrap().object_id;
            stage.spawn("LineageEffect.el_wind_strike_fl", Some(characters::ProjectileSpawn { target: me, caster: me + 1, skill_id: 1177, level: 1, area: Vec::new(), flying_time: None }));
            let mut shown = Vec::new();
            loop {
                stage.effects.library.offline = shown.len() < arrives;
                shown.push(stage.frame());
                if stage.effects.flights.is_empty() {
                    assert_eq!(stage.gpu.renderer_mut().effect_count(), 0);
                    return shown;
                }
                assert!(shown.len() < 200, "it never hits");
            }
        };
        let seen = shown_in_each_frame(0);
        assert!(seen.len() > 6 && seen.iter().all(|&shown| shown == 1), "{seen:?}");
        let late = shown_in_each_frame(4);
        assert_eq!(late, [vec![0; 4], vec![1; seen.len() - 4]].concat());
        assert_eq!(shown_in_each_frame(usize::MAX), vec![0; seen.len()]);
    }

    #[test]
    #[ignore]
    fn a_burst_that_comes_too_late_is_left_out_and_a_lasting_effect_is_not() {
        let mut stage = Stage::new();
        let (burst, lasting) = ("LineageEffect.el_wind_strike_ca", "LineageEffect.e_u093_a");
        for class in [burst, lasting] {
            stage.spawn(class, None);
        }
        assert_eq!((stage.frame(), stage.effects.waiting_world.0.len()), (0, 2));
        for (_, since) in &mut stage.effects.waiting_world.0 {
            *since -= LATEST_START + Duration::from_millis(1);
        }
        stage.effects.library.offline = false;
        assert_eq!((stage.frame(), stage.effects.waiting_world.0.len()), (1, 0));
        assert!(stage.effects.library.asset(&mut stage.client, &stage.options, burst).is_ready(), "there for the next time");
        stage.effects.library.offline = true;
        stage.effects.library.clear();
        stage.spawn(burst, None);
        assert_eq!(stage.frame(), 1);
        stage.effects.library.offline = false;
        assert_eq!(stage.frame(), 2, "in time");
    }

    #[test]
    #[ignore]
    fn a_status_effect_waits_as_long_as_the_status_and_its_owner_last() {
        let mut stage = Stage::new();
        let me = stage.world.me.clone().unwrap();
        let key = characters::entity_key(&me).unwrap();
        let class = "LineageEffect.a_u004_a";
        let handle = stage.cache.spawn_owner_effect(me.object_id, key, class);
        assert_eq!((stage.frame(), stage.effects.waiting.0.len()), (0, 1));
        // Another map tile comes in and everything drawn goes with the old one.
        stage.effects.clear(stage.gpu.renderer_mut());
        assert_eq!((stage.frame(), stage.effects.waiting.0.len()), (0, 1));
        stage.effects.waiting.0[0].1 -= Duration::from_secs(30);
        stage.effects.library.offline = false;
        assert_eq!((stage.frame(), stage.effects.active.contains_key(&handle)), (1, true));

        let ended = stage.cache.spawn_owner_effect(me.object_id, key, class);
        let left = stage.cache.spawn_owner_effect(me.object_id, key, class);
        stage.effects.clear(stage.gpu.renderer_mut());
        stage.effects.library.offline = true;
        assert_eq!((stage.frame(), stage.effects.waiting.0.len()), (0, 3));
        stage.cache.forget_transient(ended);
        stage.frame();
        assert_eq!(stage.effects.waiting.0.iter().map(|(spawn, _)| spawn.handle).collect::<Vec<_>>(), [handle, left]);
        stage.world.me = None;
        stage.frame();
        assert!(stage.effects.waiting.0.is_empty() && !stage.cache.transient_alive(left, |_| true));
    }

    #[test]
    #[ignore]
    fn shared_host_renders_enchants_hero_and_soulshots_and_releases_on_character_change() {
        use crate::characters::{Frame, LoadedCharacter};
        use crate::loader::{LoadResult, Shared, load_character};
        use glam::Vec3;
        use killer_assets::scene::{Scene, ZoneLighting};
        use killer_render::{camera::Camera, environment::Environment, headless::Headless};
        use std::sync::Arc;
        let root=std::env::var_os("KILLER_CLIENT_DIR").expect("KILLER_CLIENT_DIR");
        let mut client=Client::open(std::path::Path::new(&root)).unwrap();
        let tables=client.tables().unwrap();
        let options=ClientOptions::load(&mut client).unwrap();
        let mut shared=Shared::default();
        let camera=Camera {eye:Vec3::new(90.0,-120.0,65.0),target:Vec3::new(0.0,0.0,15.0),fov_x_deg:60.0,near:1.0,far:1000.0};
        for (weapon,hero) in [(80,false),(150,false),(1,true)] {
            let mut world=characters::demo_world(Vec3::ZERO,0,0);
            world.entities.clear();
            let me=world.me.as_mut().unwrap();
            if let killer_world::EntityKind::Player {equipped,enchant_effect,hero:flag,..}=&mut me.kind {
                equipped.fill(0);
                equipped[l2_net::game::packets::EQUIP_RHAND]=weapon;
                *enchant_effect=16;
                *flag=hero;
            }
            let key=characters::appearance_key(&me.kind).unwrap();
            let object_id=me.object_id;
            let look=characters::look(key,&tables).unwrap();
            let LoadResult::Character {parts,animation,draw_scale,weapon_type,mut bank,effects:loaded,..}=load_character(&mut client,&mut shared,key,&look.appearance,look.draw_scale) else {panic!("personagem");};
            assert!(!loaded.effects.is_empty());
            let mut gpu=Headless::new(256,256).unwrap();
            gpu.upload(&Scene {zones:vec![ZoneLighting::default()],..Default::default()},&mut BankSource {bank:&mut TextureBank::new(),catalog:client.catalog()});
            gpu.renderer_mut().set_particle_delta(Some(0.05));
            let empty=gpu.render(&camera,&Environment::default()).unwrap();
            let parts=parts.into_iter().map(|mesh|{
                let id=gpu.renderer_mut().upload_character(&mesh,&mut BankSource {bank:&mut bank,catalog:client.catalog()});
                (id,Arc::new(mesh))
            }).collect();
            let character=LoadedCharacter::new(parts,animation,draw_scale,weapon_type).unwrap().with_effects(loaded.effects,loaded.bank);
            let mut cache=CharacterCache::default();
            cache.insert(key,character);
            let mut effects=Effects::default();
            let frame=Frame {display:Default::default(),viewer:camera.eye,dt:0.05};
            let mut capture=Vec::new();
            for tick in 0..12 {
                gpu.renderer_mut().set_time(tick as f32*0.05);
                characters::instances(&mut world,&mut cache,&tables,&frame,|_|0,|_|Default::default(),|_,_|true);
                effects.sync(gpu.renderer_mut(),&mut cache,&mut client,&world,&options);
                assert!(!effects.weapons.is_empty());
                capture=gpu.render(&camera,&Environment::default()).unwrap();
            }
            assert_ne!(capture,empty,"arma {weapon}, hero {hero}");
            killer_assets::textures::write_png(std::path::Path::new(&format!("/tmp/web-desktop-effects-{weapon}.png")),256,256,&capture).unwrap();
            cache.spawn_shot_effects(object_id,key,2150,&tables.soulshot);
            characters::instances(&mut world,&mut cache,&tables,&frame,|_|0,|_|Default::default(),|_,_|true);
            effects.sync(gpu.renderer_mut(),&mut cache,&mut client,&world,&options);
            assert!(!effects.active.is_empty(),"soulshot {weapon}");
            world.me=None;
            effects.sync(gpu.renderer_mut(),&mut cache,&mut client,&world,&options);
            assert!(effects.weapons.is_empty() && effects.active.is_empty());
            effects.clear(gpu.renderer_mut());
            assert_eq!(gpu.renderer_mut().effect_count(),0);
            assert_eq!(gpu.render(&camera,&Environment::default()).unwrap(),empty);
        }
    }
}
