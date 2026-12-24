//! Brings a scene to the graphics card in slices. What a picture needs is read before its turn comes, so that no slice
//! waits for a file.

use crate::ground::GroundBuilder;
use crate::preparation::{Movement, read_collision_of};
use crate::stage::Stage;
use crate::trace::TraceBuilder;
use killer_assets::cache::{DrawSummary, SceneReader};
use killer_assets::client::Client;
use killer_assets::scene::emitters::EmitterAsset;
use killer_assets::scene::movers::MovingAsset;
use killer_assets::scene::sky::flare_material;
use killer_assets::options::ClientOptions;
use killer_assets::scene::{MeshDraw, Neighbours, Scene, build_scene_in_slices};
use killer_assets::textures::{BankSource, TextureBank, TextureData, TextureSource};
use killer_platform::deferred_io::{self, Ticket};
use killer_platform::slices;
use killer_render::renderer::TileInstall;
use killer_render::textures::{alpha_key, array_key};
use l2_catalog::{Material, StageSource};
use std::collections::{HashSet, VecDeque};
use std::io::Read;
use std::rc::Rc;
use std::sync::Arc;
use ue2_level::Level;

/// Draws that are read ahead, so that their files are asked for together.
const AHEAD: usize = 512;
const AHEAD_BYTES: usize = 16 << 20;
/// Draws that go to the graphics card in one step.
const TOGETHER: usize = 64;
const TOGETHER_BYTES: usize = 1 << 20;
const TOGETHER_PICTURE_BYTES: usize = 4 << 20;
/// Pictures kept in memory after the graphics card has them.
const BANK_BYTES: usize = 32 << 20;

/// Where the draws of a scene come from.
pub enum Draws {
    Built(std::vec::IntoIter<MeshDraw>, DrawSummary),
    Prepared(Box<SceneReader<Box<dyn Read>>>),
}

impl Draws {
    pub fn of(scene: &mut Scene) -> Self {
        let summary = DrawSummary::of(&scene.draws);
        Self::Built(std::mem::take(&mut scene.draws).into_iter(), summary)
    }

    /// Opens a scene that a preparation worker made.
    pub fn open(file: web_sys::Blob) -> Result<(Scene, Self), String> {
        let file = std::io::BufReader::with_capacity(1 << 20, killer_platform::fs::File::from_blob(file));
        let input: Box<dyn Read> = Box::new(lz4_flex::frame::FrameDecoder::new(file));
        let (scene, reader) = SceneReader::open(input, &crate::preparation::STAMP).map_err(|e| format!("scene cache: {e:?}"))?;
        Ok((scene, Self::Prepared(Box::new(reader))))
    }

    fn summary(&self) -> DrawSummary {
        match self {
            Self::Built(_, summary) => *summary,
            Self::Prepared(reader) => reader.summary,
        }
    }

    fn next(&mut self) -> Result<Option<MeshDraw>, String> {
        match self {
            Self::Built(draws, _) => Ok(draws.next()),
            Self::Prepared(reader) => reader.next_draw().map_err(|e| format!("scene cache: {e:?}")),
        }
    }
}

/// What was brought to the graphics card, for those who count.
#[derive(Clone, Copy, Debug, Default)]
pub struct Totals {
    pub draws: usize,
    pub triangles: usize,
}

impl Totals {
    pub fn count(&mut self, draw: &MeshDraw) {
        self.draws += 1;
        self.triangles += draw.world_index_count() / 3;
    }
}

enum Piece {
    Draw(Box<MeshDraw>),
    Emitter(EmitterAsset),
    Mover(MovingAsset),
    /// The coronas, the sun, the moon and their flares.
    Lights,
}

struct Waiting {
    piece: Piece,
    /// `None` once `pictures` holds everything that isn't on the graphics card yet.
    missing: Option<Ticket>,
    pictures: Vec<Arc<TextureData>>,
}

/// The files, and what is known about the pictures in them.
struct Library {
    client: Client,
    bank: TextureBank,
    /// On the graphics card.
    held: HashSet<String>,
    /// Those of which it is known whether they are water.
    seen: HashSet<String>,
}

/// The pictures of one material stage, as the renderer asks for them.
fn stage_paths(source: &StageSource) -> Vec<String> {
    match source {
        StageSource::Texture(texture) => {
            let frames = if texture.animated() { texture.frames.as_slice() } else { &[] };
            std::iter::once(&texture.path).chain(frames).cloned().collect()
        }
        StageSource::Cubemap(cubemap) => cubemap.faces.to_vec(),
        StageSource::Factor | StageSource::Diffuse | StageSource::ProjectorFacing => Vec::new(),
    }
}

impl Library {
    /// Reads what the materials need. The pictures stay in the bank for as long as somebody has what this returns.
    fn read(&mut self, materials: &[(&Material, Option<&str>)]) -> Result<Vec<Arc<TextureData>>, Ticket> {
        let (mut textures, mut masks, mut unseen) = (Vec::new(), Vec::new(), Vec::new());
        for (material, mask) in materials {
            for stage in &material.stages {
                let paths = stage_paths(&stage.source);
                let held = matches!(stage.source, StageSource::Texture(_)) && self.held.contains(&array_key(&paths));
                for path in paths.into_iter().filter(|path| !path.is_empty()) {
                    if !self.seen.contains(&path) { unseen.push(path.clone()); }
                    if !held { textures.push(path); }
                }
            }
            if let Some(mask) = mask.filter(|mask| !mask.is_empty() && !self.held.contains(&alpha_key(mask))) { masks.push(mask.to_owned()); }
        }
        if unseen.is_empty() && textures.is_empty() && masks.is_empty() { return Ok(Vec::new()); }
        let missing: Vec<_> = textures.iter().filter(|path| !self.bank.has_texture(path)).collect();
        if !(unseen.is_empty() && missing.is_empty() && masks.is_empty()) {
            // What a blocked attempt puts into its bank doesn't count.
            let mut bank = TextureBank::new();
            let client = &mut self.client;
            let read = |client: &mut Client| {
                for path in missing { bank.texture(client.catalog(), path); }
                for mask in &masks { bank.alpha_map(client.catalog(), mask); }
                for path in &unseen { BankSource { bank: &mut bank, catalog: client.catalog() }.wet_texture(path); }
            };
            // Outside of a slice everything is read at once, and waited for.
            if slices::active() { client.attempt(read)?; } else { read(client); }
            self.bank.absorb(bank);
            self.seen.extend(unseen);
        }
        let catalog = self.client.catalog();
        let mut pictures: Vec<_> = textures.iter().map(|path| self.bank.texture(catalog, path)).collect();
        pictures.extend(masks.iter().map(|mask| self.bank.alpha_map(catalog, mask)));
        Ok(pictures)
    }

    fn read_piece(&mut self, piece: &Piece, scene: &Scene) -> Result<Vec<Arc<TextureData>>, Ticket> {
        fn of(draw: &MeshDraw) -> (&Material, Option<&str>) { (&draw.material, draw.mask.as_deref()) }
        match piece {
            Piece::Draw(draw) => self.read(&[of(draw)]),
            Piece::Emitter(asset) => {
                let draws = asset.parts.iter().flat_map(|part| part.draws.iter().map(of).chain(part.projector_materials.iter().flatten().map(|(_, material)| (material, None))));
                self.read(&draws.collect::<Vec<_>>())
            }
            Piece::Mover(asset) => self.read(&asset.draws.iter().chain(asset.grades.iter().flatten()).map(of).collect::<Vec<_>>()),
            Piece::Lights => {
                let flares: Vec<_> = scene.flares.iter().map(|flare| flare_material(&flare.texture)).collect();
                let materials = scene.coronas.iter().map(|light| &light.material).chain(scene.sky_bodies.iter().map(|body| &body.material)).chain(&flares);
                self.read(&materials.map(|material| (material, None)).collect::<Vec<_>>())
            }
        }
    }

    /// Notes what the draws have brought to the graphics card.
    fn note(&mut self, draws: &[MeshDraw]) {
        for draw in draws {
            for stage in draw.material.stages.iter().filter(|stage| matches!(stage.source, StageSource::Texture(_))) {
                self.held.insert(array_key(&stage_paths(&stage.source)));
            }
            if let Some(mask) = &draw.mask { self.held.insert(alpha_key(mask)); }
        }
    }
}

struct Installer {
    library: Library,
    tile: TileInstall,
}

fn bytes(draw: &MeshDraw) -> usize {
    size_of_val(draw.vertices.as_slice()) + size_of_val(draw.indices.as_slice())
}

/// The tile was taken away while it was being installed.
pub const GONE: &str = "the tile is gone";

impl Installer {
    /// Brings all the pieces to the graphics card, in their order.
    async fn install(mut self, stage: &Stage, scene: &Rc<Scene>, mut draws: Draws, mut last: VecDeque<Piece>, mut each: impl FnMut(&MeshDraw)) -> Result<Self, String> {
        let (mut waiting, mut ahead) = (VecDeque::<Waiting>::new(), 0);
        let mut more = true;
        loop {
            while waiting.len() < AHEAD && ahead < AHEAD_BYTES {
                slices::breathe().await;
                let draw = if more { draws.next()? } else { None };
                more = draw.is_some();
                let Some(piece) = draw.map(|draw| Piece::Draw(Box::new(draw))).or_else(|| last.pop_front()) else { break };
                if let Piece::Draw(draw) = &piece { ahead += bytes(draw); each(draw); }
                let (missing, pictures) = match self.library.read_piece(&piece, scene) {
                    Ok(pictures) => (None, pictures),
                    Err(missing) => (Some(missing), Vec::new()),
                };
                waiting.push_back(Waiting { piece, missing, pictures });
                // The first step may as well begin before everything is read ahead.
                if waiting.len() % TOGETHER == 0 && waiting[0].missing.is_none() { break; }
            }
            deferred_io::dispatch();
            if waiting.is_empty() { return Ok(self.pack(stage).await); }
            let (mut batch, mut size, mut pictures, mut picture_size) = (Vec::new(), 0, Vec::<Arc<TextureData>>::new(), 0);
            let mut other = None;
            while other.is_none() && batch.len() < TOGETHER && size < TOGETHER_BYTES && picture_size < TOGETHER_PICTURE_BYTES && let Some(first) = waiting.front_mut() {
                if let Some(missing) = &first.missing {
                    if !deferred_io::ready(missing) { break; }
                    match self.library.read_piece(&first.piece, scene) {
                        Ok(read) => { first.missing = None; first.pictures = read; }
                        Err(missing) => { first.missing = Some(missing); break; }
                    }
                }
                if !batch.is_empty() && !matches!(first.piece, Piece::Draw(_)) { break; }
                let Some(first) = waiting.pop_front() else { break };
                picture_size += first.pictures.iter().flat_map(|picture| &picture.mips).map(Vec::len).sum::<usize>();
                pictures.extend(first.pictures);
                match first.piece {
                    Piece::Draw(draw) => { size += bytes(&draw); batch.push(*draw); }
                    piece => other = Some(piece),
                }
            }
            ahead -= size;
            if batch.is_empty() && other.is_none() {
                deferred_io::dispatch();
                slices::pause().await;
                continue;
            }
            let there;
            (self, there) = stage.with(move |renderer| {
                let source = &mut BankSource { bank: &mut self.library.bank, catalog: self.library.client.catalog() };
                let there = match &other {
                    None => renderer.install_draws(&mut self.tile, &batch, source),
                    Some(Piece::Emitter(asset)) => renderer.install_emitters(&self.tile, std::slice::from_ref(asset), source),
                    Some(Piece::Mover(asset)) => renderer.install_movers(&self.tile, std::slice::from_ref(asset), source),
                    Some(_) => true,
                };
                self.library.note(&batch);
                drop(pictures);
                (self, there)
            }).await;
            if !there { return Err(GONE.into()); }
            self.library.bank.trim_over(BANK_BYTES);
            slices::breathe().await;
        }
    }

    /// Puts the draws of one material next to each other, a few at a time.
    async fn pack(mut self, stage: &Stage) -> Self {
        loop {
            slices::breathe().await;
            let more;
            (self, more) = stage.with(move |renderer| { let more = renderer.pack_draws(&mut self.tile); (self, more) }).await;
            if !more { return self; }
        }
    }
}

async fn library(stage: &Stage, client: Client) -> Library {
    let held = stage.with(|renderer| renderer.held_textures()).await;
    Library { client, bank: TextureBank::new(), held, seen: HashSet::new() }
}

/// Puts a scene on the graphics card as the tile `name`, for `Renderer::show_tile`. The scene comes back without its
/// lightmaps and its draws.
pub async fn install_tile(stage: &Stage, client: Client, name: &str, mut scene: Scene, draws: Draws, each: impl FnMut(&MeshDraw)) -> Result<(Client, Scene), String> {
    let library = library(stage, client).await;
    let lightmaps = std::mem::take(&mut scene.lightmaps);
    let last = scene.emitters.drain(..).map(Piece::Emitter).chain(std::mem::take(&mut scene.moving).into_iter().map(Piece::Mover)).chain([Piece::Lights]).collect();
    let scene = Rc::new(scene);
    let (name, summary, begun) = (name.to_owned(), draws.summary(), scene.clone());
    let mut tile = stage.with(move |renderer| renderer.begin_tile(&name, &begun, summary)).await;
    for group in lightmaps {
        slices::breathe().await;
        tile = stage.with(move |renderer| { renderer.install_lightmap(&tile, &group); tile }).await;
    }
    let installer = Installer { library, tile }.install(stage, &scene, draws, last, each).await?;
    let done = scene.clone();
    let (mut client, there) = stage.with(move |renderer| {
        let Library { mut client, mut bank, .. } = installer.library;
        let there = renderer.finish_tile(installer.tile, &done, &mut BankSource { bank: &mut bank, catalog: client.catalog() });
        (client, there)
    }).await;
    client.catalog().release_files();
    if !there { return Err(GONE.into()); }
    Ok((client, Rc::into_inner(scene).ok_or("the scene is still in use")?))
}

/// A tile that was built here and not by a preparation worker.
pub struct Built {
    pub client: Client,
    /// Without its lightmaps and its draws.
    pub scene: Scene,
    pub movement: Movement,
    pub totals: Totals,
}

/// Builds a tile and puts it on the graphics card, as `install_tile` does. `names` are those of its files and of what is
/// shown. The draws are let go as soon as the card has them, because a phone has little memory. For the
/// same reason the collision data comes last.
pub async fn build_tile(stage: &Stage, mut client: Client, names: (&str, &str), level: &Arc<Level>, options: &ClientOptions, around: Neighbours<'_>) -> Result<Built, String> {
    let mut scene = build_scene_in_slices(&mut client, level, options, around).await;
    client.catalog().release_files();
    slices::breathe().await;
    let (mut ground, mut trace, mut totals) = (GroundBuilder::new(&scene), TraceBuilder::new(&scene), Totals::default());
    let draws = Draws::of(&mut scene);
    let (mut client, scene) = install_tile(stage, client, names.1, scene, draws, |draw| { totals.count(draw); ground.push(draw); trace.push(draw); }).await?;
    let ground = ground.build();
    slices::breathe().await;
    let trace = trace.build_in_slices().await;
    slices::breathe().await;
    let collision = client.read_later(|client| read_collision_of(client, names.0, level)).await;
    Ok(Built { client, scene, movement: Movement { ground, collision, trace }, totals })
}

/// Prepares new ground for a tile that is there already, for `Renderer::exchange_draws`. Returns its draws.
pub async fn install_ground(stage: &Stage, client: Client, name: &str, draws: Draws) -> Result<Vec<MeshDraw>, String> {
    let library = library(stage, client).await;
    let name = name.to_owned();
    let tile = stage.with(move |renderer| renderer.begin_exchange(&name)).await;
    let mut ground = Vec::new();
    Installer { library, tile }.install(stage, &Rc::default(), draws, VecDeque::new(), |draw| ground.push(draw.clone())).await?;
    Ok(ground)
}
