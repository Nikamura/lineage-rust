struct Caster {
    center: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    down: vec4<f32>,
    reach: vec4<f32>,
    tile: vec4<f32>,
    // The lowest and highest corner to the right and up that the body takes up, as parts of the radius.
    across: vec4<f32>,
};

// Positions are relative to the camera, like everywhere else: world coordinates are too large for f32.
struct Shadows {
    view_proj: mat4x4<f32>,
    from_clip: mat4x4<f32>,
    casters: array<Caster, 32>,
};

@group(0) @binding(0) var<uniform> shadows: Shadows;
@group(0) @binding(1) var depths: DEPTH_TEXTURE;
@group(0) @binding(2) var outlines: texture_2d<f32>;
@group(0) @binding(3) var outline_sampler: sampler;

struct Output {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) caster: u32,
};

// The space a shadow can fall in: a box from the body down the light. Three corners per triangle, one bit per axis.
const CORNERS = array<u32, 36>(
    0u, 2u, 1u, 1u, 2u, 3u,
    4u, 5u, 6u, 5u, 7u, 6u,
    0u, 1u, 4u, 1u, 5u, 4u,
    2u, 6u, 3u, 3u, 6u, 7u,
    0u, 4u, 2u, 2u, 4u, 6u,
    1u, 3u, 5u, 3u, 7u, 5u,
);

@vertex
fn vs_main(@builtin(vertex_index) index: u32, @builtin(instance_index) instance: u32) -> Output {
    let caster = shadows.casters[instance];
    var corners = CORNERS;
    let corner = corners[index];
    let side = mix(caster.across.xy, caster.across.zw, vec2<f32>(f32(corner & 1u), f32((corner >> 1u) & 1u)));
    let along = mix(caster.reach.w, caster.reach.y, f32(corner >> 2u));
    let position = caster.center.xyz + (caster.right.xyz * side.x + caster.up.xyz * side.y) * caster.center.w + caster.down.xyz * along;
    var out: Output;
    out.position = shadows.view_proj * vec4<f32>(position, 1.0);
    out.caster = instance;
    return out;
}

@fragment
fn fs_main(input: Output/* SAMPLE_INPUT */) -> @location(0) vec4<f32> {
    let caster = shadows.casters[input.caster];
    let depth = textureLoad(depths, vec2<i32>(input.position.xy), /* SAMPLE */ 0);
    let at = input.position.xy / vec2<f32>(textureDimensions(depths)) * 2.0 - 1.0;
    let seen = shadows.from_clip * vec4<f32>(at.x, -at.y, depth, 1.0);
    let from_center = seen.xyz / seen.w - caster.center.xyz;
    let along = dot(from_center, caster.down.xyz);
    let across = vec2<f32>(dot(from_center, caster.right.xyz), dot(from_center, caster.up.xyz)) / caster.center.w;
    if (along < caster.reach.w || along > caster.reach.y || any(across < caster.across.xy) || any(across > caster.across.zw)) {
        return vec4<f32>(0.0);
    }
    let outline = textureSampleLevel(outlines, outline_sampler, caster.tile.xy + (across * vec2<f32>(0.5, -0.5) + 0.5) * caster.tile.zw, 0.0).r;
    return vec4<f32>(0.0, 0.0, 0.0, outline * caster.reach.z * (1.0 - smoothstep(caster.reach.x, caster.reach.y, along)));
}
