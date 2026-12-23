use killer_assets::textures::{TextureData, TextureFormatKind};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::sync::{Arc, Weak};
use ue2_assets::{Mip, TextureFormat, decode_rgba};
use wgpu::util::DeviceExt;

pub use killer_assets::textures::TextureSource;

pub type SharedView = Arc<wgpu::TextureView>;
/// Views to put in the place of others, by the address of the one they replace.
pub type Replacements = FxHashMap<*const wgpu::TextureView, SharedView>;

const SWEEP_FLOOR: usize = 256;

/// The sizes that a file holds of a texture, and what it says about their use.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sizes {
    width: u32,
    height: u32,
    count: usize,
    lod: (i32, i32),
}

impl Sizes {
    fn of(data: &TextureData, lod: Option<(i32, i32)>) -> Self {
        let lod = lod.unwrap_or_else(|| {
            let maximum = (0..data.mips.len()).position(|level| {
                let w = (data.width >> level).max(1);
                let h = (data.height >> level).max(1);
                !(w >= 64 && (h >= 64 || w >= 256 || h >= 256))
            }).unwrap_or(data.mips.len().saturating_sub(1));
            (0, maximum as i32)
        });
        Self { width: data.width, height: data.height, count: data.mips.len(), lod }
    }

    /// The largest one that a texture detail draws. Without a detail that is the largest of all.
    fn first(&self, detail: Option<i32>) -> usize {
        let Some(detail) = detail else { return 0 };
        crate::video::first_texture_mip(self.width, self.height, detail, self.lod.0, self.lod.1).min(self.count.saturating_sub(1))
    }
}

/// Where a texture on the graphics card came from, to put another size of it in its place.
#[derive(Clone)]
struct Origin {
    paths: Vec<String>,
    dimension: wgpu::TextureViewDimension,
    /// One for each path.
    sizes: Vec<Sizes>,
    detail: Option<i32>,
}

impl Origin {
    fn fits(&self, detail: Option<i32>) -> bool {
        self.sizes.iter().all(|sizes| sizes.first(self.detail) == sizes.first(detail))
    }

    /// How many of the sizes in `texture` a lower detail leaves out. `None` when it lacks one that `detail` draws.
    fn surplus(&self, texture: &wgpu::Texture, detail: Option<i32>) -> Option<u32> {
        let sizes = self.sizes.first().filter(|first| self.sizes.iter().all(|sizes| sizes == *first))?;
        let surplus = sizes.first(detail).checked_sub(sizes.first(self.detail))? as u32;
        (surplus < texture.mip_level_count()).then_some(surplus)
    }
}

struct Held {
    view: Weak<wgpu::TextureView>,
    size: [f32; 2],
    /// `None` when the texture has only one size.
    origin: Option<Origin>,
}

/// A texture in use that has another size than the texture detail asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct OutdatedTexture {
    key: String,
    /// What has to be read to replace it. Nothing when the graphics card has the right size already.
    pub files: Vec<String>,
}

pub struct GpuTextures {
    views: FxHashMap<String, Held>,
    white: SharedView,
    white_array: SharedView,
    white_cube: SharedView,
    bc_supported: bool,
    texture_detail: Option<i32>,
    wet: RefCell<WetRuntime>,
    sweep_at: usize,
    pub no_fractal_anim: bool,
}

struct WetState {
    definition: Arc<l2_catalog::WetTexture>,
    simulation: ue2_assets::wet::WaterSimulation,
    prime_current: u8,
}

struct WetTarget {
    path: String,
    texture: wgpu::Texture,
    layer: u32,
}

struct WetRuntime {
    states: FxHashMap<String, WetState>,
    targets: FxHashMap<u32, Vec<WetTarget>>,
    random: ue2_assets::wet::FireRandom,
}

impl Default for WetRuntime {
    fn default() -> Self {
        Self { states: FxHashMap::default(), targets: FxHashMap::default(), random: ue2_assets::wet::FireRandom::from_seed(1) }
    }
}

fn layered_key(dimension: wgpu::TextureViewDimension, paths: &[String]) -> String {
    format!("{:?}#{}", dimension, paths.iter().map(|path| path.to_lowercase()).collect::<Vec<_>>().join("|"))
}

/// The name under which the pictures of a material stage are kept.
pub fn array_key(paths: &[String]) -> String {
    layered_key(wgpu::TextureViewDimension::D2Array, paths)
}

pub fn alpha_key(path: &str) -> String {
    format!("D2#alpha#{}", path.to_lowercase())
}

fn white_data() -> Arc<TextureData> {
    Arc::new(TextureData { width: 1, height: 1, format: TextureFormatKind::Rgba8, mips: vec![vec![255, 255, 255, 255]] })
}

impl GpuTextures {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let bc_supported = device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let white = white_data();
        let (white_view, _) = upload_layers(device, queue, std::slice::from_ref(&white), wgpu::TextureViewDimension::D2, bc_supported);
        let (white_array, _) = upload_layers(device, queue, std::slice::from_ref(&white), wgpu::TextureViewDimension::D2Array, bc_supported);
        let faces: Vec<Arc<TextureData>> = (0..6).map(|_| white.clone()).collect();
        let (white_cube, _) = upload_layers(device, queue, &faces, wgpu::TextureViewDimension::Cube, bc_supported);
        Self { views: FxHashMap::default(), white: white_view, white_array, white_cube, bc_supported, texture_detail: None, wet: RefCell::new(WetRuntime::default()), sweep_at: SWEEP_FLOOR, no_fractal_anim: false }
    }

    fn cached(&self, key: &str) -> Option<(SharedView, [f32; 2])> {
        let held = self.views.get(key)?;
        Some((held.view.upgrade()?, held.size))
    }

    fn remember(&mut self, key: String, entry: &(SharedView, [f32; 2]), origin: Option<Origin>) {
        self.views.insert(key, Held { view: Arc::downgrade(&entry.0), size: entry.1, origin });
        if self.views.len() >= self.sweep_at {
            self.views.retain(|_, held| held.view.strong_count() > 0);
            self.sweep_at = (self.views.len() * 2).max(SWEEP_FLOOR);
        }
    }

    pub fn white(&self) -> SharedView {
        self.white.clone()
    }

    pub fn white_array(&self) -> SharedView {
        self.white_array.clone()
    }

    pub fn white_cube(&self) -> SharedView {
        self.white_cube.clone()
    }

    pub fn len(&self) -> usize {
        self.views.values().filter(|held| held.view.strong_count() > 0).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn collect_unused(&mut self) {
        self.views.retain(|_, held| held.view.strong_count() > 0);
        self.sweep_at = (self.views.len() * 2).max(SWEEP_FLOOR);
        if self.wet.get_mut().targets.is_empty() {
            *self.wet.get_mut() = WetRuntime::default();
        }
    }

    /// Textures loaded from now on have the size of `detail`. The ones in use keep theirs until `resize`.
    pub fn set_texture_detail(&mut self, detail: i32) {
        self.texture_detail = Some(detail);
    }

    /// The textures in use that have another size than the texture detail asks for.
    pub fn outdated(&self) -> Vec<(SharedView, OutdatedTexture)> {
        self.views.iter().filter_map(|(key, held)| {
            let view = held.view.upgrade()?;
            let origin = held.origin.as_ref().filter(|origin| !origin.fits(self.texture_detail))?;
            let files = if origin.surplus(view.texture(), self.texture_detail).is_some() { Vec::new() } else { origin.paths.clone() };
            Some((view, OutdatedTexture { key: key.clone(), files }))
        }).collect()
    }

    pub fn is_outdated(&self, texture: &OutdatedTexture) -> bool {
        self.views.get(&texture.key).is_some_and(|held| held.view.strong_count() > 0 && held.origin.as_ref().is_some_and(|origin| !origin.fits(self.texture_detail)))
    }

    /// Makes `texture` in the size that the texture detail asks for, and returns the one in use with the one to put in its
    /// place. `None` when nobody uses it any more, or when it has the right size by now.
    pub fn resize(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, copies: &mut wgpu::CommandEncoder, source: &mut dyn TextureSource, texture: &OutdatedTexture) -> Option<(SharedView, SharedView)> {
        let held = self.views.get(&texture.key)?;
        let old = held.view.upgrade()?;
        let origin = held.origin.as_ref().filter(|origin| !origin.fits(self.texture_detail))?;
        let (entry, origin) = match origin.surplus(old.texture(), self.texture_detail) {
            Some(surplus) => ((shrink(device, copies, old.texture(), origin.dimension, surplus), held.size), Origin { detail: self.texture_detail, ..origin.clone() }),
            None => {
                let (paths, dimension) = (origin.paths.clone(), origin.dimension);
                self.read(device, queue, source, &paths, dimension)
            }
        };
        self.remember(texture.key.clone(), &entry, Some(origin));
        Some((old, entry.0))
    }

    fn read(&self, device: &wgpu::Device, queue: &wgpu::Queue, source: &mut dyn TextureSource, paths: &[String], dimension: wgpu::TextureViewDimension) -> ((SharedView, [f32; 2]), Origin) {
        let (layers, sizes): (Vec<_>, Vec<_>) = paths.iter().map(|path| self.texture_data(source, path)).unzip();
        let mut entry = upload_layers(device, queue, &layers, dimension, self.bc_supported);
        if let (Some(path), Some(sizes)) = (paths.first(), sizes.first()) && !path.is_empty() {
            entry.1 = [sizes.width as f32, sizes.height as f32];
        }
        (entry, Origin { paths: paths.to_vec(), dimension, sizes, detail: self.texture_detail })
    }

    fn texture_data(&self, source: &mut dyn TextureSource, path: &str) -> (Arc<TextureData>, Sizes) {
        let data = if path.is_empty() { white_data() } else { source.texture(path) };
        let lod = if data.mips.len() > 1 { source.texture_lod(path) } else { Some((0, 0)) };
        let sizes = Sizes::of(&data, lod);
        let first = sizes.first(self.texture_detail);
        if first == 0 { return (data, sizes); }
        (Arc::new(TextureData { width: (data.width >> first).max(1), height: (data.height >> first).max(1), format: data.format, mips: data.mips[first..].to_vec() }), sizes)
    }

    pub fn release_material(&mut self, slot: u32) {
        if self.wet.get_mut().targets.remove(&slot).is_some() {
            let prefix=format!("wet#{slot}#");
            self.views.retain(|key,_| !key.starts_with(&prefix));
            let runtime = self.wet.get_mut();
            let used: std::collections::HashSet<_> = runtime.targets.values().flatten().map(|target| target.path.as_str()).collect();
            runtime.states.retain(|path, _| used.contains(path.as_str()));
        }
    }

    /// Whether the material of `slot` has a texture that moves by itself.
    pub fn is_water(&self, slot: u32) -> bool {
        self.wet.borrow().targets.contains_key(&slot)
    }

    pub fn evaluate_material(&self, queue: &wgpu::Queue, slot: u32, time: f64) {
        let mut runtime = self.wet.borrow_mut();
        let WetRuntime { states, targets, random } = &mut *runtime;
        let Some(targets) = targets.get(&slot) else { return; };
        for target in targets {
            let Some(state) = states.get_mut(&target.path) else { continue; };
            state.definition.evaluate_with_animation(&mut state.simulation,&mut state.prime_current,time,random,self.no_fractal_anim);
            let bytes = state.definition.rgba(&state.simulation.pixels);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &target.texture, mip_level: 0, origin: wgpu::Origin3d { x:0, y:0, z:target.layer }, aspect: wgpu::TextureAspect::All },
                &bytes,
                wgpu::TexelCopyBufferLayout { offset:0, bytes_per_row:Some(state.simulation.width as u32*4), rows_per_image:Some(state.simulation.height as u32) },
                wgpu::Extent3d { width:state.simulation.width as u32, height:state.simulation.height as u32, depth_or_array_layers:1 },
            );
        }
    }

    pub fn material_array_view(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, source: &mut dyn TextureSource, paths: &[String], slot: u32) -> SharedView {
        let definitions: Vec<_> = paths.iter().map(|path| source.wet_texture(path)).collect();
        if definitions.iter().all(Option::is_none) { return self.array_view(device,queue,source,paths); }
        let key = format!("wet#{slot}#{}", paths.join("|").to_lowercase());
        if let Some(entry)=self.cached(&key) { return entry.0.clone(); }
        let layers: Vec<_> = paths.iter().zip(&definitions).map(|(path,definition)| {
            if let Some(wet)=definition {
                Arc::new(TextureData { width:wet.simulation.width as u32,height:wet.simulation.height as u32,format:TextureFormatKind::Rgba8,mips:vec![wet.rgba(&wet.source)] })
            } else { self.texture_data(source, path).0 }
        }).collect();
        let entry=upload_layers(device,queue,&layers,wgpu::TextureViewDimension::D2Array,self.bc_supported);
        let runtime=self.wet.get_mut();
        for (layer,(path,definition)) in paths.iter().zip(definitions).enumerate() {
            if let Some(definition)=definition {
                let path=path.to_lowercase();
                runtime.states.entry(path.clone()).or_insert_with(||WetState { simulation:definition.simulation.clone(),definition,prime_current:0 });
                runtime.targets.entry(slot).or_default().push(WetTarget { path,texture:entry.0.texture().clone(),layer:layer as u32 });
            }
        }
        self.remember(key, &entry, None);
        entry.0
    }

    pub fn view(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, source: &mut dyn TextureSource, path: &str) -> SharedView {
        self.sized_view(device, queue, source, path).0
    }

    /// The names of what is here already, as `array_key` and `alpha_key` make them.
    pub fn held(&self) -> impl Iterator<Item = &String> {
        self.views.iter().filter(|(_, held)| held.view.strong_count() > 0).map(|(key, _)| key)
    }

    pub fn sized_view(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, source: &mut dyn TextureSource, path: &str) -> (SharedView, [f32; 2]) {
        if path.is_empty() {
            return (self.white.clone(), [1.0, 1.0]);
        }
        self.layered_view(device, queue, source, std::slice::from_ref(&path.to_owned()), wgpu::TextureViewDimension::D2)
    }

    pub fn alpha_map_view(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, source: &mut dyn TextureSource, path: &str) -> SharedView {
        let key = alpha_key(path);
        if let Some(entry) = self.cached(&key) {
            return entry.0.clone();
        }
        let data = if path.is_empty() { white_data() } else { source.alpha_map(path) };
        let entry = upload_layers(device, queue, std::slice::from_ref(&data), wgpu::TextureViewDimension::D2, self.bc_supported);
        self.remember(key, &entry, None);
        entry.0
    }

    pub fn array_view(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, source: &mut dyn TextureSource, paths: &[String]) -> SharedView {
        if paths.is_empty() || paths[0].is_empty() {
            return self.white_array.clone();
        }
        self.layered_view(device, queue, source, paths, wgpu::TextureViewDimension::D2Array).0
    }

    pub fn cube_view(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, source: &mut dyn TextureSource, faces: &[String; 6]) -> SharedView {
        self.layered_view(device, queue, source, faces, wgpu::TextureViewDimension::Cube).0
    }

    pub fn projector_facing(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> SharedView {
        let key = "ProjectorFacingCube32";
        if let Some(entry) = self.cached(key) { return entry.0.clone(); }
        let faces: Vec<_> = killer_assets::scene::projectors::facing_cube(32).into_iter().map(|data| Arc::new(TextureData {
            width: 32, height: 32, format: TextureFormatKind::Rgba8, mips: vec![data],
        })).collect();
        let entry = upload_layers(device, queue, &faces, wgpu::TextureViewDimension::Cube, self.bc_supported);
        self.remember(key.to_owned(), &entry, None);
        entry.0
    }

    pub fn data_array_view(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, key: &str, layers: &[Arc<TextureData>]) -> SharedView {
        let key = format!("D2Array#data#{key}");
        if let Some(entry) = self.cached(&key) {
            return entry.0.clone();
        }
        let entry = upload_layers(device, queue, layers, wgpu::TextureViewDimension::D2Array, self.bc_supported);
        self.remember(key, &entry, None);
        entry.0
    }

    fn layered_view(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, source: &mut dyn TextureSource, paths: &[String], dimension: wgpu::TextureViewDimension) -> (SharedView, [f32; 2]) {
        let key = layered_key(dimension, paths);
        if let Some(entry) = self.cached(&key) {
            return entry;
        }
        let (entry, origin) = self.read(device, queue, source, paths, dimension);
        let has_sizes = origin.sizes.iter().any(|sizes| sizes.count > 1);
        self.remember(key, &entry, has_sizes.then_some(origin));
        entry
    }
}

#[derive(Clone, Copy)]
enum Compressed {
    Bc1,
    Bc2,
    Bc3,
}

fn compressed_kind(format: TextureFormatKind) -> Option<Compressed> {
    match format {
        TextureFormatKind::Bc1 => Some(Compressed::Bc1),
        TextureFormatKind::Bc2 => Some(Compressed::Bc2),
        TextureFormatKind::Bc3 => Some(Compressed::Bc3),
        TextureFormatKind::Rgba8 => None,
    }
}

fn bc_wgpu_format(kind: Compressed) -> wgpu::TextureFormat {
    match kind {
        Compressed::Bc1 => wgpu::TextureFormat::Bc1RgbaUnorm,
        Compressed::Bc2 => wgpu::TextureFormat::Bc2RgbaUnorm,
        Compressed::Bc3 => wgpu::TextureFormat::Bc3RgbaUnorm,
    }
}

fn dxt_format(kind: Compressed) -> TextureFormat {
    match kind {
        Compressed::Bc1 => TextureFormat::Dxt1,
        Compressed::Bc2 => TextureFormat::Dxt3,
        Compressed::Bc3 => TextureFormat::Dxt5,
    }
}

fn decode_mips_to_rgba8(width: u32, height: u32, format: TextureFormat, mips: &[Vec<u8>]) -> Vec<Vec<u8>> {
    mips.iter()
        .enumerate()
        .map(|(level, bytes)| {
            let mip_width = (width >> level).max(1);
            let mip_height = (height >> level).max(1);
            let mip = Mip { width: mip_width, height: mip_height, data: bytes };
            decode_rgba(format, &mip, None).unwrap_or_else(|_| vec![0u8; (mip_width * mip_height * 4) as usize])
        })
        .collect()
}

fn usable(data: &TextureData) -> bool {
    data.width > 0 && data.height > 0 && !data.mips.is_empty()
}

fn same_layout(a: &TextureData, b: &TextureData) -> bool {
    a.width == b.width && a.height == b.height && a.format == b.format && a.mips.len() == b.mips.len()
}

/// Resizing copies the smaller sizes of a texture from one to the other.
const TEXTURE_USES: wgpu::TextureUsages = wgpu::TextureUsages::TEXTURE_BINDING.union(wgpu::TextureUsages::COPY_DST).union(wgpu::TextureUsages::COPY_SRC);

fn shared_view(texture: &wgpu::Texture, dimension: wgpu::TextureViewDimension) -> SharedView {
    Arc::new(texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(dimension), ..Default::default() }))
}

/// `texture` without its `surplus` largest sizes.
fn shrink(device: &wgpu::Device, copies: &mut wgpu::CommandEncoder, texture: &wgpu::Texture, dimension: wgpu::TextureViewDimension, surplus: u32) -> SharedView {
    let size = texture.size().mip_level_size(surplus, texture.dimension());
    let small = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: texture.mip_level_count() - surplus,
        sample_count: 1,
        dimension: texture.dimension(),
        format: texture.format(),
        usage: TEXTURE_USES,
        view_formats: &[],
    });
    for level in 0..small.mip_level_count() {
        let place = |texture, mip_level| wgpu::TexelCopyTextureInfo { texture, mip_level, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All };
        copies.copy_texture_to_texture(place(texture, level + surplus), place(&small, level), size.mip_level_size(level, small.dimension()).physical_size(small.format()));
    }
    shared_view(&small, dimension)
}

fn upload_layers(device: &wgpu::Device, queue: &wgpu::Queue, layers: &[Arc<TextureData>], dimension: wgpu::TextureViewDimension, bc_supported: bool) -> (SharedView, [f32; 2]) {
    let fallback = white_data();
    let first = layers.first().filter(|data| usable(data)).cloned().unwrap_or(fallback.clone());
    let wanted = if dimension == wgpu::TextureViewDimension::Cube { 6 } else { layers.len().max(1) };
    let layers: Vec<Arc<TextureData>> = (0..wanted).map(|index| layers.get(index).filter(|data| same_layout(data, &first)).cloned().unwrap_or_else(|| first.clone())).collect();
    let mut format = wgpu::TextureFormat::Rgba8Unorm;
    let mut bytes = Vec::with_capacity(layers.iter().map(|data| data.mips.iter().map(Vec::len).sum::<usize>()).sum());
    let mut mip_count = 0;
    for data in &layers {
        let (layer_format, mips): (_, std::borrow::Cow<'_, [Vec<u8>]>) = match compressed_kind(data.format) {
            None => (wgpu::TextureFormat::Rgba8Unorm, std::borrow::Cow::Borrowed(data.mips.as_slice())),
            Some(bc) if bc_supported => (bc_wgpu_format(bc), std::borrow::Cow::Borrowed(data.mips.as_slice())),
            Some(bc) => (wgpu::TextureFormat::Rgba8Unorm, std::borrow::Cow::Owned(decode_mips_to_rgba8(data.width, data.height, dxt_format(bc), &data.mips))),
        };
        format = layer_format;
        mip_count = mips.len() as u32;
        for mip in mips.iter() {
            bytes.extend_from_slice(mip);
        }
    }
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: first.width, height: first.height, depth_or_array_layers: layers.len() as u32 },
            mip_level_count: mip_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: TEXTURE_USES,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &bytes,
    );
    (shared_view(&texture, dimension), [first.width as f32, first.height as f32])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headless::Headless;
    use TextureFormatKind::{Bc1, Bc2, Bc3, Rgba8};
    use wgpu::TextureViewDimension::{Cube, D2, D2Array};

    /// Files with every size of a texture. No two files and no two sizes have the same bytes.
    struct Files {
        width: u32,
        height: u32,
        format: TextureFormatKind,
        /// The number of one that is half as large as the others.
        small: Option<usize>,
        reads: usize,
    }

    impl TextureSource for Files {
        fn texture(&mut self, path: &str) -> Arc<TextureData> {
            self.reads += 1;
            let number: usize = path.parse().unwrap();
            let half = u32::from(self.small == Some(number));
            let (width, height) = (self.width >> half, self.height >> half);
            let mips = (0..3).map(|level| {
                let (w, h) = ((width >> level) as usize, (height >> level) as usize);
                let length = match self.format { Rgba8 => w * h * 4, Bc1 => w * h / 2, Bc2 | Bc3 => w * h };
                (0..length).map(|at| (at * 7 + level * 31 + number * 53) as u8).collect()
            }).collect();
            Arc::new(TextureData { width, height, format: self.format, mips })
        }
    }

    fn load(gpu: &Headless, textures: &mut GpuTextures, files: &mut Files, dimension: wgpu::TextureViewDimension) -> SharedView {
        let (device, queue) = (gpu.renderer.device(), gpu.renderer.queue());
        let paths = ["0", "1", "2", "3", "4", "5"].map(str::to_owned);
        match dimension {
            Cube => textures.cube_view(device, queue, files, &paths),
            D2Array => textures.array_view(device, queue, files, &paths[..3]),
            _ => textures.view(device, queue, files, "0"),
        }
    }

    /// Resizes what is outdated and returns what is left to read for it, with the view it replaces and the new one.
    fn resize(gpu: &Headless, textures: &mut GpuTextures, files: &mut Files) -> (Vec<String>, SharedView, SharedView) {
        let (device, queue) = (gpu.renderer.device(), gpu.renderer.queue());
        let outdated = textures.outdated();
        assert_eq!(outdated.len(), 1);
        let (view, texture) = &outdated[0];
        assert!(textures.is_outdated(texture));
        let mut copies = device.create_command_encoder(&Default::default());
        let (old, new) = textures.resize(device, queue, &mut copies, files, texture).unwrap();
        queue.submit([copies.finish()]);
        assert!(Arc::ptr_eq(view, &old));
        assert!(!textures.is_outdated(texture) && textures.outdated().is_empty());
        (texture.files.clone(), old, new)
    }

    /// The dimensions, the format and the bytes of every size on the graphics card.
    fn contents(gpu: &Headless, view: &SharedView) -> (wgpu::Extent3d, wgpu::TextureFormat, Vec<Vec<u8>>) {
        let (device, queue) = (gpu.renderer.device(), gpu.renderer.queue());
        let texture = view.texture();
        let format = texture.format();
        let mips = (0..texture.mip_level_count()).map(|mip_level| {
            let size = texture.size().mip_level_size(mip_level, texture.dimension()).physical_size(format);
            let (block_width, block_height) = format.block_dimensions();
            let row = size.width / block_width * format.block_copy_size(None).unwrap();
            let (padded, rows) = (row.div_ceil(256) * 256, size.height / block_height);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: u64::from(padded * rows * size.depth_or_array_layers), usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture, mip_level, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(rows) } },
                size,
            );
            queue.submit([encoder.finish()]);
            buffer.slice(..).map_async(wgpu::MapMode::Read, |mapped| mapped.unwrap());
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let bytes = buffer.slice(..).get_mapped_range().unwrap();
            bytes.chunks(padded as usize).flat_map(|padded| &padded[..row as usize]).copied().collect()
        }).collect();
        (texture.size(), format, mips)
    }

    #[test]
    fn a_lower_detail_comes_from_the_graphics_card_and_equals_the_one_from_the_file() {
        let gpu = Headless::new(4, 4).unwrap();
        let new = || GpuTextures::new(gpu.renderer.device(), gpu.renderer.queue());
        for format in [Rgba8, Bc1, Bc2, Bc3] {
            for (width, height, dimension) in [(256, 256, D2), (512, 128, D2), (128, 512, D2Array), (256, 256, Cube)] {
                let mut files = Files { width, height, format, small: None, reads: 0 };
                let (mut textures, mut fresh) = (new(), new());
                textures.set_texture_detail(0);
                let sharp = load(&gpu, &mut textures, &mut files, dimension);
                assert!(textures.outdated().is_empty());
                let mut in_use = sharp.clone();
                for detail in [1, 2] {
                    textures.set_texture_detail(detail);
                    let reads = files.reads;
                    let (missing, _, lower) = resize(&gpu, &mut textures, &mut files);
                    assert!(missing.is_empty() && files.reads == reads, "{format:?} {dimension:?}: reads {missing:?}");
                    assert_eq!(lower.texture().width(), width >> detail);
                    fresh.set_texture_detail(detail);
                    fresh.views.clear();
                    let from_file = load(&gpu, &mut fresh, &mut files, dimension);
                    assert!(contents(&gpu, &lower) == contents(&gpu, &from_file), "{format:?} {dimension:?} {width}x{height}, detail {detail}");
                    in_use = lower;
                }
                textures.set_texture_detail(0);
                let reads = files.reads;
                let (missing, old, back) = resize(&gpu, &mut textures, &mut files);
                assert!(Arc::ptr_eq(&old, &in_use));
                assert_eq!(missing.len(), files.reads - reads, "each file is read once");
                assert!(contents(&gpu, &back) == contents(&gpu, &sharp), "{format:?} {dimension:?} {width}x{height} again");
            }
        }
    }

    #[test]
    fn a_texture_keeps_the_size_that_the_interface_lays_it_out_with() {
        let gpu = Headless::new(4, 4).unwrap();
        let (device, queue) = (gpu.renderer.device(), gpu.renderer.queue());
        let mut files = Files { width: 256, height: 128, format: Rgba8, small: None, reads: 0 };
        let mut textures = GpuTextures::new(device, queue);
        let (mut in_use, size) = textures.sized_view(device, queue, &mut files, "0");
        assert_eq!(size, [256.0, 128.0]);
        for detail in [2, 0] {
            textures.set_texture_detail(detail);
            let (_, old, new) = resize(&gpu, &mut textures, &mut files);
            assert!(Arc::ptr_eq(&old, &in_use));
            let size;
            (in_use, size) = textures.sized_view(device, queue, &mut files, "0");
            assert!(Arc::ptr_eq(&in_use, &new) && size == [256.0, 128.0]);
        }
    }

    #[test]
    fn frames_of_different_sizes_are_read_again() {
        let gpu = Headless::new(4, 4).unwrap();
        let mut files = Files { width: 256, height: 256, format: Bc1, small: Some(1), reads: 0 };
        let new = || GpuTextures::new(gpu.renderer.device(), gpu.renderer.queue());
        let (mut textures, mut fresh) = (new(), new());
        let sharp = load(&gpu, &mut textures, &mut files, D2Array);
        textures.set_texture_detail(1);
        let (missing, old, lower) = resize(&gpu, &mut textures, &mut files);
        assert_eq!(missing, ["0", "1", "2"]);
        assert!(Arc::ptr_eq(&old, &sharp));
        fresh.set_texture_detail(1);
        let from_file = load(&gpu, &mut fresh, &mut files, D2Array);
        assert!(contents(&gpu, &lower) == contents(&gpu, &from_file));
    }

    #[test]
    fn only_what_is_in_use_and_has_another_size_is_outdated() {
        let gpu = Headless::new(4, 4).unwrap();
        let (device, queue) = (gpu.renderer.device(), gpu.renderer.queue());
        let mut textures = GpuTextures::new(device, queue);
        // Nothing is left out of a texture this small.
        let mut files = Files { width: 64, height: 64, format: Rgba8, small: None, reads: 0 };
        let _icon = textures.view(device, queue, &mut files, "7");
        let mut files = Files { width: 256, height: 256, ..files };
        let large = load(&gpu, &mut textures, &mut files, D2);
        textures.set_texture_detail(2);
        let outdated = textures.outdated();
        assert_eq!(outdated.len(), 1);
        let _frames = load(&gpu, &mut textures, &mut files, D2Array);
        assert_eq!(textures.outdated().len(), 1, "what is loaded now has the right size");
        drop((outdated[0].0.clone(), large));
        let texture = outdated.into_iter().next().unwrap().1;
        assert!(!textures.is_outdated(&texture) && textures.outdated().is_empty(), "nobody uses it any more");
        let mut copies = device.create_command_encoder(&Default::default());
        assert!(textures.resize(device, queue, &mut copies, &mut files, &texture).is_none());
    }
}
