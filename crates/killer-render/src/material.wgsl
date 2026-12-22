// What the shaders `recipe.rs` writes are made of.

fn stage_uv(slot: u32, uv: vec2<f32>) -> vec2<f32> {
    let p = vec3<f32>(uv, 1.0);
    return vec2<f32>(dot(material.uv_u[slot].xyz, p), dot(material.uv_v[slot].xyz, p));
}

fn projected(slot: u32, input: VertexOutput) -> vec3<f32> {
    return (material.projection[slot] * vec4<f32>(input.world_pos, 1.0)).xyz;
}

fn turned(slot: u32, direction: vec3<f32>, w: f32) -> vec3<f32> {
    return (material.projection[slot] * vec4<f32>(direction, w)).xyz;
}

fn world_reflection(input: VertexOutput) -> vec3<f32> {
    return reflect(normalize(input.world_pos - camera.eye.xyz), normalize(input.normal));
}

fn camera_reflection(input: VertexOutput) -> vec3<f32> {
    return (camera.view * vec4<f32>(world_reflection(input), 0.0)).xyz;
}

fn outside_projector(input: VertexOutput) -> bool {
    let p = projected(0u, input);
    let uv = p.xy / p.z;
    return p.z <= 0.0 || uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0;
}

fn saturated(rgb: vec3<f32>, a: f32) -> vec4<f32> {
    return clamp(vec4<f32>(rgb, a), vec4<f32>(0.0), vec4<f32>(1.0));
}

fn lit(current: vec4<f32>, diffuse: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(clamp(current.rgb * MODULATE_2X * diffuse.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), current.a);
}

fn overlaid(current: vec4<f32>) -> vec4<f32> {
    let overlay = object_overlay();
    if (overlay.w > 0.0) {
        return vec4<f32>(clamp(current.rgb * overlay.rgb * overlay.w, vec3<f32>(0.0), vec3<f32>(1.0)), current.a);
    }
    return current;
}

fn deco_fade(input: VertexOutput) -> f32 {
    let dist = distance(input.world_pos, camera.eye.xyz);
    if (dist > material.fade.y) {
        return 0.0;
    }
    if (dist <= material.fade.x) {
        return 1.0;
    }
    return 1.0 - (dist - material.fade.x) / (material.fade.y - material.fade.x);
}

// The depth of a projector drawn over the BSP it lands on, biased towards the eye.
fn projector_depth(input: VertexOutput) -> f32 {
    let slope = max(abs(dpdx(input.clip.z)), abs(dpdy(input.clip.z)));
    return clamp(input.clip.z + (-4.0 * slope + bitcast<f32>(0xb58637bdu)), 0.0, 1.0);
}
