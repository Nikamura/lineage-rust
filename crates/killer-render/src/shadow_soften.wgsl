@group(0) @binding(0) var outlines: texture_2d<f32>;
@group(0) @binding(1) var outline_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner.x * 2.0 - 1.0, 1.0 - corner.y * 2.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(outlines));
    // Each sample lies between four texels, so together they cover the sixteen around the corner of this one.
    let at = (position.xy + 0.5) / size;
    let step = 1.0 / size;
    let sum = textureSampleLevel(outlines, outline_sampler, at + vec2<f32>(-step.x, -step.y), 0.0).r
        + textureSampleLevel(outlines, outline_sampler, at + vec2<f32>(step.x, -step.y), 0.0).r
        + textureSampleLevel(outlines, outline_sampler, at + vec2<f32>(-step.x, step.y), 0.0).r
        + textureSampleLevel(outlines, outline_sampler, at + step, 0.0).r;
    return vec4<f32>(sum / 4.0);
}
