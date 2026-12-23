//! The shadows under people. The outlines of everybody who gets one go into one texture, side by side, as the sun sees them.
//! They are then laid over the finished world by its depth, so nothing of the world is drawn again: a shadow costs the pixels
//! it can reach. That also puts it on whatever is in view there, from a paved floor to the leaves of a tree.

use bytemuck::{Pod, Zeroable};
use glam::{DMat4, Mat4, Vec2, Vec3, Vec4};

/// The most people with a shadow at once.
pub const MAX_CASTERS: usize = 32;
/// How far from the player people still have one.
pub const RANGE: f32 = 1000.0;
/// How much of the light a shadow takes away.
const OPACITY: f32 = 0.5;
const TILE: u32 = 256;
const COLUMNS: u32 = 8;
const ROWS: u32 = MAX_CASTERS as u32 / COLUMNS;
/// Texels left free around an outline, so that softening doesn't take in the next one.
const BORDER: u32 = 3;
/// How far softening takes an outline beyond the body, as a part of the radius.
const SOFT: f32 = 2.0 * BORDER as f32 / (TILE - 2 * BORDER) as f32;
const OUTLINE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

/// Somebody with a shadow: the space their body takes up along the light, and how far down the light the shadow reaches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caster {
    pub center: Vec3,
    pub radius: f32,
    /// Where the light goes, never upwards.
    pub down: Vec3,
    /// The distance from the center down the light up to which the shadow is whole, and where it ends.
    pub reach: [f32; 2],
    /// Where the shadow starts, measured the same way. Under a low sun the ground at the foot on the sunny side is before the center.
    pub start: f32,
    pub opacity: f32,
    /// The part of the outline that the body takes up: the lowest and highest corner to the right and up, as parts of `radius`.
    pub across: [Vec2; 2],
}

impl Caster {
    /// `light` is a direction along the sun's rays, either way. On level ground the shadow of the head is the farthest part.
    pub fn new(center: Vec3, radius: f32, half_height: f32, light: Vec3, opacity: f32) -> Self {
        let light = light.normalize_or(Vec3::NEG_Z);
        let down = if light.z > 0.0 { -light } else { light };
        let slope = (-down.z).max(0.1);
        // Hats, wings and weapons stand out above the body.
        let height = half_height * 1.3 + 10.0;
        let whole = 2.0 * height / slope - height * slope;
        let sunny_foot = half_height * slope - 0.6 * radius * down.truncate().length();
        Self { center, radius, down, reach: [whole, whole * 1.5 + 30.0], start: sunny_foot.min(0.0), opacity, across: [Vec2::NEG_ONE, Vec2::ONE] }
    }

    fn axes(&self) -> (Vec3, Vec3) {
        let right = self.down.cross(Vec3::Z).normalize_or(Vec3::X);
        (right, right.cross(self.down))
    }

    /// Leaves out what is beside the body, given boxes that hold all of it: their middle and half of each side. The outline
    /// stays as it is, so this changes the cost and not the picture.
    pub fn fit(&mut self, boxes: impl Iterator<Item = (Vec3, [Vec3; 3])>) {
        let (right, up) = self.axes();
        let flat = |at: Vec3| Vec2::new(at.dot(right), at.dot(up)) / self.radius;
        let nothing = (Vec2::INFINITY, Vec2::NEG_INFINITY);
        let (low, high) = boxes.fold(nothing, |(low, high), (middle, sides)| {
            let (middle, half) = (flat(middle - self.center), sides.into_iter().map(|side| flat(side).abs()).sum::<Vec2>());
            (low.min(middle - half), high.max(middle + half))
        });
        if low.cmple(high).all() {
            self.across = [low - SOFT, high + SOFT].map(|corner| corner.clamp(Vec2::NEG_ONE, Vec2::ONE));
        }
    }

    /// From positions relative to the center to the outline.
    pub fn outline(&self) -> Mat4 {
        let (right, up) = self.axes();
        let rows = [(right / self.radius).extend(0.0), (up / self.radius).extend(0.0), (self.down / (8.0 * self.radius)).extend(0.5), Vec4::W];
        Mat4::from_cols_array_2d(&rows.map(|row| row.to_array())).transpose()
    }

    /// A sphere around everything the shadow can fall on.
    pub fn bounds(&self) -> (Vec3, f32) {
        let half = (self.reach[1] - self.start) * 0.5;
        (self.center + self.down * (self.start + half), half.hypot(self.radius * std::f32::consts::SQRT_2))
    }
}

/// How strong the shadows are, given the distances of people from the player, nearest first. Those at the end of the range
/// have a faint one, so that none appears or goes suddenly. In a crowd the range ends at the first person without one.
pub fn opacity(distance: f32, first_without: Option<f32>) -> f32 {
    let end = first_without.map_or(RANGE, |distance| distance.min(RANGE));
    OPACITY * ((end - distance) / (end * 0.2).max(1.0)).clamp(0.0, 1.0)
}

/// The place of a caster's outline in the texture: x, y and side, in texels.
fn tile(index: usize) -> [u32; 3] {
    let index = index as u32;
    [index % COLUMNS * TILE + BORDER, index / COLUMNS * TILE + BORDER, TILE - 2 * BORDER]
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CasterGpu {
    /// Relative to the camera, then the radius.
    center: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    down: [f32; 4],
    /// Both distances of `reach`, then the opacity and `start`.
    reach: [f32; 4],
    /// Corner and size in the texture.
    tile: [f32; 4],
    /// The corners of `across`.
    across: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniform {
    view_proj: [[f32; 4]; 4],
    from_clip: [[f32; 4]; 4],
    casters: [CasterGpu; MAX_CASTERS],
}

struct Laying {
    target: (wgpu::TextureFormat, u32),
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

pub struct Shadows {
    outlines: wgpu::TextureView,
    softened: wgpu::TextureView,
    soften: wgpu::RenderPipeline,
    soften_group: wgpu::BindGroup,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    laying: Option<Laying>,
    count: usize,
}

impl Shadows {
    pub fn new(device: &wgpu::Device) -> Self {
        let texture = |label| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: COLUMNS * TILE, height: ROWS * TILE, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: OUTLINE_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let (outlines, softened) = (texture("shadow outlines"), texture("soft shadow outlines"));
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("shadow softening"), source: wgpu::ShaderSource::Wgsl(include_str!("shadow_soften.wgsl").into()) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("shadow softening"), entries: &[outline_entry(0), sampler_entry(1)] });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let soften_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow softening"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&outlines) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        });
        let soften = pipeline(device, "shadow softening", &layout, &shader, (OUTLINE_FORMAT, 1), None);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("shadows"), size: size_of::<Uniform>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Self { outlines, softened, soften, soften_group, sampler, uniform, laying: None, count: 0 }
    }

    /// What the pipeline of `shadow.wgsl` draws the outline of a body to.
    pub fn outline_target() -> wgpu::ColorTargetState {
        wgpu::ColorTargetState { format: OUTLINE_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL }
    }

    pub fn clear(&mut self) {
        self.count = 0;
    }

    pub fn count(&self) -> usize {
        self.count
    }

    /// Draws the outlines, for which `draw` draws the body of the caster with the given index.
    pub fn outline(&mut self, encoder: &mut wgpu::CommandEncoder, count: usize, mut draw: impl FnMut(&mut wgpu::RenderPass, usize)) {
        self.count = count.min(MAX_CASTERS);
        if self.count == 0 {
            return;
        }
        let mut pass = color_pass(encoder, "shadow outlines", &self.outlines, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT));
        for index in 0..self.count {
            let [x, y, side] = tile(index).map(|texels| texels as f32);
            pass.set_viewport(x, y, side, side, 0.0, 1.0);
            draw(&mut pass, index);
        }
        drop(pass);
        let mut pass = color_pass(encoder, "shadow softening", &self.softened, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT));
        let full = |tiles: u32| tiles * TILE;
        pass.set_scissor_rect(0, 0, full((self.count as u32).min(COLUMNS)), full((self.count as u32).div_ceil(COLUMNS)));
        pass.set_pipeline(&self.soften);
        pass.set_bind_group(0, &self.soften_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Whether the depth of the world can be read, which its texture must have been made for.
    pub fn can_read(depth: &wgpu::TextureView) -> bool {
        depth.texture().usage().contains(wgpu::TextureUsages::TEXTURE_BINDING)
    }

    /// Darkens what is in `color` where `casters` keep the light off it. `view_proj` takes positions relative to `eye`.
    #[allow(clippy::too_many_arguments)]
    pub fn lay(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, (color, format): (&wgpu::TextureView, wgpu::TextureFormat), depth: &wgpu::TextureView, casters: &[Caster], view_proj: Mat4, eye: Vec3) {
        let texels = [(COLUMNS * TILE) as f32, (ROWS * TILE) as f32];
        let mut uniform = Uniform { view_proj: view_proj.to_cols_array_2d(), from_clip: from_clip(view_proj).to_cols_array_2d(), casters: Zeroable::zeroed() };
        for (index, (gpu, caster)) in uniform.casters.iter_mut().zip(&casters[..self.count]).enumerate() {
            let (right, up) = caster.axes();
            let [x, y, side] = tile(index).map(|texels| texels as f32);
            *gpu = CasterGpu {
                center: (caster.center - eye).extend(caster.radius).to_array(),
                right: right.extend(0.0).to_array(),
                up: up.extend(0.0).to_array(),
                down: caster.down.extend(0.0).to_array(),
                reach: [caster.reach[0], caster.reach[1], caster.opacity, caster.start],
                tile: [x / texels[0], y / texels[1], side / texels[0], side / texels[1]],
                across: [caster.across[0].x, caster.across[0].y, caster.across[1].x, caster.across[1].y],
            };
        }
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        let target = (format, depth.texture().sample_count());
        if self.laying.as_ref().is_none_or(|laying| laying.target != target) {
            self.laying = Some(laying(device, target));
        }
        let Some(laying) = &self.laying else { return };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadows"),
            layout: &laying.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(depth) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.softened) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadows"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: color, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }, depth_slice: None })],
            // Without operations it is only read, so the shader may read it as well.
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: depth, depth_ops: None, stencil_ops: None }),
            ..Default::default()
        });
        pass.set_pipeline(&laying.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..36, 0..self.count as u32);
    }
}

/// The way back from the picture to positions. The far plane is so much farther than the near one that this takes `f64`.
fn from_clip(view_proj: Mat4) -> Mat4 {
    let exact: DMat4 = view_proj.as_dmat4();
    exact.inverse().as_mat4()
}

fn outline_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None }
}

fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None }
}

fn color_pass<'a>(encoder: &'a mut wgpu::CommandEncoder, label: &str, view: &wgpu::TextureView, load: wgpu::LoadOp<wgpu::Color>) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store }, depth_slice: None })],
        ..Default::default()
    })
}

fn pipeline(device: &wgpu::Device, label: &str, layout: &wgpu::BindGroupLayout, shader: &wgpu::ShaderModule, (format, samples): (wgpu::TextureFormat, u32), over_world: Option<wgpu::BlendState>) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: &[Some(layout)], immediate_size: 0 });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState { module: shader, entry_point: Some("vs_main"), buffers: &[], compilation_options: Default::default() },
        fragment: Some(wgpu::FragmentState { module: shader, entry_point: Some("fs_main"), targets: &[Some(wgpu::ColorTargetState { format, blend: over_world, write_mask: wgpu::ColorWrites::ALL })], compilation_options: Default::default() }),
        // Of the space a shadow can fall in only the far sides, which are in view from inside it too, and only where the world
        // is in front of them. Elsewhere the space hangs in the air, so the graphics card skips it early.
        primitive: wgpu::PrimitiveState { cull_mode: over_world.map(|_| wgpu::Face::Front), ..Default::default() },
        depth_stencil: over_world.map(|_| wgpu::DepthStencilState { format: crate::pipeline::DEPTH_FORMAT, depth_write_enabled: Some(false), depth_compare: Some(wgpu::CompareFunction::GreaterEqual), stencil: Default::default(), bias: Default::default() }),
        multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
        multiview_mask: None,
        cache: None,
    })
}

fn laying(device: &wgpu::Device, target: (wgpu::TextureFormat, u32)) -> Laying {
    let multisampled = target.1 > 1;
    // The samples of a pixel can show different surfaces, so each one gets the shadow of its own.
    let (texture, sample) = if multisampled { ("texture_depth_multisampled_2d", ", @builtin(sample_index) sample: u32") } else { ("texture_depth_2d", "") };
    let source = include_str!("shadows.wgsl").replace("DEPTH_TEXTURE", texture).replace("/* SAMPLE_INPUT */", sample).replace("/* SAMPLE */ 0", if multisampled { "sample" } else { "0" });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("shadows"), source: wgpu::ShaderSource::Wgsl(source.into()) });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("shadows"),
        entries: &[
            wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None },
            wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled }, count: None },
            outline_entry(2),
            sampler_entry(3),
        ],
    });
    let blend = wgpu::BlendState { color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add }, alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add } };
    let pipeline = pipeline(device, "shadows", &layout, &shader, target, Some(blend));
    Laying { target, layout, pipeline }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shadow_points_away_from_the_sun_whichever_way_its_direction_is_given() {
        let sun = Vec3::new(0.3, 0.1, 0.8);
        let caster = |light| Caster::new(Vec3::new(1.0, 2.0, 3.0), 40.0, 23.0, light, 1.0);
        assert_eq!(caster(sun), caster(-sun));
        assert!(caster(sun).down.z < 0.0);
        assert_eq!(caster(Vec3::new(0.0, 0.0, 10.0)).down, Vec3::NEG_Z);
    }

    #[test]
    fn the_reach_covers_the_shadow_of_the_head_on_level_ground() {
        for light in [Vec3::NEG_Z, Vec3::new(1.0, 0.0, -1.0), Vec3::new(0.87, 0.43, -0.43)] {
            let caster = Caster::new(Vec3::ZERO, 40.0, 23.0, light, 1.0);
            let head = Vec3::new(0.0, 0.0, 23.0);
            let on_ground = head + caster.down * (46.0 / -caster.down.z);
            assert!((on_ground.z + 23.0).abs() < 1e-3);
            assert!(on_ground.dot(caster.down) < caster.reach[0] && caster.reach[0] < caster.reach[1]);
        }
    }

    #[test]
    fn the_shadow_starts_at_the_foot_on_the_sunny_side() {
        for light in [Vec3::NEG_Z, Vec3::new(1.0, 0.0, -1.0), Vec3::new(0.87, 0.43, -0.43)] {
            let caster = Caster::new(Vec3::ZERO, 40.0, 23.0, light, 1.0);
            let foot = caster.down.truncate().normalize_or_zero() * -15.0;
            assert!(foot.extend(-23.0).dot(caster.down) >= caster.start && caster.start <= 0.0, "{light}: {}", caster.start);
        }
    }

    #[test]
    fn the_outline_keeps_the_body_inside_its_tile() {
        let caster = Caster::new(Vec3::ZERO, 40.0, 23.0, Vec3::new(0.5, 0.2, -0.7), 1.0);
        for direction in [Vec3::X, Vec3::Y, Vec3::Z, caster.down, Vec3::ONE.normalize()] {
            for side in [-1.0, 1.0] {
                let clip = caster.outline() * (direction * side * 39.9).extend(1.0);
                assert!(clip.x.abs() <= clip.w && clip.y.abs() <= clip.w && (0.0..=clip.w).contains(&clip.z), "{clip:?}");
            }
        }
    }

    #[test]
    fn a_fitted_box_holds_the_body_and_little_else() {
        let center = Vec3::new(1000.0, 2000.0, 300.0);
        let mut caster = Caster::new(center, 80.0, 23.0, Vec3::new(1.0, 0.0, -1.0), 1.0);
        assert_eq!(caster.across, [Vec2::NEG_ONE, Vec2::ONE]);
        let (right, up) = caster.axes();
        // A slender body, and an arm held out to one side.
        let body = (center, [Vec3::X * 8.0, Vec3::Y * 8.0, Vec3::Z * 24.0]);
        let arm = (center + Vec3::Y * 20.0, [Vec3::X * 2.0, Vec3::Y * 20.0, Vec3::Z * 2.0]);
        caster.fit([body, arm].into_iter());
        let [low, high] = caster.across;
        for (middle, sides) in [body, arm] {
            for corner in 0..8 {
                let at = middle - center + (0..3).map(|side| sides[side] * if corner >> side & 1 == 0 { -1.0 } else { 1.0 }).sum::<Vec3>();
                let at = Vec2::new(at.dot(right), at.dot(up)) / caster.radius;
                assert!(at.cmpge(low).all() && at.cmple(high).all(), "{at} outside {low} {high}");
            }
        }
        let size = high - low;
        assert!(size.x * size.y < 4.0 * 0.3, "{size}");
        // More than the outline has room for is never asked for.
        caster.fit([(center, [Vec3::X * 500.0, Vec3::Y * 500.0, Vec3::Z * 500.0])].into_iter());
        assert_eq!(caster.across, [Vec2::NEG_ONE, Vec2::ONE]);
        let before = caster;
        caster.fit(std::iter::empty());
        assert_eq!(caster, before);
    }

    #[test]
    fn nobody_at_the_end_of_the_range_has_a_strong_shadow() {
        assert_eq!(opacity(0.0, None), OPACITY);
        assert_eq!(opacity(RANGE * 0.7, None), OPACITY);
        assert_eq!(opacity(RANGE, None), 0.0);
        assert!(opacity(290.0, Some(300.0)) < OPACITY * 0.2);
        assert_eq!(opacity(300.0, Some(300.0)), 0.0);
        assert_eq!(opacity(0.0, Some(0.0)), 0.0);
    }
}
