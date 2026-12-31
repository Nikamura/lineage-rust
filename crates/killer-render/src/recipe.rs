//! The fragment shader of a material, written out for exactly the stages, light and tests it uses.
//!
//! One shader for every material had to decide all of that again for each pixel, and because some materials discard pixels,
//! it kept GPUs that drop hidden surfaces before shading them from ever doing so. In a town it took ten times the power.

use crate::pipeline::{MAX_STAGES, MaterialGpu};
use std::fmt::Write;

const STATIC_MESH: u8 = 0;
const BSP: u8 = 1;
const TERRAIN: u8 = 2;
const ACTOR: u8 = 3;
const SPRITE: u8 = 4;
const PARTICLE: u8 = 5;
const PROJECTOR: u8 = 6;

const DISABLE: u32 = 23;
const PRE_MODULATE: u8 = 24;
const DOT_PRODUCT: u8 = 26;

const CUBE: u8 = 1;
const FACTOR: u8 = 2;
const DIFFUSE: u8 = 3;
const FACING_CUBE: u8 = 4;

const STREAM_1: u8 = 1;
const CAMERA_REFLECTION: u8 = 2;
const WORLD_REFLECTION: u8 = 3;
const PROJECTION: u8 = 4;
const PERSPECTIVE_PROJECTION: u8 = 5;
const PROJECTOR_STREAM: u8 = 7;

/// The textures a shader samples, which are the ones its bind group holds: a bit per stage, then the three below.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Bindings(u16);

impl Bindings {
    const CUBE: Self = Self(1 << MAX_STAGES);
    const MASK: Self = Self(1 << (MAX_STAGES + 1));
    const LIGHTMAP: Self = Self(1 << (MAX_STAGES + 2));

    fn stage(slot: usize) -> Self {
        Self(1 << slot)
    }

    fn add(&mut self, other: Self) {
        self.0 |= other.0;
    }

    fn has(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub fn samples_stage(self, slot: usize) -> bool {
        self.has(Self::stage(slot))
    }

    pub fn samples_cube(self) -> bool {
        self.has(Self::CUBE)
    }

    pub fn samples_mask(self) -> bool {
        self.has(Self::MASK)
    }

    pub fn samples_lightmap(self) -> bool {
        self.has(Self::LIGHTMAP)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct Stage {
    color_op: u8,
    alpha_op: u8,
    source: u8,
    coord: u8,
    swapped: bool,
}

/// What the code of a material's shader depends on. Colours, matrices, frames, fog and the alpha reference stay in its uniform.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Recipe {
    kind: u8,
    stages: [Stage; MAX_STAGES],
    count: u8,
    /// How many stages come before the light multiplies.
    light_after: Option<u8>,
    lightmap: bool,
    modulate_2x: bool,
    mask: bool,
    /// The mask lets the holes of the texture be, instead of taking their place.
    mask_holes: bool,
    fade: bool,
    alpha_test: bool,
}

impl Recipe {
    pub fn of(material: &MaterialGpu) -> Self {
        let kind = material.kind as u8;
        let used = &material.stages[..material.stage_count as usize];
        let count = used.iter().position(|stage| stage.color_op == DISABLE).unwrap_or(used.len());
        let mut stages = [Stage::default(); MAX_STAGES];
        for (stage, gpu) in stages.iter_mut().zip(&used[..count]) {
            *stage = Stage {
                color_op: gpu.color_op as u8,
                alpha_op: gpu.alpha_op as u8,
                source: ((gpu.flags >> 1) & 7) as u8,
                coord: ((gpu.flags >> 4) & 7) as u8,
                swapped: gpu.flags & 1 == 1,
            };
        }
        Self {
            kind,
            stages,
            count: count as u8,
            light_after: (material.lit == 1 && material.light_after as usize <= count).then_some(material.light_after as u8),
            lightmap: matches!(kind, BSP | TERRAIN) && material.lightmap_slices != 0,
            modulate_2x: !matches!(kind, TERRAIN | ACTOR | SPRITE | PARTICLE | PROJECTOR) && material.modulate_2x != 0,
            mask: material.has_mask != 0,
            mask_holes: material.has_mask == 2,
            fade: material.fade[1] > 0.0,
            // No alpha is below a reference of zero.
            alpha_test: material.alpha_test == 1 && material.alpha_ref > 0.0,
        }
    }

    fn stages(&self) -> &[Stage] {
        &self.stages[..usize::from(self.count)]
    }

    fn clipped_to_projector(&self) -> bool {
        self.kind == PROJECTOR && self.stages[0].coord == PERSPECTIVE_PROJECTION
    }

    /// Whether the shader can throw a pixel away, which makes the GPU shade it before it knows what is hidden behind it.
    pub fn discards(&self) -> bool {
        self.alpha_test || self.clipped_to_projector()
    }

    pub fn bindings(&self) -> Bindings {
        let mut bindings = Bindings::default();
        for (slot, stage) in self.stages().iter().enumerate() {
            match stage.source {
                FACTOR | DIFFUSE => {}
                CUBE | FACING_CUBE => bindings.add(Bindings::CUBE),
                _ => bindings.add(Bindings::stage(slot)),
            }
        }
        if self.mask {
            bindings.add(Bindings::MASK);
        }
        if self.lightmap {
            bindings.add(Bindings::LIGHTMAP);
        }
        bindings
    }

    fn light(&self) -> &'static str {
        match (self.kind, self.lightmap, self.modulate_2x) {
            (BSP, false, false) => "vec3<f32>(BSP_LIGHTMAP)",
            (BSP, false, true) => "bsp_light(vec3<f32>(BSP_LIGHTMAP))",
            (BSP, true, false) => "lightmap(input.mask_uv)",
            (BSP, true, true) => "bsp_light(lightmap(input.mask_uv))",
            (TERRAIN, false, _) => "terrain_light(input.color.rgb, input.color.a)",
            (TERRAIN, true, _) => "terrain_light(input.color.rgb, terrain_intensity(input.mask_uv))",
            (ACTOR, ..) => "actor_light(input.normal, input.color.rgb)",
            (SPRITE, ..) => "input.color.rgb",
            (PARTICLE | PROJECTOR, ..) => "2.0 * input.color.rgb",
            (_, _, false) => "vec3<f32>(1.0)",
            (_, _, true) => "static_mesh_light(input.normal, input.color.rgb)",
        }
    }

    /// The entry point `fs_main`, on top of `shader_common.wgsl` and `material.wgsl`. `bias` is for the projectors drawn over BSP.
    pub fn fragment(&self, bias: bool) -> String {
        let mut code = String::with_capacity(2048);
        if self.clipped_to_projector() {
            code += "    if (outside_projector(input)) {\n        discard;\n    }\n";
        }
        let _ = writeln!(code, "    let diffuse = vec4<f32>({} * 0.5, input.color.a);\n    var current = diffuse;", self.light());
        let light = |code: &mut String, before: usize| {
            if self.light_after.map(usize::from) == Some(before) {
                *code += "    current = lit(current, diffuse);\n";
                if before == 1 && self.kind != TERRAIN {
                    *code += "    current.a = current.a * diffuse.a;\n";
                }
            }
        };
        let mut premodulated = false;
        for (slot, stage) in self.stages().iter().enumerate() {
            light(&mut code, slot);
            let _ = writeln!(code, "    let src{slot} = {};", stage.sample(slot));
            let modulated = premodulated && !matches!(stage.source, FACTOR | DIFFUSE);
            let _ = writeln!(code, "    let was{slot} = current{};", if modulated { format!(" * src{slot}") } else { String::new() });
            premodulated = stage.color_op == PRE_MODULATE;
            let _ = writeln!(code, "    let rgb{slot} = {};", stage.color(slot));
            let alpha = if stage.color_op == DOT_PRODUCT { format!("rgb{slot}.x") } else { stage.alpha(slot) };
            let _ = writeln!(code, "    current = saturated(rgb{slot}, {alpha});");
        }
        light(&mut code, self.stages().len());
        if self.kind == ACTOR {
            code += "    current = overlaid(current);\n";
        }
        if self.mask {
            let texture = if self.mask_holes { "current.a * " } else { "" };
            let _ = writeln!(code, "    current.a = {texture}textureSampleBias(mask_texture, mask_sampler, input.mask_uv, DEFAULT_TEX_MIP_BIAS).a;");
        }
        if self.fade {
            code += "    current.a = current.a * deco_fade(input);\n";
        }
        if self.kind == STATIC_MESH {
            code += "    current = vec4<f32>(current.rgb * input.modifier.x, current.a * input.modifier.y + input.modifier.z);\n";
        }
        if self.alpha_test {
            code += "    if (current.a < material.alpha_ref) {\n        discard;\n    }\n";
        }
        let color = "vec4<f32>(distance_fog(current.rgb, input.world_pos), current.a)";
        if bias {
            format!("struct Biased {{\n    @location(0) color: vec4<f32>,\n    @builtin(frag_depth) depth: f32,\n}};\n\n@fragment\nfn fs_main(input: VertexOutput) -> Biased {{\n    let depth = projector_depth(input);\n{code}    return Biased({color}, depth);\n}}\n")
        } else {
            format!("@fragment\nfn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {{\n{code}    return {color};\n}}\n")
        }
    }
}

impl Stage {
    fn sample(&self, slot: usize) -> String {
        match self.source {
            CUBE => {
                let direction = match self.coord {
                    CAMERA_REFLECTION => format!("turned({slot}u, camera_reflection(input), 1.0)"),
                    _ => "world_reflection(input)".to_owned(),
                };
                format!("textureSample(cube_texture, cube_sampler, {direction})")
            }
            FACING_CUBE => format!("textureSample(cube_texture, cube_sampler, turned({slot}u, input.normal, 0.0))"),
            FACTOR => "material.tfactor".to_owned(),
            DIFFUSE => "diffuse".to_owned(),
            _ => {
                let uv = match self.coord {
                    STREAM_1 => "input.mask_uv".to_owned(),
                    CAMERA_REFLECTION => "camera_reflection(input).xy * 0.5 + 0.5".to_owned(),
                    WORLD_REFLECTION => "world_reflection(input).xy * 0.5 + 0.5".to_owned(),
                    PROJECTION => format!("projected({slot}u, input).xy"),
                    PERSPECTIVE_PROJECTION => format!("projected({slot}u, input).xy / projected({slot}u, input).z"),
                    PROJECTOR_STREAM => "input.normal.xy / input.normal.z".to_owned(),
                    _ => "input.uv".to_owned(),
                };
                format!("textureSampleBias(stage_texture{slot}, stage_sampler{slot}, stage_uv({slot}u, {uv}), material.stages[{slot}].frame, DEFAULT_TEX_MIP_BIAS)")
            }
        }
    }

    /// `l2_catalog::ColorOp`, by `color_op_index`. `current` is the colour before the stage, `was` the argument made of it.
    fn color(&self, slot: usize) -> String {
        let (src, was) = (format!("src{slot}"), format!("was{slot}"));
        let (a, b) = if self.swapped { (&was, &src) } else { (&src, &was) };
        match self.color_op {
            0 => format!("{src}.rgb"),
            2 => format!("{a}.rgb * {b}.rgb"),
            3 => format!("{a}.rgb * {b}.rgb * 2.0"),
            4 => format!("{a}.rgb * {b}.rgb * 4.0"),
            5 => format!("{a}.rgb + {b}.rgb"),
            6 => format!("{a}.rgb - {b}.rgb"),
            7 => format!("mix({b}.rgb, {a}.rgb, {src}.a)"),
            8 => format!("mix({b}.rgb, {a}.rgb, diffuse.a)"),
            9 => format!("mix({b}.rgb, {a}.rgb, current.a)"),
            10 => format!("mix({b}.rgb, {a}.rgb, material.tfactor.a)"),
            11 => format!("{a}.rgb + {a}.a * {b}.rgb"),
            12 => format!("material.tfactor.rgb * {src}.rgb + {was}.rgb"),
            13 => format!("mix(material.tfactor.rgb, {was}.rgb, {src}.a)"),
            14 => format!("mix(material.tfactor.rgb, {src}.rgb, diffuse.a)"),
            15 => format!("{was}.rgb * {src}.a"),
            16 => format!("{a}.rgb + {b}.rgb - 0.5"),
            17 => format!("({a}.rgb + {b}.rgb - 0.5) * 2.0"),
            18 => format!("{a}.rgb + {b}.rgb * (1.0 - {a}.rgb)"),
            19 => format!("{a}.rgb + {b}.rgb * (1.0 - {src}.a)"),
            20 => format!("{a}.rgb * {b}.rgb + {a}.a"),
            21 => format!("{a}.rgb + (1.0 - {a}.a) * {b}.rgb"),
            22 => format!("(1.0 - {a}.rgb) * {b}.rgb + {a}.a"),
            PRE_MODULATE => format!("{a}.rgb"),
            25 => format!("{was}.rgb + {a}.rgb * {b}.rgb"),
            DOT_PRODUCT => format!("vec3<f32>(dot({a}.rgb * 2.0 - 1.0, {b}.rgb * 2.0 - 1.0))"),
            _ => format!("{was}.rgb"),
        }
    }

    /// `l2_catalog::AlphaOp`, by `alpha_op_index`.
    fn alpha(&self, slot: usize) -> String {
        match self.alpha_op {
            0 => format!("src{slot}.a"),
            2 => "diffuse.a".to_owned(),
            3 => "material.tfactor.a".to_owned(),
            4 => format!("src{slot}.a * was{slot}.a"),
            5 => format!("src{slot}.a + was{slot}.a"),
            6 => format!("mix(was{slot}.a, src{slot}.a, diffuse.a)"),
            _ => format!("was{slot}.a"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::{DrawContext, StageGpu};
    use killer_assets::scene::{DrawKind, texture_material};

    fn material(kind: DrawKind) -> MaterialGpu {
        let material = texture_material("Pack.Tex");
        let context = DrawContext { ambient: Default::default(), kind, sun_affect: true, zone: 0, has_mask: false, lightmap_slices: 8, modulate_2x: true, fade: None, tint: None };
        MaterialGpu::new(&material, &material.passes[0], &context, 0.0)
    }

    fn with_stages(kind: DrawKind, stages: &[StageGpu]) -> MaterialGpu {
        let mut gpu = MaterialGpu { stage_count: stages.len() as u32, ..material(kind) };
        gpu.stages[..stages.len()].copy_from_slice(stages);
        gpu
    }

    fn stage(color_op: u32, source: u8, coord: u8) -> StageGpu {
        StageGpu { color_op, alpha_op: 0, flags: u32::from(source) << 1 | u32::from(coord) << 4, frame: 0 }
    }

    #[test]
    fn only_an_alpha_test_or_the_edge_of_a_projector_discards() {
        let discards = |gpu: &MaterialGpu| {
            let recipe = Recipe::of(gpu);
            assert_eq!(recipe.fragment(false).contains("discard"), recipe.discards());
            recipe.discards()
        };
        let solid = material(DrawKind::StaticMesh);
        assert!(!discards(&solid));
        assert!(discards(&MaterialGpu { alpha_test: 1, alpha_ref: 0.5, ..solid }));
        assert!(!discards(&MaterialGpu { alpha_test: 1, alpha_ref: 0.0, ..solid }), "no alpha is below zero");
        assert!(!discards(&with_stages(DrawKind::Projector, &[stage(2, 0, PROJECTION)])));
        assert!(discards(&with_stages(DrawKind::Projector, &[stage(2, 0, PERSPECTIVE_PROJECTION)])));
    }

    #[test]
    fn a_shader_binds_the_textures_it_names_and_no_others() {
        let bound = |gpu: &MaterialGpu| {
            let recipe = Recipe::of(gpu);
            let (code, bindings) = (recipe.fragment(false), recipe.bindings());
            for slot in 0..MAX_STAGES {
                assert_eq!(bindings.samples_stage(slot), code.contains(&format!("stage_texture{slot}")), "{code}");
            }
            assert_eq!(bindings.samples_cube(), code.contains("cube_texture"), "{code}");
            assert_eq!(bindings.samples_mask(), code.contains("mask_texture"), "{code}");
            assert_eq!(bindings.samples_lightmap(), code.contains("lightmap(") || code.contains("terrain_intensity("), "{code}");
            (0..MAX_STAGES).filter(|&slot| bindings.samples_stage(slot)).collect::<Vec<_>>()
        };
        assert_eq!(bound(&material(DrawKind::Bsp)), [0]);
        assert_eq!(bound(&material(DrawKind::Terrain)), [0]);
        assert_eq!(bound(&MaterialGpu { has_mask: 1, ..material(DrawKind::StaticMesh) }), [0]);
        assert_eq!(bound(&with_stages(DrawKind::Actor, &[stage(2, FACTOR, 0), stage(2, CUBE, CAMERA_REFLECTION), stage(5, 0, STREAM_1), stage(2, DIFFUSE, 0)])), [2]);
    }

    /// Goddard's rocks have a layer of moss. Its texture is black where there is none.
    #[test]
    fn a_mask_keeps_the_holes_of_a_transparent_layer_of_the_ground_only() {
        let keeps = |kind, transparent| {
            let mut material = texture_material("Pack.Tex");
            material.transparent = transparent;
            let context = DrawContext { ambient: Default::default(), kind, sun_affect: true, zone: 0, has_mask: true, lightmap_slices: 8, modulate_2x: true, fade: None, tint: None };
            let code = Recipe::of(&MaterialGpu::new(&material, &material.passes[0], &context, 0.0)).fragment(false);
            assert!(code.contains("mask_texture"));
            code.contains("current.a * textureSampleBias(mask_texture")
        };
        assert!(keeps(DrawKind::Terrain, true));
        assert!(!keeps(DrawKind::Terrain, false));
        assert!(!keeps(DrawKind::Projector, true));
    }

    #[test]
    fn nothing_runs_after_a_disabled_stage() {
        let one = Recipe::of(&with_stages(DrawKind::StaticMesh, &[stage(2, 0, 0)]));
        let cut = Recipe::of(&with_stages(DrawKind::StaticMesh, &[stage(2, 0, 0), stage(DISABLE, 0, 0), stage(5, 0, 0)]));
        assert_eq!(cut, one);
    }

    #[test]
    fn the_light_multiplies_after_the_stage_the_material_says() {
        let at = |lit, light_after| {
            let gpu = MaterialGpu { lit, light_after, ..with_stages(DrawKind::StaticMesh, &[stage(2, 0, 0), stage(5, 0, 0)]) };
            let code = Recipe::of(&gpu).fragment(false);
            let found = |what: &str| code.find(what).unwrap_or(usize::MAX);
            assert!(found("let src0") < found("let src1"));
            code.contains("lit(current").then(|| [found("let src0"), found("let src1")].iter().filter(|&&stage| stage < found("lit(current")).count())
        };
        assert_eq!([at(1, 0), at(1, 1), at(1, 2)], [Some(0), Some(1), Some(2)]);
        assert_eq!([at(0, 1), at(1, 3)], [None, None]);
    }

    #[test]
    fn materials_that_differ_only_in_numbers_share_a_shader() {
        let tested = MaterialGpu { alpha_test: 1, alpha_ref: 0.5, ..material(DrawKind::Actor) };
        let other = MaterialGpu { alpha_ref: 0.25, tfactor: [0.5; 4], fog_mode: 2, zone: 7, ambient: [0.1; 4], ..tested };
        assert_eq!(Recipe::of(&tested), Recipe::of(&other));
        assert_ne!(Recipe::of(&tested), Recipe::of(&material(DrawKind::Actor)));
    }
}
