struct Screen {
    size: vec2<f32>,
    snap: vec2<f32>,
};

@group(0) @binding(0) var<uniform> screen: Screen;
@group(1) @binding(0) var ui_texture: texture_2d<f32>;
@group(1) @binding(1) var ui_sampler: sampler;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) uv_rect: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) uv_rect: vec4<f32>,
};

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    var position = input.position.xy;
    if (screen.snap.x > 0.0 && screen.snap.x != 1.0) {
        position = floor(position * screen.snap.x + 0.5) / screen.snap.x;
    }
    let ndc = vec2<f32>(position.x / screen.size.x * 2.0 - 1.0, 1.0 - position.y / screen.size.y * 2.0);
    out.clip = vec4<f32>(ndc, input.position.z, 1.0);
    out.uv = input.uv;
    out.color = input.color;
    out.uv_rect = input.uv_rect;
    return out;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let half = 0.5 / vec2<f32>(textureDimensions(ui_texture));
    let middle = (input.uv_rect.xy + input.uv_rect.zw) * 0.5;
    let uv = clamp(input.uv, min(input.uv_rect.xy + half, middle), max(input.uv_rect.zw - half, middle));
    let texel = textureSample(ui_texture, ui_sampler, uv);
    // above one, the colour's alpha makes a see-through texture solid
    return vec4<f32>(texel.rgb * input.color.rgb, min(texel.a * input.color.a, 1.0));
}
