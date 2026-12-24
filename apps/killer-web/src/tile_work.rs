//! Loads the tiles beside the main one while the game goes on: a worker of its own prepares them, and each frame installs a
//! little of what it made. A page without that worker, as on a phone, builds them here, also a little in each frame.

use crate::preparation::Movement;
use crate::scene_install::{self, Draws, Totals};
use crate::stage::{Stage, Staged};
use crate::tiles::{Job, NeighbourSet, NeighbourTile, neighbours_of};
use killer_assets::client::Client;
use killer_assets::collision::resources::PreparedTile;
use killer_assets::options::ClientOptions;
use killer_assets::scene::{MeshDraw, Scene, terrain_draws_in_slices, zone_lighting};
use killer_assets::scene::actor_lighting::LightMap;
use killer_assets::scene::emitters;
use killer_assets::tiles::TileId;
use killer_platform::lost_reads::REFUSED;
use killer_platform::slices;
use killer_platform::time::Duration;
use killer_render::renderer::Renderer;
use std::path::Path;
use std::sync::Arc;
use std::task::Poll;
use ue2_level::Level;

/// What it may take of each frame.
const BUDGET: Duration = Duration::from_millis(4);
/// The same where the tile is also built here, which is several times the work.
const BUILD_BUDGET: Duration = Duration::from_millis(8);

/// Everything is ready but not in use yet: the picture and what people walk on change together.
pub enum Done {
    Loaded(Box<NeighbourTile>, Option<PreparedTile>),
    /// The new ground of a tile that is there already.
    Ground(String, Vec<MeshDraw>),
}

/// What the page's worker is asked to prepare.
struct Order {
    id: u32,
    text: String,
    sent: bool,
}

#[derive(Default)]
pub struct TileWork {
    /// Whether a worker prepares tiles for us.
    pub enabled: bool,
    orders: u32,
    order: Option<Order>,
    install: Option<Staged<Result<Done, String>>>,
}

impl TileWork {
    /// Orders what `job` needs, and the answer comes through `prepared` or `failed`. Without a worker it begins to build.
    /// Returns false when there is nothing to work on.
    pub fn start(&mut self, job: &Job, neighbours: &NeighbourSet, options: &ClientOptions) -> bool {
        if !self.enabled {
            self.install = match job {
                Job::Load(tile) => Some(build(tile.name(), options.clone(), neighbours.seam_levels(*tile))),
                Job::Reseam(name) => level_of(neighbours, name).map(|(id, level)| build_ground(name.clone(), if *name == neighbours.window.main.name() { String::new() } else { name.clone() }, level, neighbours.seam_levels(id))),
            };
            return self.install.is_some();
        }
        let (tile, ground) = match job {
            Job::Load(tile) => (*tile, false),
            Job::Reseam(name) => match TileId::parse(name) { Some(tile) => (tile, true), None => return false },
        };
        let beside = [tile.offset(1, 0), tile.offset(0, 1), tile.offset(1, 1)];
        let seam = beside.map(|tile| if neighbours.is_loaded(tile) { tile.name() } else { String::new() });
        self.orders += 1;
        let text = serde_json::json!({"id":self.orders,"tile":tile.name(),"seam":seam,"ground":ground}).to_string();
        self.order = Some(Order { id: self.orders, text, sent: false });
        true
    }

    /// What is to be prepared, once for each order.
    pub fn take_order(&mut self) -> Option<String> {
        let order = self.order.as_mut().filter(|order| !order.sent)?;
        order.sent = true;
        Some(order.text.clone())
    }

    /// Whether somebody still wants what was ordered.
    pub fn waiting(&self) -> bool {
        self.order.is_some()
    }

    /// Whether this is an answer to the last order. The ones before it don't matter any more.
    pub fn accept(&mut self, id: u32) -> bool {
        self.order.take_if(|order| order.id == id).is_some()
    }

    pub fn install(&mut self, work: Staged<Result<Done, String>>) {
        self.install = Some(work);
    }

    pub fn advance(&mut self, renderer: &mut Renderer) -> Poll<Result<Done, String>> {
        let Some(install) = &mut self.install else { return Poll::Pending };
        let mut result = install.advance_behind(renderer, if self.enabled { BUDGET } else { BUILD_BUDGET });
        // A tile with holes is worse than none.
        if install.lost() { result = Poll::Ready(Err(REFUSED.into())); }
        if result.is_ready() { self.install = None; }
        result
    }

    pub fn cancel(&mut self) {
        self.order = None;
        self.install = None;
    }
}

pub fn load(tile: String, options: ClientOptions, scene: web_sys::Blob, movement: web_sys::Blob) -> Staged<Result<Done, String>> {
    Staged::new(async move |stage: Stage| {
        let mut client = Client::open(Path::new("/client")).map_err(|e| e.to_string())?;
        slices::breathe().await;
        let level = Arc::new(client.read_later(|client| client.load_level(&tile)).await.map_err(|e| e.to_string())?.level);
        slices::breathe().await;
        let (mut scene, draws) = Draws::open(scene)?;
        scene.emitters = emitters::build_in_slices(&mut client, &level, &options).await;
        let lighting = LightMap::new_in_slices(&level, &scene.lights).await;
        let Movement { ground, collision, trace } = Movement::read(movement, &level).await?;
        let zones = scene.zones.len();
        let mut totals = Totals::default();
        drop(scene_install::install_tile(&stage, client, &tile, scene, draws, |draw| totals.count(draw)).await?);
        let bsp_tree = level.bsp_tree.clone();
        Ok(Done::Loaded(Box::new(NeighbourTile { name: tile, trace, ground, bsp_tree, zones, lighting, level, draws: totals.draws, triangles: totals.triangles }), collision))
    })
}

/// Like `load`, for a tile that nobody has prepared.
fn build(tile: String, options: ClientOptions, seam: [Option<Arc<Level>>; 3]) -> Staged<Result<Done, String>> {
    Staged::new(async move |stage: Stage| {
        let mut client = Client::open(Path::new("/client")).map_err(|e| e.to_string())?;
        slices::breathe().await;
        let level = Arc::new(client.read_later(|client| client.load_level(&tile)).await.map_err(|e| e.to_string())?.level);
        slices::breathe().await;
        let built = scene_install::build_tile(&stage, client, (&tile, &tile), &level, &options, neighbours_of(&seam)).await?;
        let lighting = LightMap::new_in_slices(&level, &built.scene.lights).await;
        let Movement { ground, collision, trace } = built.movement;
        let bsp_tree = level.bsp_tree.clone();
        Ok(Done::Loaded(Box::new(NeighbourTile { name: tile, trace, ground, bsp_tree, zones: built.scene.zones.len(), lighting, level, draws: built.totals.draws, triangles: built.totals.triangles }), collision))
    })
}

/// Like `ground`, for ground that nobody has prepared.
fn build_ground(tile: String, shown: String, level: Arc<Level>, seam: [Option<Arc<Level>>; 3]) -> Staged<Result<Done, String>> {
    Staged::new(async move |stage: Stage| {
        let mut client = Client::open(Path::new("/client")).map_err(|e| e.to_string())?;
        slices::breathe().await;
        let draws = terrain_draws_in_slices(&mut client, &level, &zone_lighting(&level), neighbours_of(&seam)).await;
        let draws = Draws::of(&mut Scene { draws, ..Default::default() });
        Ok(Done::Ground(tile, scene_install::install_ground(&stage, client, &shown, draws).await?))
    })
}

/// `shown` is what the renderer calls the tile, which is nothing for the main one.
pub fn ground(tile: String, shown: String, scene: web_sys::Blob) -> Staged<Result<Done, String>> {
    Staged::new(async move |stage: Stage| {
        let client = Client::open(Path::new("/client")).map_err(|e| e.to_string())?;
        slices::breathe().await;
        let (_, draws) = Draws::open(scene)?;
        Ok(Done::Ground(tile, scene_install::install_ground(&stage, client, &shown, draws).await?))
    })
}

/// The level of a tile by its name, for a job that may have outlived it.
pub fn level_of(neighbours: &NeighbourSet, name: &str) -> Option<(TileId, Arc<Level>)> {
    let tile = TileId::parse(name)?;
    Some((tile, neighbours.level_of(tile)?))
}
