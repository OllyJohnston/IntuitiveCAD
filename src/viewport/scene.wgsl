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
    /// How clear the rings are, beside the streaks that are all through the wood.
    rings: f32,
    /// How much of the small dark dashes there is.
    pores: f32,
}

/// In the order of `Material::WOODS`.
const WOODS = array<Wood, 4>(
    Wood(vec3<f32>(0.87, 0.69, 0.45), vec3<f32>(0.66, 0.43, 0.22), 2.4, 9.0, 0.5, 0.1),
    Wood(vec3<f32>(0.70, 0.54, 0.36), vec3<f32>(0.43, 0.30, 0.18), 1.7, 8.0, 0.4, 0.6),
    Wood(vec3<f32>(0.81, 0.63, 0.45), vec3<f32>(0.65, 0.46, 0.30), 1.4, 5.0, 0.25, 0.3),
    Wood(vec3<f32>(0.39, 0.26, 0.17), vec3<f32>(0.15, 0.085, 0.05), 1.9, 12.0, 0.4, 0.5),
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

/// Long streaks along the grain, about so many to a millimetre, as they are still to be seen.
fn streaks(at: vec3<f32>, many: f32, across: f32) -> f32 {
    // There is about half as much of a pattern here as there is in the rings, being less regular.
    let shown = sharpness(0.65 * across * many);
    if shown <= 0.0 {
        return 0.0;
    }
    return (noise(at * vec3<f32>(0.012 * many, many, many) + 5.0 * many) - 0.5) * shown;
}

/// The colour of some wood at a point in the tree. `pixel` is how far apart two pixels are there,
/// and `end` how much the surface is cut across the grain, from nothing to one.
fn wood_color(wood: Wood, at: vec3<f32>, pixel: vec3<f32>, end: f32) -> vec3<f32> {
    let across = max(pixel.y, pixel.z);
    let slow = at * vec3<f32>(0.012, 0.05, 0.05);
    let stray = vec2<f32>(noise(slow), noise(slow + 7.0)) - 0.5;
    let from_heart = at.yz + stray * wood.stray;
    let distance = length(from_heart);
    let outwards = abs(from_heart) / max(distance, 0.001);
    let year = distance / wood.ring;
    let year_step = dot(outwards, pixel.yz) / wood.ring;
    let part = fract(year);
    // Each gets darker outwards, and stops all at once.
    let edge = max(0.06, 1.5 * year_step);
    let ring = part * part * part * saturate((1.0 - part) / edge) - 0.2;
    // So evenly spaced they would make patterns of their own from far away, so they go early.
    let ring_shown = ring * sharpness(1.6 * across / wood.ring);
    // Some years are darker than others, which shows for longer than the single rings.
    let years = noise(vec3<f32>(0.45 * year, 0.5, 0.5)) - 0.5;
    // Where the surface only grazes the rings these are wide bands, which must go no later.
    let years_shown = years * sharpness(1.5 * across / wood.ring);
    let rings = mix(wood.rings, 0.75, end) * ring_shown + mix(0.3, 0.45, end) * years_shown;
    // There are streaks of every width, for some to show from near by as well as from far away.
    // They wander about a little like the rings do.
    let along = vec3<f32>(at.x, at.yz + 0.6 * stray * wood.stray);
    let streaked = 0.12 * streaks(along, 0.09, across)
        + 0.4 * streaks(along, 0.22, across)
        + 0.5 * streaks(along, 0.5, across)
        + 0.5 * streaks(along, 1.2, across)
        + 0.5 * streaks(along, 4.0, across)
        + 0.5 * streaks(along, 11.0, across);
    let darkness = saturate(0.42 + rings + mix(1.0, 0.45, end) * streaked);
    let color = mix(wood.pale, wood.dark, darkness);
    // Pores are thin tubes, so they are dashes along the grain, and dots where it is cut across.
    let pores = noise(along * vec3<f32>(0.4, 10.0, 10.0) + 11.0);
    // Most of them are where a year begins.
    let pore = smoothstep(0.6, 0.85, pores) * (1.0 - 0.6 * smoothstep(0.2, 0.7, part));
    let pore_shown = mix(0.06, pore, sharpness(across * 10.0));
    return pow(color * (1.0 - 0.65 * wood.pores * pore_shown), vec3<f32>(2.2));
}

const LIGHT_DIRECTION: vec3<f32> = vec3<f32>(0.45, -0.60, 0.66);
const AMBIENT: f32 = 0.25;

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // Half-Lambert keeps faces turned away from the light readable.
    let facing = dot(normalize(in.normal), normalize(LIGHT_DIRECTION)) * 0.5 + 0.5;
    let light = AMBIENT + (1.0 - AMBIENT) * facing * facing;
    // This has to be asked for every pixel, even those that make no use of it.
    let steps = array<vec3<f32>, 2>(dpdx(in.in_tree), dpdy(in.in_tree));
    let pixel = max(abs(steps[0]), abs(steps[1]));
    let facing_out = cross(steps[0], steps[1]);
    let end = abs(facing_out.x) / max(length(facing_out), 1e-12);
    var color = in.color;
    var tint = in.tint_and_opacity.x;
    if in.wood > 0u {
        color = wood_color(WOODS[in.wood - 1u], in.in_tree, pixel, end * end);
        // More would hide the wood, and its edges are lit up as well.
        tint *= tint * tint * 0.45;
    }
    let tinted = mix(color, ACCENT, tint);
    return vec4<f32>(tinted * light, in.tint_and_opacity.y);
}
