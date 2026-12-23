//! Brings the player into a map. With a map that the preparation worker made this happens in slices, so that the loading
//! screen keeps moving; without one it has to be built here, all at once.

use crate::preparation::Movement;
use crate::runtime::{Map, Page, Runtime, options::Video};
use crate::scene_install::{Draws, install_tile};
use crate::stage::{Stage, Staged};
use crate::table_cache::SessionTables;
use killer_assets::client::{Client, DatTables};
use killer_assets::options::ClientOptions;
use killer_assets::scene::actor_lighting::LightMap;
use killer_assets::scene::{Neighbours, Scene, build_scene_with, emitters, sky};
use killer_assets::textures::{BankSource, TextureBank};
use killer_assets::weather::Weather;
use killer_platform::{lost_reads, slices};
use killer_platform::time::Instant;
use killer_render::renderer::Renderer;
use std::path::Path;
use std::sync::Arc;

/// The scene and the data for moving in it, from the preparation worker.
pub type Prepared = (web_sys::Blob, web_sys::Blob);

pub struct World {
    pub runtime: Runtime,
    pub tables: Arc<DatTables>,
    pub weather: Weather,
    pub video: Video,
    pub stats: serde_json::Value,
}

pub struct Order {
    pub tile: String,
    pub prepared: Option<Prepared>,
    pub page: Page,
    pub adapter: wgpu::Adapter,
    pub tables: SessionTables,
    /// Hears how long the stages took.
    pub report: Box<dyn Fn(&str, f64)>,
}

pub fn load(order: Order) -> Staged<Result<World, String>> {
    Staged::new(async move |stage| run(stage, order).await)
}

/// Builds the scene of a map nobody has prepared. The renderer has to wait for it.
async fn build(stage: &Stage, mut client: Client, tile: String, level: Arc<ue2_level::Level>, options: ClientOptions) -> (Client, Scene, Movement) {
    let mut scene = build_scene_with(&mut client, &level, &options, Neighbours::default());
    drop(level);
    let (client, scene) = stage.with(move |renderer| {
        let mut bank = TextureBank::new();
        renderer.add_tile(&tile, &scene, &mut BankSource { bank: &mut bank, catalog: client.catalog() });
        scene.lightmaps = Vec::new();
        client.catalog().release_files();
        (client, scene)
    }).await;
    let ground = crate::ground::GroundGrid::build(&scene);
    let (lights, zones) = (scene.lights.clone(), scene.zones.clone());
    let trace = crate::trace::TraceMesh::from_owned_scene(scene);
    (client, Scene { lights, zones, ..Default::default() }, Movement { ground, collision: None, trace })
}

async fn run(stage: Stage, order: Order) -> Result<World, String> {
    let Order { tile, prepared, page, adapter, tables, report } = order;
    let started = Instant::now();
    let tile_name = tile.clone();
    let mut last = 0.0;
    let mut stages = serde_json::json!({"tile":tile});
    // The loading screen knows only some of the stages.
    let mut mark = |name: &str| {
        let now = started.elapsed().as_secs_f64() * 1000.0;
        stages[format!("{name}_ms")] = serde_json::json!(now - last);
        last = now;
        if !matches!(name, "movement" | "sky" | "tables") { report(name, now); }
    };
    let mut client = Client::open(Path::new("/client")).map_err(|e| e.to_string())?;
    slices::breathe().await;
    let level = Arc::new(client.read_later(|client| client.load_level(&tile)).await.map_err(|e| e.to_string())?.level);
    slices::breathe().await;
    let options = ClientOptions::load(&mut client).map_err(|e| e.to_string())?;
    let weather = lost_reads::spared(|| Weather::load(&mut client)).map_err(|e| e.to_string())?;
    slices::breathe().await;
    let (wanted, size) = (options.clone(), page.size);
    let (mut client, video, device) = stage.with(move |renderer| {
        let video = lost_reads::spared(|| Video::load(&mut client, &wanted, renderer, &adapter, size));
        if let Ok(video) = &video {
            renderer.clear();
            renderer.reload_texture_detail(video.texture_detail(), &mut BankSource { bank: &mut TextureBank::new(), catalog: client.catalog() });
        }
        (client, video, renderer.device().clone())
    }).await;
    let video = video?;
    mark("read");
    // The main tile has no name of its own.
    let main = String::new();
    let (scene, mut movement);
    if let Some((file, movement_file)) = prepared {
        let (mut opened, draws) = Draws::open(file)?;
        opened.emitters = emitters::build_in_slices(&mut client, &level, &options).await;
        mark("scene");
        (client, scene) = install_tile(&stage, client, &main, opened, draws, |_| ()).await?;
        mark("upload");
        movement = Movement::read(movement_file, &level).await?;
        mark("movement");
    } else {
        mark("scene");
        (client, scene, movement) = build(&stage, client, main, level.clone(), options.clone()).await;
        mark("upload");
    }
    if movement.collision.is_none() { movement.collision = crate::preparation::read_collision_of(&mut client, &tile_name, &level); }
    slices::breathe().await;
    let sky = if options.shared_sky { client.read_later(|client| sky::load_shared(client, &options)).await } else { None };
    if let Some(mut sky) = sky {
        let draws = Draws::of(&mut sky);
        (client, _) = install_tile(&stage, client, "sky", sky, draws, |_| ()).await?;
    }
    mark("sky");
    // Hidden behind the loading screen until the player is there.
    stage.with(|renderer| for tile in ["", "sky"] { renderer.set_tile_visible(tile, false); }).await;
    let lights = LightMap::new_in_slices(&level, &scene.lights).await;
    let tables = lost_reads::spared_in_slices(tables.load_in_slices(&mut client)).await.map_err(|e| e.to_string())?;
    mark("tables");
    let map = Map { level, lights, zones: scene.zones.len(), ground: movement.ground, trace: movement.trace, collision: movement.collision };
    // The interface has a default for everything it may lack, and must not keep the player out.
    let runtime = lost_reads::spared_in_slices(Runtime::new(client, map, device, page, tables.clone())).await?;
    mark("runtime");
    stages["runtime"] = serde_json::json!(runtime.loading_profile);
    stages["total_ms"] = serde_json::json!(started.elapsed().as_secs_f64() * 1000.0);
    Ok(World { runtime, tables, weather, video, stats: stages })
}

/// Loads a world now, however long it takes. It fails with `lost_reads::REFUSED` if the server refused some of its files.
pub fn load_now(order: Order, renderer: &mut Renderer) -> Result<World, String> {
    let (lost, all) = (lost_reads::count(), lost_reads::count_all());
    let world = load(order).finish(renderer);
    if lost_reads::count() != lost || (world.is_err() && lost_reads::count_all() != all) { return Err(lost_reads::REFUSED.into()); }
    world
}
