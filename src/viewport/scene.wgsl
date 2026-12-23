struct Scene {
    view_projection: mat4x4<f32>,
}

@group(0) @binding(0) var<uniform> scene: Scene;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec3<f32>,
}

@vertex
fn vs_main(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = scene.view_projection * vec4<f32>(position, 1.0);
    out.normal = normal;
    out.color = color;
    return out;
}

const LIGHT_DIRECTION: vec3<f32> = vec3<f32>(0.45, -0.60, 0.66);
const AMBIENT: f32 = 0.25;

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // Half-Lambert keeps faces turned away from the light readable.
    let facing = dot(normalize(in.normal), normalize(LIGHT_DIRECTION)) * 0.5 + 0.5;
    return vec4<f32>(in.color * (AMBIENT + (1.0 - AMBIENT) * facing * facing), 1.0);
}
