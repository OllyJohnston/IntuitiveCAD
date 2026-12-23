struct Scene {
    view_projection: mat4x4<f32>,
}

@group(0) @binding(0) var<uniform> scene: Scene;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) face: u32,
    /// The rest is the same all over a body: the one face to light up, how strongly to tint
    /// everything, and how solid the body looks.
    @location(4) lit_face: u32,
    @location(5) tint_and_opacity: vec2<f32>,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
}

/// What is selected turns this colour, as `guides.rs` has it too.
const ACCENT: vec3<f32> = vec3<f32>(1.0, 0.262, 0.010);

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = scene.view_projection * vec4<f32>(in.position, 1.0);
    out.normal = in.normal;
    let tint = select(in.tint_and_opacity.x, 1.0, in.face == in.lit_face);
    out.color = vec4<f32>(mix(in.color, ACCENT, tint), in.tint_and_opacity.y);
    return out;
}

const LIGHT_DIRECTION: vec3<f32> = vec3<f32>(0.45, -0.60, 0.66);
const AMBIENT: f32 = 0.25;

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // Half-Lambert keeps faces turned away from the light readable.
    let facing = dot(normalize(in.normal), normalize(LIGHT_DIRECTION)) * 0.5 + 0.5;
    return vec4<f32>(in.color.rgb * (AMBIENT + (1.0 - AMBIENT) * facing * facing), in.color.a);
}
