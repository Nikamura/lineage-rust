use crate::ground::GroundGrid;
use crate::trace::{TraceBuilder, TraceMesh};
use killer_assets::cache::{SourceStamp, read_collision, write_collision};
use killer_assets::client::Client;
use killer_assets::collision::resources::PreparedTile;
use killer_assets::options::ClientOptions;
use killer_assets::scene::{MeshDraw, Neighbours, Scene};
use killer_assets::textures::TextureBank;
use killer_platform::slices;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::sync::Arc;
use ue2_level::Level;
use wasm_bindgen::prelude::*;

pub const STAMP: SourceStamp = SourceStamp { size: 0, hash: 0 };
struct Sink { callback: js_sys::Function, hash: u64 }
impl Sink { fn new(callback: js_sys::Function) -> Self { Self { callback, hash: 0xcbf2_9ce4_8422_2325 } } }
impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.callback.call1(&JsValue::NULL, &js_sys::Uint8Array::from(bytes)).map_err(|_| io::Error::other("cache writing unavailable"))?;
        for byte in bytes { self.hash = (self.hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3); }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}
fn error(reason: impl std::fmt::Display) -> JsValue { JsValue::from_str(&reason.to_string()) }

/// What a tile needs besides its scene, for walking on it and looking past it.
pub struct Movement {
    pub ground: GroundGrid,
    /// `None` when the collision data couldn't be read. Whoever needs it then asks for it again.
    pub collision: Option<PreparedTile>,
    pub trace: TraceMesh,
}

impl Movement {
    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        out.write_all(&self.trace.cache_size().to_le_bytes())?;
        self.ground.write_cache(out)?;
        out.write_all(&[u8::from(self.collision.is_some())])?;
        if let Some(collision) = &self.collision { write_collision(&mut *out, collision)?; }
        self.trace.write_cache(out)
    }

    pub async fn read(file: web_sys::Blob) -> Result<Self, String> {
        let mut input = BufReader::with_capacity(1 << 20, killer_platform::fs::File::from_blob(file));
        let mut size = [0; 8];
        input.read_exact(&mut size).map_err(|e| e.to_string())?;
        let ground = GroundGrid::read_cache(&mut input).map_err(|e| e.to_string())?;
        slices::breathe().await;
        let mut present = [0];
        input.read_exact(&mut present).map_err(|e| e.to_string())?;
        let collision = if present[0] == 0 { None } else { Some(read_collision(&mut input).map_err(|e| format!("collision cache: {e:?}"))?) };
        slices::breathe().await;
        let trace = TraceMesh::read_in_slices(input, u64::from_le_bytes(size)).await.map_err(|e| e.to_string())?;
        Ok(Self { ground, collision, trace })
    }
}

fn open(files: &js_sys::Array, settings: &str) -> Result<Client, JsValue> {
    console_error_panic_hook::set_once();
    // Nobody draws here, so a lost network may take its time.
    killer_platform::fs::wait_for_network();
    killer_platform::fs::mount(files)?;
    killer_platform::restore_settings(serde_json::from_str(settings).map_err(error)?).map_err(error)?;
    Client::open(Path::new("/client")).map_err(error)
}

/// Fails if the server refused some of the files for now: what lacks them must not be kept or shown.
fn complete() -> Result<(), JsValue> {
    if killer_platform::fs::gave_up() { Err(error("the server doesn't answer")) } else { Ok(()) }
}

/// Every block has its sum, so that a damaged file is noticed before anybody believes the lengths in it.
fn checked() -> lz4_flex::frame::FrameInfo { lz4_flex::frame::FrameInfo::new().block_checksums(true) }

/// Writes the scene and returns the hash of what was written.
fn write_scene(sink: js_sys::Function, scene: Scene, bank: &TextureBank, consume: impl FnMut(MeshDraw)) -> Result<String, JsValue> {
    let (textures, alpha_maps): (Vec<_>, Vec<_>) = (bank.textures().collect(), bank.alpha_maps().collect());
    let mut writer = BufWriter::with_capacity(1 << 20, lz4_flex::frame::FrameEncoder::with_frame_info(checked(), Sink::new(sink)));
    killer_assets::cache::encode_consuming(&mut writer, &STAMP, scene, &textures, &alpha_maps, consume).map_err(error)?;
    writer.flush().map_err(error)?;
    let sink = writer.into_inner().map_err(error)?.finish().map_err(error)?;
    Ok(format!("{:016x}", sink.hash))
}

fn read_collision_of(client: &mut Client, tile: &str, level: &Arc<Level>) -> Option<PreparedTile> {
    PreparedTile::read(client, tile, level).inspect_err(|reason| log::warn!("colisão do tile {tile}: {reason}")).ok()
}

#[wasm_bindgen]
pub fn prepare_world(files: &js_sys::Array, settings: &str, tile: &str, scene_sink: js_sys::Function, trace_sink: js_sys::Function, progress: Option<js_sys::Function>) -> Result<String, JsValue> {
    let phase = |name: &str| -> Result<(), JsValue> {
        if let Some(callback) = &progress { callback.call1(&JsValue::NULL, &JsValue::from_str(name))?; }
        Ok(())
    };
    phase("read")?;
    let lobby = tile == crate::lobby::LOBBY_MAP;
    let mut client = open(files, settings)?;
    let level = Arc::new(client.load_level(tile).map_err(error)?.level);
    let options = ClientOptions::load(&mut client).map_err(error)?;
    let options = if lobby { ClientOptions { shared_sky: false, ..options } } else { options };
    phase("scene")?;
    let scene = killer_assets::scene::build_scene_with(&mut client, &level, &options, Default::default());
    let ground = (!lobby).then(|| GroundGrid::build(&scene));
    let collision = if lobby { None } else { read_collision_of(&mut client, tile, &level) };
    drop(level);
    // The lobby is opened on every visit: its textures travel with the scene, so installing it reads no package.
    // A map would take hundreds of megabytes of browser storage.
    let mut bank = TextureBank::new();
    if lobby { crate::lobby::prefetch_textures(&mut client, &scene, &mut bank); }
    drop(client);
    phase("encode")?;
    let mut trace = (!lobby).then(|| TraceBuilder::new(&scene));
    let scene_hash = write_scene(scene_sink, scene, &bank, |draw| if let Some(trace) = &mut trace { trace.push(draw); })?;
    drop(bank);
    phase("trace")?;
    let movement = trace.map(TraceBuilder::build).zip(ground).map(|(trace, ground)| Movement { ground, collision, trace });
    phase("trace_write")?;
    let mut writer = BufWriter::with_capacity(1 << 20, Sink::new(trace_sink));
    if let Some(movement) = &movement { movement.write(&mut writer).map_err(error)?; }
    writer.flush().map_err(error)?;
    let trace_hash = format!("{:016x}", writer.get_ref().hash);
    drop(movement);
    complete()?;
    phase("done")?;
    Ok(serde_json::json!({"paths":killer_platform::fs::opened_paths(),"sceneHash":scene_hash,"traceHash":trace_hash}).to_string())
}

/// Prepares a tile beside others, or only its ground when those have changed. `seam` names the tiles to the right, above
/// and in the corner between them, or nothing where there is none. Returns the paths of the files it read.
#[wasm_bindgen]
pub fn prepare_neighbour(files: &js_sys::Array, settings: &str, tile: &str, seam: Vec<String>, ground_only: bool, scene_sink: js_sys::Function, trace_sink: js_sys::Function) -> Result<String, JsValue> {
    let mut client = open(files, settings)?;
    let level = Arc::new(client.load_level(tile).map_err(error)?.level);
    let mut beside = [None, None, None];
    for (level, name) in beside.iter_mut().zip(&seam).filter(|(_, name)| !name.is_empty()) { *level = Some(client.load_level(name).map_err(error)?.level); }
    let around = Neighbours { right: beside[0].as_ref(), top: beside[1].as_ref(), corner: beside[2].as_ref() };
    if ground_only {
        let draws = killer_assets::scene::terrain_draws(&mut client, &level, &killer_assets::scene::zone_lighting(&level), around);
        write_scene(scene_sink, Scene { draws, ..Default::default() }, &TextureBank::new(), drop)?;
        complete()?;
        return serde_json::to_string(&killer_platform::fs::opened_paths()).map_err(error);
    }
    let options = ClientOptions::load(&mut client).map_err(error)?;
    let scene = killer_assets::scene::build_scene_with(&mut client, &level, &options, around);
    let ground = GroundGrid::build(&scene);
    let collision = read_collision_of(&mut client, tile, &level);
    drop((client, level, beside));
    let mut trace = TraceBuilder::new(&scene);
    write_scene(scene_sink, scene, &TextureBank::new(), |draw| trace.push(draw))?;
    let mut writer = BufWriter::with_capacity(1 << 20, Sink::new(trace_sink));
    Movement { ground, collision, trace: trace.build() }.write(&mut writer).and_then(|()| writer.flush()).map_err(error)?;
    complete()?;
    serde_json::to_string(&killer_platform::fs::opened_paths()).map_err(error)
}

#[wasm_bindgen]
pub fn fingerprint_files(files: &js_sys::Array, paths: &str) -> Result<String, JsValue> {
    killer_platform::fs::mount(files)?;
    let paths: Vec<String> = serde_json::from_str(paths).map_err(error)?;
    let mut result = Vec::with_capacity(paths.len());
    let mut buffer = vec![0; 1 << 20];
    for path in paths {
        let mut file = killer_platform::fs::File::open(&path).map_err(error)?;
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        loop {
            let count = file.read(&mut buffer).map_err(error)?;
            if count == 0 { break; }
            for byte in &buffer[..count] { hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3); }
        }
        result.push((path, format!("{hash:016x}")));
    }
    serde_json::to_string(&result).map_err(error)
}

#[wasm_bindgen]
pub fn fingerprint_blob(file: web_sys::Blob) -> Result<String,JsValue> {
    let mut file = killer_platform::fs::File::from_blob(file);
    let mut buffer = vec![0; 1 << 20];
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    loop {
        let count = file.read(&mut buffer).map_err(error)?;
        if count == 0 { break; }
        for byte in &buffer[..count] { hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3); }
    }
    Ok(format!("{hash:016x}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_scene_is_noticed_while_it_is_unpacked() {
        let mut writer = lz4_flex::frame::FrameEncoder::with_frame_info(checked(), Vec::new());
        writer.write_all(&(0..200_000u32).flat_map(u32::to_le_bytes).collect::<Vec<_>>()).unwrap();
        let good = writer.finish().unwrap();
        let unpack = |file: &[u8]| lz4_flex::frame::FrameDecoder::new(file).read_to_end(&mut Vec::new());
        assert_eq!(unpack(&good).unwrap(), 800_000);
        let mut damaged = good.clone();
        damaged[good.len() / 2] ^= 1;
        assert!(unpack(&damaged).is_err());
    }
}
