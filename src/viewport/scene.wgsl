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
    /// Where in the tree this comes from, in millimetres, with X along the grain.
    @location(6) in_tree: vec3<f32>,
    /// Which wood it is, counting from one, or nothing for a plain colour.
    @location(7) wood: u32,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec3<f32>,
    @location(2) tint_and_opacity: vec2<f32>,
    @location(3) in_tree: vec3<f32>,
    @location(4) @interpolate(flat) wood: u32,
}

/// What is selected turns this colour, as `guides.rs` has it too.
const ACCENT: vec3<f32> = vec3<f32>(1.0, 0.262, 0.010);

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = scene.view_projection * vec4<f32>(in.position, 1.0);
    out.normal = in.normal;
    out.color = in.color;
    let tint = select(in.tint_and_opacity.x, 1.0, in.face == in.lit_face);
    out.tint_and_opacity = vec2<f32>(tint, in.tint_and_opacity.y);
    out.in_tree = in.in_tree;
    out.wood = in.wood;
    return out;
}

struct Wood {
    /// As they look on the screen, for these to blend the way that the eye expects.
    pale: vec3<f32>,
    dark: vec3<f32>,
    /// How far apart the rings are, and how far they stray from round, in millimetres.
    ring: f32,
    stray: f32,
    /// How much of the small dark dashes there is.
    pores: f32,
}

/// In the order of `Material::WOODS`.
const WOODS = array<Wood, 4>(
    Wood(vec3<f32>(0.86, 0.66, 0.40), vec3<f32>(0.66, 0.40, 0.18), 5.0, 9.0, 0.0),
    Wood(vec3<f32>(0.68, 0.49, 0.29), vec3<f32>(0.47, 0.31, 0.16), 3.2, 7.5, 0.5),
    Wood(vec3<f32>(0.80, 0.61, 0.42), vec3<f32>(0.69, 0.49, 0.31), 2.6, 4.5, 0.25),
    Wood(vec3<f32>(0.36, 0.22, 0.13), vec3<f32>(0.17, 0.095, 0.055), 4.2, 15.0, 0.35),
);

fn random(cell: vec3<i32>) -> f32 {
    let at = bitcast<vec3<u32>>(cell);
    var n = at.x * 374761393u + at.y * 668265263u + at.z * 3421609824u;
    n = (n ^ (n >> 13u)) * 1274126177u;
    return f32((n ^ (n >> 16u)) & 0xffffu) / 65535.0;
}

/// Goes smoothly up and down between nothing and one, about once for each unit of `at`.
fn noise(at: vec3<f32>) -> f32 {
    let cell = vec3<i32>(floor(at));
    let part = fract(at);
    let share = part * part * (3.0 - 2.0 * part);
    let far = vec2<i32>(0, 1);
    let low = mix(
        mix(random(cell), random(cell + far.yxx), share.x),
        mix(random(cell + far.xyx), random(cell + far.yyx), share.x),
        share.y,
    );
    let high = mix(
        mix(random(cell + far.xxy), random(cell + far.yxy), share.x),
        mix(random(cell + far.xyy), random(cell + far.yyy), share.x),
        share.y,
    );
    return mix(low, high, share.z);
}

/// How much of something is still to be seen, given how many times it comes back within a pixel.
/// Any finer than this it would only flicker as the view moves.
fn sharpness(times: f32) -> f32 {
    return 1.0 - smoothstep(0.3, 0.75, times);
}

/// The colour of some wood at a point in the tree. `pixel` is how far apart two pixels are there.
fn wood_color(wood: Wood, at: vec3<f32>, pixel: vec3<f32>) -> vec3<f32> {
    let across = max(pixel.y, pixel.z);
    let slow = at * vec3<f32>(0.012, 0.05, 0.05);
    let stray = vec2<f32>(noise(slow), noise(slow + 7.0)) - 0.5;
    let from_heart = at.yz + stray * wood.stray;
    let distance = length(from_heart);
    let outwards = abs(from_heart) / max(distance, 0.001);
    let rings = distance / wood.ring + 0.8 * noise(at * vec3<f32>(0.004, 0.1, 0.1) + 3.0);
    // Each gets darker outwards, and stops all at once.
    let part = fract(rings);
    let ring = pow(part, 2.2) * saturate((1.0 - part) * 7.0);
    let ring_shown = mix(0.27, ring, sharpness(dot(outwards, pixel.yz) / wood.ring));
    let fibre = noise(at * vec3<f32>(0.03, 1.4, 1.4));
    let fibre_shown = mix(0.5, fibre, sharpness(across * 1.4));
    let color = mix(wood.pale, wood.dark, 0.75 * ring_shown + 0.25 * fibre_shown);
    let pore = saturate((noise(at * vec3<f32>(0.09, 2.2, 2.2) + 11.0) - 0.66) * 5.0);
    let pore_shown = mix(0.07, pore, sharpness(across * 2.2));
    return pow(color * (1.0 - 0.55 * wood.pores * pore_shown), vec3<f32>(2.2));
}

const LIGHT_DIRECTION: vec3<f32> = vec3<f32>(0.45, -0.60, 0.66);
const AMBIENT: f32 = 0.25;

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // Half-Lambert keeps faces turned away from the light readable.
    let facing = dot(normalize(in.normal), normalize(LIGHT_DIRECTION)) * 0.5 + 0.5;
    let light = AMBIENT + (1.0 - AMBIENT) * facing * facing;
    // This has to be asked for every pixel, even those that make no use of it.
    let pixel = max(abs(dpdx(in.in_tree)), abs(dpdy(in.in_tree)));
    var color = in.color;
    if in.wood > 0u {
        color = wood_color(WOODS[in.wood - 1u], in.in_tree, pixel);
    }
    let tinted = mix(color, ACCENT, in.tint_and_opacity.x);
    return vec4<f32>(tinted * light, in.tint_and_opacity.y);
}
