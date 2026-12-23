// A sheet of grid lines, each size of square fading out as it becomes too small to see.

struct Plane {
    @location(0) clip_x: vec4<f32>,
    @location(1) clip_y: vec4<f32>,
    @location(2) clip_z: vec4<f32>,
    @location(3) clip_w: vec4<f32>,
    @location(4) tint_and_opacity: vec4<f32>,
    @location(5) sheet: vec4<f32>,
    @location(6) origin: vec2<f32>,
    @location(7) radius_and_fill: vec2<f32>,
    @location(8) fine_spacings: vec4<f32>,
    @location(9) coarse_spacings: vec4<f32>,
}

struct Fragment {
    @builtin(position) clip_position: vec4<f32>,
    /// Millimetres from the grid's centre.
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) tint_and_opacity: vec4<f32>,
    @location(2) @interpolate(flat) origin: vec2<f32>,
    @location(3) @interpolate(flat) radius_and_fill: vec2<f32>,
    @location(4) @interpolate(flat) fine_spacings: vec4<f32>,
    @location(5) @interpolate(flat) coarse_spacings: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32, plane: Plane) -> Fragment {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u)) * 2.0 - 1.0;
    // No further than the grid reaches, so that local coordinates stay small enough to be precise.
    let local = clamp(corner * plane.radius_and_fill.x, plane.sheet.xy, plane.sheet.zw);
    let to_clip = mat4x4<f32>(plane.clip_x, plane.clip_y, plane.clip_z, plane.clip_w);
    var out: Fragment;
    out.clip_position = to_clip * vec4<f32>(local, 0.0, 1.0);
    out.local = local;
    out.tint_and_opacity = plane.tint_and_opacity;
    out.origin = plane.origin;
    out.radius_and_fill = plane.radius_and_fill;
    out.fine_spacings = plane.fine_spacings;
    out.coarse_spacings = plane.coarse_spacings;
    return out;
}

/// Lines closer together than this many pixels, which `guides.rs` has too, vanish; those this far apart are at full strength.
const HIDDEN_GAP: f32 = 7.0;
const FULL_GAP: f32 = 300.0;
const LINE_STRENGTH: f32 = 0.8;
const HALF_LINE_WIDTH: f32 = 0.6;

@fragment
fn fs_main(in: Fragment) -> @location(0) vec4<f32> {
    // How many millimetres one pixel covers, separately for each direction in the plane, so
    // that lines stay thin and dense ones fade out on their own at grazing angles.
    let across = dpdx(in.local);
    let down = dpdy(in.local);
    let pixel = max(vec2<f32>(length(vec2(across.x, down.x)), length(vec2(across.y, down.y))),
        vec2<f32>(1e-9));

    let position = in.origin + in.local;
    var lines = 0.0;
    for (var i = 0; i < 8; i++) {
        let spacing = select(in.coarse_spacings[i & 3], in.fine_spacings[i & 3], i < 4);
        let distance = abs(position - round(position / spacing) * spacing) / pixel;
        let coverage = clamp(vec2<f32>(HALF_LINE_WIDTH + 0.5) - distance, vec2(0.0), vec2(1.0));
        let gap = spacing / pixel;
        let strength = clamp(log2(gap / HIDDEN_GAP) / log2(FULL_GAP / HIDDEN_GAP), vec2(0.0), vec2(1.0));
        let shown = coverage * strength;
        lines = max(lines, max(shown.x, shown.y));
    }
    let reach = length(in.local) / in.radius_and_fill.x;
    let fade = 1.0 - smoothstep(0.2, 1.0, reach);
    let alpha = max(lines * LINE_STRENGTH, in.radius_and_fill.y) * fade * in.tint_and_opacity.a;
    return vec4<f32>(in.tint_and_opacity.rgb, alpha);
}
