use crate::ground::GroundGrid;
use crate::trace::{Hit, TraceMesh};
use glam::Vec3;
use killer_assets::client::Client;
use killer_assets::options::ClientOptions;
use killer_assets::scene::actor_lighting::LightMap;
use killer_assets::scene::{MeshDraw, Neighbours, Scene, build_scene_with, terrain_draws, zone_lighting};
use killer_assets::textures::TextureBank;
use killer_assets::tiles::{LoadRequest, TileId, TileWindow};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use killer_platform::time::{Duration, Instant};
use ue2_level::{BspTree, Level};

/// One loaded level besides the main one, with what the app queries on the CPU.
pub struct NeighbourTile {
    pub name: String,
    pub trace: TraceMesh,
    pub ground: GroundGrid,
    pub bsp_tree: BspTree,
    pub zones: usize,
    pub lighting: LightMap,
    pub level: Arc<Level>,
    pub draws: usize,
    pub triangles: usize,
}

pub struct LoadedNeighbour {
    pub tile: NeighbourTile,
    pub scene: Scene,
    pub bank: TextureBank,
    pub collision: killer_assets::collision::resources::Resources,
    pub elapsed: Duration,
}

pub struct Reseamed {
    pub name: String,
    pub draws: Vec<MeshDraw>,
    pub bank: TextureBank,
}

pub enum NeighbourResult {
    Loaded(Box<LoadedNeighbour>),
    Reseamed(Reseamed),
}

#[derive(Clone, PartialEq, Eq)]
pub enum Job {
    Load(TileId),
    Reseam(String),
}

/// The main tile plus up to four neighbours, kept by the rules of `AdjustTerrain`/`AddSWLevel`/`CheckPurgeLevel`.
pub struct NeighbourSet {
    pub window: TileWindow,
    pub main_level: Arc<Level>,
    pub tiles: HashMap<String, NeighbourTile>,
    pub jobs: std::collections::VecDeque<Job>,
    pub running: Option<Job>,
    /// When that began.
    #[cfg(any(target_arch = "wasm32", test))]
    began: Instant,
    /// Tiles whose load failed: `AdjustTerrain` drops any request that names one.
    pub failed: std::collections::HashSet<TileId>,
    /// Jobs whose files the server refused, and when to try again. A tile stays here until it is loaded.
    pub postponed: Vec<(Instant, Job)>,
}

/// `CheckPurgeLevel` would drop the tile as soon as it arrived: 35000 u from the pawn on either axis.
fn would_be_purged(tile: TileId, position: Vec3) -> bool {
    let [cx, cy] = tile.center();
    (position.x - cx).abs() > killer_assets::tiles::window::PURGE_DISTANCE || (position.y - cy).abs() > killer_assets::tiles::window::PURGE_DISTANCE
}

/// How long a job waits after the server refused its files.
#[cfg(any(target_arch = "wasm32", test))]
const POSTPONED: Duration = Duration::from_secs(10);
/// How long after that a tile may take before nobody counts on it any more.
#[cfg(any(target_arch = "wasm32", test))]
const EXPECTED: Duration = Duration::from_secs(90);
/// How long somebody waits for the tile they are on while it is being built, before it is read at once after all.
#[cfg(any(target_arch = "wasm32", test))]
pub const COMING: Duration = Duration::from_secs(60);

impl NeighbourSet {
    pub fn new(main: TileId, main_level: Arc<Level>) -> Self {
        Self { window: TileWindow::new(main), main_level, tiles: HashMap::new(), jobs: std::collections::VecDeque::new(), running: None, #[cfg(any(target_arch = "wasm32", test))] began: Instant::now(), failed: std::collections::HashSet::new(), postponed: Vec::new() }
    }

    pub fn is_loaded(&self, tile: TileId) -> bool {
        tile == self.window.main || self.tiles.contains_key(&tile.name())
    }

    /// Whether there is ground for whoever stands here.
    pub fn covers(&self, position: Vec3) -> bool {
        self.is_loaded(TileId::of(position.x, position.y))
    }

    pub fn level_of(&self, tile: TileId) -> Option<Arc<Level>> {
        if tile == self.window.main {
            return Some(self.main_level.clone());
        }
        self.tiles.get(&tile.name()).map(|t| t.level.clone())
    }

    /// The tile that contains the point when it is loaded and attached, else the main one (`GetCurrentSWLevel`).
    pub fn tile_at(&self, position: Vec3) -> Option<&NeighbourTile> {
        self.tiles.get(&TileId::of(position.x, position.y).name())
    }

    /// `+X`, `+Y` and diagonal levels of `tile`, for the seam of its terrain.
    pub fn seam_levels(&self, tile: TileId) -> [Option<Arc<Level>>; 3] {
        [self.level_of(tile.offset(1, 0)), self.level_of(tile.offset(0, 1)), self.level_of(tile.offset(1, 1))]
    }

    /// Loaded tiles whose seam takes something from `tile`.
    pub fn stitched_to(&self, tile: TileId) -> Vec<TileId> {
        [tile.offset(-1, 0), tile.offset(0, -1), tile.offset(-1, -1)].into_iter().filter(|t| self.is_loaded(*t)).collect()
    }

    /// Advances the window with the pawn position and queues the loads and re-seams it asks for.
    pub fn follow(&mut self, position: Vec3) -> Vec<String> {
        let purged: Vec<String> = self.window.purge([position.x, position.y]).into_iter().map(TileId::name).collect();
        for name in &purged {
            self.tiles.remove(name);
        }
        if self.running.is_none() && self.jobs.is_empty() && !self.resume(Instant::now()) {
            match self.window.pending() {
                Some(request) => self.progress(request, position),
                None => {
                    let now = Instant::now();
                    let waiting: Vec<TileId> = self.postponed.iter().filter(|(again, _)| now < *again).filter_map(|(_, job)| match job { Job::Load(tile) => Some(*tile), Job::Reseam(_) => None }).collect();
                    let failed = &self.failed;
                    let possible = |request: &LoadRequest| request.tiles().iter().all(|tile| !failed.contains(tile) && !waiting.contains(tile) && !would_be_purged(*tile, position));
                    if let Some(request) = self.window.step_if(position.x, position.y, possible) {
                        self.progress(request, position);
                    }
                }
            }
        }
        purged
    }

    /// Asks for one more tile while the window wants none: the nearest of those whose side of the tile somebody is on. The window
    /// itself only asks 8192 u before the edge, which a view beyond the game's own shows as the end of the world. `attach`
    /// keeps `MAX_NEIGHBOURS`, so none is asked for beyond that.
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn look_ahead(&mut self, position: Vec3) {
        if self.running.is_some() || !self.jobs.is_empty() || self.window.pending().is_some() { return; }
        if self.window.neighbours.len() >= killer_assets::tiles::window::MAX_NEIGHBOURS { return; }
        let here = TileId::of(position.x, position.y);
        let away = |tile: TileId| { let [x, y] = tile.center(); [(position.x - x).abs(), (position.y - y).abs()] };
        let ahead = (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| here.offset(dx, dy)))
            .filter(|tile| away(*tile).into_iter().all(|distance| distance <= killer_assets::tiles::TILE_SIZE))
            .filter(|tile| !self.is_loaded(*tile) && !self.failed.contains(tile) && self.postponed_until(*tile).is_none_or(|again| Instant::now() >= again))
            .min_by(|a, b| away(*a).iter().sum::<f32>().total_cmp(&away(*b).iter().sum::<f32>()));
        if let Some(tile) = ahead { self.jobs.push_back(Job::Load(tile)); }
    }

    /// Queues the next ground that waits for its turn again.
    fn resume(&mut self, now: Instant) -> bool {
        let due = |(again, job): &(Instant, Job)| now >= *again && matches!(job, Job::Reseam(_));
        while let Some(at) = self.postponed.iter().position(due) {
            let (_, job) = self.postponed.remove(at);
            if matches!(&job, Job::Reseam(name) if TileId::parse(name).is_some_and(|tile| self.is_loaded(tile))) {
                self.jobs.push_back(job);
                return true;
            }
        }
        false
    }

    /// Lets others have their turn before `job`, whose files the server refuses for now.
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn postpone(&mut self, job: Job) {
        if let Job::Load(_) = job { self.window.cancel(); }
        self.postponed.retain(|(_, other)| *other != job);
        self.postponed.push((Instant::now() + POSTPONED, job));
    }

    fn postponed_until(&self, tile: TileId) -> Option<Instant> {
        self.postponed.iter().find(|(_, job)| *job == Job::Load(tile)).map(|(again, _)| *again)
    }

    /// Whether a tile that was postponed is still to be loaded beside the others.
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn expects(&self, tile: TileId, now: Instant) -> bool {
        let until = |again| if self.running == Some(Job::Load(tile)) { self.began + COMING } else { again + EXPECTED };
        self.postponed_until(tile).is_some_and(|again| now < until(again))
    }

    /// Whether the work on the tiles will bring this one, where somebody is already. While other work goes on it goes to
    /// the front of the queue: reading the map beside a tile that is being built would take the memory of both.
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn brings(&mut self, tile: TileId) -> bool {
        let load = Job::Load(tile);
        if self.running.as_ref() == Some(&load) { return true; }
        if self.failed.contains(&tile) || self.postponed_until(tile).is_some() { return false; }
        let queued = self.jobs.iter().position(|job| *job == load);
        if queued.is_none() && (!self.reaches(tile) || self.running.is_none() && self.jobs.is_empty()) { return false; }
        if let Some(at) = queued { self.jobs.remove(at); }
        self.jobs.push_front(load);
        true
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub fn begin(&mut self, job: Job) {
        self.running = Some(job);
        self.began = Instant::now();
    }

    /// The next job that still has something to work on: a tile may leave before its ground had its turn.
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn next_job(&mut self) -> Option<Job> {
        while let Some(job) = self.jobs.pop_front() {
            match &job {
                Job::Reseam(name) if !TileId::parse(name).is_some_and(|tile| self.is_loaded(tile)) => {}
                _ => return Some(job),
            }
        }
        None
    }

    /// Whether the window comes to this tile by itself when somebody stands there.
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn reaches(&self, tile: TileId) -> bool {
        let here = TileId::of(self.window.cx, self.window.cy);
        (tile.x - here.x).abs() <= 1 && (tile.y - here.y).abs() <= 1
    }

    fn progress(&mut self, request: LoadRequest, position: Vec3) {
        let now = Instant::now();
        if request.tiles().iter().any(|tile| self.failed.contains(tile) || self.postponed_until(*tile).is_some_and(|again| now < again) || would_be_purged(*tile, position)) {
            self.window.cancel();
            return;
        }
        match request.tiles().into_iter().find(|tile| !self.is_loaded(*tile)) {
            Some(tile) => self.jobs.push_back(Job::Load(tile)),
            None => self.window.commit(request.direction),
        }
    }

    /// A new main tile is loading: nothing queued for the old window may run any more.
    pub fn cancel_all(&mut self) {
        self.jobs.clear();
        self.running = None;
        self.window.cancel();
    }

    pub fn attach(&mut self, loaded: NeighbourTile, position: Vec3) -> Vec<String> {
        let Some(tile) = TileId::parse(&loaded.name) else { return Vec::new() };
        let removed: Vec<String> = self.window.attach(tile, [position.x, position.y]).into_iter().map(TileId::name).collect();
        for name in &removed {
            self.tiles.remove(name);
        }
        for stitched in self.stitched_to(tile) {
            self.jobs.push_back(Job::Reseam(stitched.name()));
        }
        self.postponed.retain(|(_, job)| *job != Job::Load(tile));
        self.tiles.insert(loaded.name.clone(), loaded);
        removed
    }

    /// The ground follows what `Job::Reseam` redrew. `main` is the ground of the main tile.
    pub fn reseam_ground(&mut self, name: &str, draws: &[MeshDraw], main: &mut GroundGrid) {
        match self.tiles.get_mut(name) {
            Some(tile) => tile.ground.reseam(draws),
            None if name == self.window.main.name() => main.reseam(draws),
            None => {}
        }
    }

    pub fn fail(&mut self, tile: TileId) {
        self.failed.insert(tile);
        self.postponed.retain(|(_, job)| *job != Job::Load(tile));
        self.window.cancel();
    }

    pub fn drawn(&self, view: Vec3, clipping_actor: f32) -> Vec<String> {
        self.window.drawn([view.x, view.y], clipping_actor).into_iter().map(TileId::name).collect()
    }

    pub fn nearest(&self, from: Vec3, to: Vec3, main: &TraceMesh) -> Option<Hit> {
        let mut best = main.nearest(from, to);
        for tile in self.tiles.values() {
            if let Some(hit) = tile.trace.nearest(from, to)
                && best.is_none_or(|b| hit.distance < b.distance)
            {
                best = Some(hit);
            }
        }
        best
    }

    pub fn ground_at<'a>(&'a self, position: Vec3, main: &'a GroundGrid) -> &'a GroundGrid {
        self.tile_at(position).map_or(main, |tile| &tile.ground)
    }

    pub fn zone_at(&self, position: Vec3) -> Option<u8> {
        self.tile_at(position).map(|tile| {
            let zone = tile.bsp_tree.zone_at(position.to_array());
            if usize::from(zone) < tile.zones { zone } else { 0 }
        })
    }

    pub fn draw_totals(&self) -> (usize, usize) {
        self.tiles.values().fold((0, 0), |acc, tile| (acc.0 + tile.draws, acc.1 + tile.triangles))
    }
}

pub fn neighbours_of(levels: &[Option<Arc<Level>>; 3]) -> Neighbours<'_> {
    Neighbours { right: levels[0].as_deref(), top: levels[1].as_deref(), corner: levels[2].as_deref() }
}

fn decode_textures(client: &mut Client, bank: &mut TextureBank, draws: &[MeshDraw]) {
    for draw in draws {
        for path in draw.material.texture_paths() {
            bank.texture(client.catalog(), path);
        }
        if let Some(mask) = &draw.mask {
            bank.alpha_map(client.catalog(), mask);
        }
    }
}

pub fn load_neighbour(root: &Path, tile: TileId, options: &ClientOptions, seam: [Option<Arc<Level>>; 3]) -> Result<LoadedNeighbour, String> {
    let started = Instant::now();
    let name = tile.name();
    let mut client = Client::open(root).map_err(|e| e.to_string())?;
    let loaded = client.load_level(&name).map_err(|e| e.to_string())?;
    let level = Arc::new(loaded.level);
    let scene = build_scene_with(&mut client, &level, options, neighbours_of(&seam));
    let mut bank = TextureBank::new();
    decode_textures(&mut client, &mut bank, &scene.draws);
    for part in scene.emitters.iter().flat_map(|a| &a.parts) {
        decode_textures(&mut client, &mut bank, &part.draws);
    }
    for actor in &scene.moving {
        decode_textures(&mut client, &mut bank, &actor.draws);
        for grade in &actor.grades { decode_textures(&mut client, &mut bank, grade); }
    }
    let mut collision = killer_assets::collision::resources::Resources::default();
    if let Err(error) = collision.tile(&mut client, &name, &level) {
        log::warn!("colisão do vizinho {name}: {error}");
    }
    let trace = TraceMesh::from_scene(&scene);
    let ground = GroundGrid::build(&scene);
    let lighting = LightMap::new(&level, &scene.lights);
    let tile = NeighbourTile {
        name: name.clone(),
        trace,
        ground,
        bsp_tree: level.bsp_tree.clone(),
        zones: scene.zones.len(),
        lighting,
        level,
        draws: scene.draws.len(),
        triangles: scene.draws.iter().map(|d| d.world_index_count() / 3).sum(),
    };
    log::info!("vizinho {name}: {} draws em {:.1?}", scene.draws.len(), started.elapsed());
    Ok(LoadedNeighbour { tile, scene, bank, collision, elapsed: started.elapsed() })
}

#[cfg(target_arch = "wasm32")]
pub fn load_neighbour_uploaded(root: &Path, tile: TileId, options: &ClientOptions, seam: [Option<Arc<Level>>; 3], renderer: &mut killer_render::renderer::Renderer) -> Result<NeighbourTile, String> {
    let name = tile.name();
    let mut client = Client::open(root).map_err(|e| e.to_string())?;
    let loaded = client.load_level(&name).map_err(|e| e.to_string())?;
    let level = Arc::new(loaded.level);
    let mut scene = build_scene_with(&mut client, &level, options, neighbours_of(&seam));
    let mut bank = TextureBank::new();
    renderer.add_tile(&name, &scene, &mut killer_assets::textures::BankSource {bank: &mut bank, catalog: client.catalog()});
    drop(bank);
    scene.lightmaps = Vec::new();
    client.catalog().release_files();
    let ground = GroundGrid::build(&scene);
    let lighting = LightMap::new(&level, &scene.lights);
    let zones = scene.zones.len();
    let draws = scene.draws.len();
    let triangles = scene.draws.iter().map(|draw| draw.world_index_count() / 3).sum();
    let trace = TraceMesh::from_owned_scene(scene);
    Ok(NeighbourTile {name, trace, ground, bsp_tree: level.bsp_tree.clone(), zones, lighting, level, draws, triangles})
}

pub fn reseam(root: &Path, name: &str, level: Arc<Level>, seam: [Option<Arc<Level>>; 3]) -> Result<Reseamed, String> {
    let mut client = Client::open(root).map_err(|e| e.to_string())?;
    let zones = zone_lighting(&level);
    let draws = terrain_draws(&mut client, &level, &zones, neighbours_of(&seam));
    let mut bank = TextureBank::new();
    decode_textures(&mut client, &mut bank, &draws);
    Ok(Reseamed { name: name.to_owned(), draws, bank })
}

#[cfg(test)]
mod tests {
    use super::*;
    use killer_assets::tiles::{Direction, TILE_SIZE};

    fn empty_level() -> Arc<Level> {
        Arc::new(Level::default())
    }

    fn tile(name: &str) -> NeighbourTile {
        NeighbourTile {
            name: name.to_owned(),
            trace: TraceMesh::from_scene(&Scene::default()),
            ground: GroundGrid::default(),
            bsp_tree: BspTree::default(),
            zones: 0,
            lighting: LightMap::default(),
            level: empty_level(),
            draws: 0,
            triangles: 0,
        }
    }

    #[test]
    fn following_west_queues_the_west_tile_then_commits_once_it_is_attached() {
        let main = TileId { x: 22, y: 22 };
        let mut set = NeighbourSet::new(main, empty_level());
        let [cx, cy] = main.center();
        assert!(set.follow(Vec3::new(cx, cy, 0.0)).is_empty());
        assert!(set.jobs.is_empty());
        set.follow(Vec3::new(cx - 9000.0, cy, 0.0));
        assert!(matches!(set.jobs.pop_front(), Some(Job::Load(t)) if t == TileId { x: 21, y: 22 }));
        set.running = Some(Job::Load(TileId { x: 21, y: 22 }));
        set.follow(Vec3::new(cx - 9000.0, cy, 0.0));
        assert!(set.jobs.is_empty());
        set.running = None;
        assert!(set.attach(tile("21_22"), Vec3::new(cx - 9000.0, cy, 0.0)).is_empty());
        assert!(matches!(set.jobs.front(), Some(Job::Reseam(name)) if name == "20_22") || set.jobs.is_empty());
        set.jobs.clear();
        set.follow(Vec3::new(cx - 9000.0, cy, 0.0));
        assert_eq!(set.window.cx, cx - 8192.0);
        assert_eq!(set.window.sx, 1);
        assert!(set.window.pending().is_none());
    }

    #[test]
    fn a_refused_tile_lets_others_go_first_and_is_asked_for_again() {
        let main = TileId { x: 22, y: 22 };
        let (west, north) = (TileId { x: 21, y: 22 }, TileId { x: 22, y: 21 });
        let mut set = NeighbourSet::new(main, empty_level());
        let [cx, cy] = main.center();
        let at_west = Vec3::new(cx - 9000.0, cy, 0.0);
        set.follow(at_west);
        assert!(set.jobs.pop_front() == Some(Job::Load(west)));
        set.postpone(Job::Load(west));
        set.follow(at_west);
        assert!(set.jobs.is_empty() && set.failed.is_empty(), "not again at once, but not given up either");
        assert!(set.expects(west, Instant::now()) && !set.expects(north, Instant::now()));
        assert!(set.reaches(west) && !set.reaches(TileId { x: 20, y: 22 }));
        set.follow(Vec3::new(cx, cy - 9000.0, 0.0));
        assert!(set.jobs.pop_front() == Some(Job::Load(north)));
        set.window.cancel();
        set.postponed[0].0 = Instant::now();
        set.follow(at_west);
        assert!(set.jobs.pop_front() == Some(Job::Load(west)));
        set.postponed[0].0 = Instant::now() - 2 * EXPECTED;
        assert!(!set.expects(west, Instant::now()));
        set.begin(Job::Load(west));
        assert!(set.expects(west, Instant::now()), "however long ago it was refused, it is on its way");
        assert!(!set.expects(west, Instant::now() + COMING), "but one that hangs keeps nobody");
        set.running = None;
        set.attach(tile("21_22"), at_west);
        assert!(set.postponed.is_empty());
        set.postpone(Job::Load(north));
        set.fail(north);
        assert!(!set.expects(north, Instant::now()), "nobody waits for what is missing after all");
    }

    #[test]
    fn near_a_corner_the_other_neighbour_comes_while_one_is_refused_or_missing() {
        let main = TileId { x: 22, y: 22 };
        let [cx, cy] = main.center();
        let corner = Vec3::new(cx - 9000.0, cy - 9000.0, 0.0);
        for missing in [false, true] {
            let mut set = NeighbourSet::new(main, empty_level());
            set.follow(corner);
            let west = Job::Load(TileId { x: 21, y: 22 });
            assert!(set.jobs.pop_front() == Some(west.clone()));
            if missing { set.window.cancel(); set.failed.insert(TileId { x: 21, y: 22 }); } else { set.postpone(west.clone()); }
            set.follow(corner);
            assert!(set.jobs.pop_front() == Some(Job::Load(TileId { x: 22, y: 21 })));
            set.attach(tile("22_21"), corner);
            for _ in 0..5 { set.follow(corner); set.jobs.retain(|job| matches!(job, Job::Load(_))); }
            assert!(set.jobs.is_empty() && set.is_loaded(TileId { x: 22, y: 21 }));
            if missing { continue; }
            set.postponed[0].0 = Instant::now();
            set.follow(corner);
            assert!(set.jobs.pop_front() == Some(west));
        }
    }

    #[test]
    fn refused_ground_is_asked_for_again_unless_its_tile_is_gone() {
        let main = TileId { x: 22, y: 22 };
        let mut set = NeighbourSet::new(main, empty_level());
        let [cx, cy] = main.center();
        for name in ["21_22", "22_22"] { set.postpone(Job::Reseam(name.into())); }
        set.follow(Vec3::new(cx, cy, 0.0));
        assert!(set.jobs.is_empty());
        set.postponed.iter_mut().for_each(|(again, _)| *again = Instant::now());
        set.follow(Vec3::new(cx, cy, 0.0));
        assert!(set.jobs == [Job::Reseam("22_22".into())]);
        assert!(set.postponed.is_empty());
    }

    #[test]
    fn ground_of_a_tile_that_left_is_not_worked_on() {
        let main = TileId { x: 22, y: 22 };
        let mut set = NeighbourSet::new(main, empty_level());
        let [cx, cy] = main.center();
        set.attach(tile("21_22"), Vec3::new(cx, cy, 0.0));
        let load = Job::Load(TileId { x: 23, y: 22 });
        set.jobs = [Job::Reseam("21_22".into()), Job::Reseam("nonsense".into()), load.clone(), Job::Reseam("22_22".into())].into();
        assert_eq!(set.follow(Vec3::new(cx + 3000.0, cy, 0.0)), ["21_22"]);
        assert!(set.next_job() == Some(load));
        assert!(set.next_job() == Some(Job::Reseam("22_22".into())), "the main tile stays");
        assert!(set.next_job().is_none() && set.jobs.is_empty());
    }

    #[test]
    fn who_is_on_a_tile_before_it_is_built_waits_for_it_unless_it_fails() {
        let main = TileId { x: 22, y: 22 };
        let (west, north) = (TileId { x: 21, y: 22 }, TileId { x: 22, y: 21 });
        let mut set = NeighbourSet::new(main, empty_level());
        assert!(!set.brings(west) && set.jobs.is_empty(), "nothing is being built");
        set.running = Some(Job::Load(west));
        assert!(set.brings(west) && set.jobs.is_empty());
        assert!(!set.brings(TileId { x: 19, y: 22 }), "the window doesn't come there");
        set.jobs = [Job::Reseam("22_22".into()), Job::Load(north)].into();
        assert!(set.brings(north));
        assert!(set.jobs == [Job::Load(north), Job::Reseam("22_22".into())]);
        set.jobs.clear();
        for _ in 0..2 { assert!(set.brings(north)); }
        assert!(set.jobs == [Job::Load(north)], "it wasn't queued yet, and is now, once");
        set.jobs.clear();
        set.running = None;
        set.fail(west);
        set.jobs.push_back(Job::Reseam("22_22".into()));
        assert!(!set.brings(west), "what failed doesn't come");
        set.postpone(Job::Load(north));
        assert!(!set.brings(north) && set.expects(north, Instant::now()), "refused files have a wait of their own");
    }

    #[test]
    fn a_far_view_asks_for_the_tiles_on_this_side_before_the_window_does() {
        let main = TileId { x: 22, y: 22 };
        let [cx, cy] = main.center();
        let position = Vec3::new(cx + 3000.0, cy + 1000.0, 0.0);
        let mut set = NeighbourSet::new(main, empty_level());
        set.follow(position);
        assert!(set.jobs.is_empty(), "the window waits for 8192 u");
        for name in ["23_22", "22_23", "23_23"] {
            set.look_ahead(position);
            set.look_ahead(position);
            assert!(set.jobs == [Job::Load(TileId::parse(name).unwrap())], "{name}, and only once");
            set.jobs.clear();
            set.attach(tile(name), position);
            set.jobs.clear();
        }
        set.look_ahead(position);
        assert!(set.jobs.is_empty(), "the other side is far enough away");
        assert!(set.follow(position).is_empty(), "nothing of it is dropped again");
        let west = Vec3::new(cx - 1000.0, cy + 1000.0, 0.0);
        set.fail(TileId { x: 21, y: 22 });
        set.look_ahead(west);
        assert!(set.jobs == [Job::Load(TileId { x: 21, y: 23 })], "what failed isn't asked for");
        set.jobs.clear();
        set.attach(tile("21_23"), west);
        set.jobs.clear();
        set.look_ahead(west);
        assert!(set.jobs.is_empty(), "there is room for no more");
    }

    #[test]
    fn attaching_the_east_tile_reseams_the_main_one() {
        let main = TileId { x: 22, y: 22 };
        let mut set = NeighbourSet::new(main, empty_level());
        let [cx, cy] = main.center();
        set.attach(tile("23_22"), Vec3::new(cx, cy, 0.0));
        assert!(matches!(set.jobs.pop_front(), Some(Job::Reseam(name)) if name == "22_22"));
        assert!(set.jobs.is_empty());
        let seam = set.seam_levels(main);
        assert!(seam[0].is_some() && seam[1].is_none() && seam[2].is_none());
        assert_eq!(set.stitched_to(TileId { x: 23, y: 23 }), vec![TileId { x: 23, y: 22 }, main]);
        assert!(set.zone_at(Vec3::new(cx + 32768.0, cy, 0.0)).is_some());
        assert!(set.zone_at(Vec3::new(cx, cy, 0.0)).is_none());
        assert_eq!(set.drawn(Vec3::new(cx, cy, 0.0), 6.0), vec!["22_22".to_owned()]);
        assert_eq!(set.drawn(Vec3::new(cx + 12000.0, cy, 0.0), 6.0), vec!["22_22".to_owned(), "23_22".to_owned()]);
        set.window.commit(Direction::PlusX);
        assert_eq!(set.window.sx, -1);
    }

    #[test]
    #[ignore]
    fn walking_west_out_of_heine_loads_and_attaches_22_24_stitched_to_23_24() {
        let Some(root) = std::env::var_os("KILLER_CLIENT_DIR").map(std::path::PathBuf::from) else { return };
        let mut client = Client::open(&root).unwrap();
        let heine = client.load_level("23_24").unwrap();
        let main = TileId { x: 23, y: 24 };
        let mut set = NeighbourSet::new(main, Arc::new(heine.level));
        let [cx, cy] = main.center();
        let position = Vec3::new(cx - 9000.0, cy, -3500.0);
        set.follow(position);
        let Some(Job::Load(tile)) = set.jobs.pop_front() else { panic!("sem pedido de carga") };
        assert_eq!(tile, TileId { x: 22, y: 24 });
        let seam = set.seam_levels(tile);
        assert!(seam[0].is_some() && seam[1].is_none() && seam[2].is_none());
        let loaded = load_neighbour(&root, tile, &ClientOptions::default(), seam).unwrap();
        assert!(loaded.tile.draws > 1000 && loaded.tile.trace.triangles() > 10000);
        assert!(set.attach(loaded.tile, position).is_empty());
        assert!(set.jobs.is_empty());
        set.follow(position);
        assert_eq!(set.window.cx, cx - 8192.0);
        assert!(set.window.pending().is_none());
        assert_eq!(set.drawn(position, 6.0), vec!["23_24".to_owned(), "22_24".to_owned()]);
        assert_eq!(set.drawn(Vec3::new(cx + 100.0, cy, 0.0), 6.0), vec!["23_24".to_owned()]);
        let west_point = Vec3::new(cx - 20000.0, cy, -3500.0);
        assert!(set.zone_at(west_point).is_some());
        assert!(set.ground_at(west_point, &GroundGrid::default()).triangle_count() > 0);
    }

    #[test]
    fn a_request_for_a_tile_the_purge_rule_would_drop_is_cancelled() {
        let main = TileId { x: 22, y: 22 };
        let mut set = NeighbourSet::new(main, empty_level());
        let [cx, cy] = main.center();
        let far = Vec3::new(cx + 3.0 * TILE_SIZE, cy, 0.0);
        set.follow(far);
        assert!(set.jobs.is_empty());
        assert!(set.window.pending().is_none());
        set.jobs.push_back(Job::Load(TileId { x: 23, y: 22 }));
        set.running = Some(Job::Reseam("22_22".into()));
        set.cancel_all();
        assert!(set.jobs.is_empty() && set.running.is_none());
    }

    #[test]
    fn a_failed_tile_is_never_requested_again() {
        let main = TileId { x: 22, y: 22 };
        let mut set = NeighbourSet::new(main, empty_level());
        let [cx, cy] = main.center();
        set.follow(Vec3::new(cx + 9000.0, cy, 0.0));
        assert!(matches!(set.jobs.pop_front(), Some(Job::Load(t)) if t == TileId { x: 23, y: 22 }));
        set.fail(TileId { x: 23, y: 22 });
        set.follow(Vec3::new(cx + 9000.0, cy, 0.0));
        assert!(set.jobs.is_empty());
        assert!(set.window.pending().is_none());
    }
}
