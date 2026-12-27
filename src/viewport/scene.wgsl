struct Scene {
    view_projection: mat4x4<f32>,
    pixel: vec2<f32>,
    lift: f32,
    padding: f32,
    /// Where it is all seen from, times the last part, which is nothing for somewhere endlessly far
    /// away.
    viewpoint: vec4<f32>,
}

@group(0) @binding(0) var<uniform> scene: Scene;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) face: u32,
    /// The rest is the same all over a body: the one face to light up and those from which to
    /// which to tint, how strongly to do that, and how solid the body looks.
    @location(4) lit_and_tinted: vec3<u32>,
    @location(5) tint_and_opacity: vec2<f32>,
    /// Where in the material this is, in millimetres, with X along the grain or the way it is
    /// brushed.
    @location(6) at: vec3<f32>,
    /// Its place in `Material::all`, which is nothing for a plain colour.
    @location(7) material: u32,
    /// Which way that X goes.
    @location(8) along: vec3<f32>,
    /// How far the whole body is from where the rest says, for a copy of it.
    @location(9) offset: vec3<f32>,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec3<f32>,
    @location(2) tint_and_opacity: vec2<f32>,
    @location(3) at: vec3<f32>,
    @location(4) @interpolate(flat) material: u32,
    @location(5) @interpolate(flat) along: vec3<f32>,
    /// Not of unit length.
    @location(6) to_viewer: vec3<f32>,
}

/// What is selected turns this colour, as `guides.rs` has it too.
const ACCENT: vec3<f32> = vec3<f32>(1.0, 0.262, 0.010);

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let position = in.position + in.offset;
    out.clip_position = scene.view_projection * vec4<f32>(position, 1.0);
    out.normal = in.normal;
    out.color = in.color;
    let is_tinted = in.face >= in.lit_and_tinted.y && in.face < in.lit_and_tinted.z;
    let own = select(0.0, in.tint_and_opacity.x, is_tinted);
    let tint = select(own, 1.0, in.face == in.lit_and_tinted.x);
    out.tint_and_opacity = vec2<f32>(tint, in.tint_and_opacity.y);
    out.at = in.at;
    out.material = in.material;
    out.along = in.along;
    out.to_viewer = scene.viewpoint.xyz - scene.viewpoint.w * position;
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

/// What each sends back of every colour of light, in the order of `Material::METALS`, which come after the woods.
const METALS = array<vec3<f32>, 4>(
    vec3<f32>(0.29, 0.33, 0.39),
    vec3<f32>(0.74, 0.76, 0.79),
    vec3<f32>(0.80, 0.56, 0.20),
    vec3<f32>(0.78, 0.36, 0.20),
);

/// In the order of `Material::PLASTICS`, which come after the metals.
const PLASTICS = array<vec3<f32>, 6>(
    vec3<f32>(0.72, 0.72, 0.70),
    vec3<f32>(0.022, 0.023, 0.025),
    vec3<f32>(0.52, 0.022, 0.020),
    vec3<f32>(0.022, 0.110, 0.47),
    vec3<f32>(0.78, 0.47, 0.018),
    vec3<f32>(0.020, 0.27, 0.070),
);
const FIRST_METAL: u32 = 5u;
const FIRST_PLASTIC: u32 = 9u;

/// How bright the room is that shines back from things, looking that way. It has a pale ceiling and
/// a dim floor, with walls in soft bands, for even a flat face to show how it is turned.
fn room(way: vec3<f32>) -> f32 {
    let height = smoothstep(-0.8, 0.9, way.z);
    let bands = sin(6.5 * way.x + 3.0 * way.z) * sin(5.5 * way.y - 3.0 * way.z + 0.7);
    return 0.42 + 0.38 * height + 0.42 * bands;
}

/// How much of a wide lamp is to be seen that way. There is one above each corner of the room, and
/// the floor shines a little of them back.
fn lamps(way: vec3<f32>) -> f32 {
    let level = max(dot(way.xy, way.xy), 0.001);
    let towards_corner = smoothstep(0.55, 1.0, 2.0 * abs(way.x * way.y) / level);
    let height = smoothstep(0.15, 0.5, abs(way.z)) * (1.0 - smoothstep(0.6, 0.95, abs(way.z)));
    return towards_corner * height * select(0.45, 1.0, way.z > 0.0);
}

/// The colour of brushed metal, however the light falls. `at` has its X the way that it is brushed.
fn metal_color(
    metal: vec3<f32>,
    at: vec3<f32>,
    across: f32,
    normal: vec3<f32>,
    along: vec3<f32>,
    to_viewer: vec3<f32>,
) -> vec3<f32> {
    let sideways = cross(normal, along);
    let side = sideways / max(length(sideways), 0.001);
    // Much finer and straighter than the streaks in wood, which it would look like otherwise.
    let straight = at * vec3<f32>(0.25, 1.0, 1.0);
    let scratches = 0.06 * streaks(straight, 0.4, across)
        + 0.22 * streaks(straight, 1.2, across)
        + 0.35 * streaks(straight, 3.5, across)
        + 0.5 * streaks(straight, 8.0, across)
        + 0.5 * streaks(straight, 20.0, across);
    // Every scratch is a little hollow that shines to both sides, so what is seen in the metal is
    // smeared out that way, and each one catches the light at another moment.
    var shine = 0.0;
    for (var step = -2; step <= 2; step++) {
        let tilt = 0.09 * f32(step) + 0.25 * scratches;
        let way = reflect(-to_viewer, normalize(normal + side * tilt));
        shine += room(way) + 0.5 * lamps(way);
    }
    // Metal shows light and dark much more strongly than anything else does.
    let contrast = pow(max(shine / 5.0, 0.0), 1.6);
    return metal * (0.16 + 1.05 * contrast) * (1.0 + 0.9 * scratches);
}

/// How much smooth plastic shines on top of its own colour.
fn gloss(normal: vec3<f32>, to_viewer: vec3<f32>) -> f32 {
    let seen_flat = 1.0 - saturate(dot(normal, to_viewer));
    let share = 0.04 + 0.5 * pow(seen_flat, 5.0);
    let way = reflect(-to_viewer, normal);
    return share * (0.5 * room(way) + 2.2 * lamps(way));
}

const LIGHT_DIRECTION: vec3<f32> = vec3<f32>(0.45, -0.60, 0.66);
const AMBIENT: f32 = 0.25;

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // Half-Lambert keeps faces turned away from the light readable.
    let normal = normalize(in.normal);
    let facing = dot(normal, normalize(LIGHT_DIRECTION)) * 0.5 + 0.5;
    var light = AMBIENT + (1.0 - AMBIENT) * facing * facing;
    // This has to be asked for every pixel, even those that make no use of it.
    let steps = array<vec3<f32>, 2>(dpdx(in.at), dpdy(in.at));
    let pixel = max(abs(steps[0]), abs(steps[1]));
    let facing_out = cross(steps[0], steps[1]);
    let to_viewer = normalize(in.to_viewer);
    var color = in.color;
    var shine = 0.0;
    var tint = in.tint_and_opacity.x;
    if in.material >= FIRST_PLASTIC {
        color = PLASTICS[in.material - FIRST_PLASTIC];
        shine = gloss(normal, to_viewer);
    } else if in.material >= FIRST_METAL {
        let metal = METALS[in.material - FIRST_METAL];
        let across = max(pixel.y, pixel.z);
        color = metal_color(metal, in.at, across, normal, in.along, to_viewer);
        // What shines back matters more than what falls on it.
        light = mix(light, 1.0, 0.55);
    } else if in.material > 0u {
        let end = abs(facing_out.x) / max(length(facing_out), 1e-12);
        color = wood_color(WOODS[in.material - 1u], in.at, pixel, end * end);
    }
    if in.material > 0u {
        // More would hide what it is made of, and its edges are lit up as well.
        tint *= tint * tint * 0.6;
    }
    // Something black would turn brown as a whole. A single face has to stand out all the same.
    let brightest = max(color.r, max(color.g, color.b));
    let accent = ACCENT * select(saturate(4.0 * brightest), 1.0, in.tint_and_opacity.x > 0.9);
    let tinted = mix(color, accent, tint);
    return vec4<f32>(tinted * light + shine, in.tint_and_opacity.y);
}
