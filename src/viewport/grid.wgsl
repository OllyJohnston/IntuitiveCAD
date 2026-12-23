// A plane of grid lines whose spacing follows the zoom, from 1 mm to 5000 mm.

struct Plane {
    @location(0) clip_x: vec4<f32>,
    @location(1) clip_y: vec4<f32>,
    @location(2) clip_z: vec4<f32>,
    @location(3) clip_w: vec4<f32>,
    @location(4) tint_and_opacity: vec4<f32>,
    @location(5) footprint: vec4<f32>,
    @location(6) origin: vec2<f32>,
    @location(7) radius_and_fill: vec2<f32>,
}

struct Fragment {
    @builtin(position) clip_position: vec4<f32>,
    /// Millimetres from the grid's centre.
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) tint_and_opacity: vec4<f32>,
    @location(2) @interpolate(flat) footprint: vec4<f32>,
    @location(3) @interpolate(flat) origin: vec2<f32>,
    @location(4) @interpolate(flat) radius_and_fill: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32, plane: Plane) -> Fragment {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u)) * 2.0 - 1.0;
    let local = corner * plane.radius_and_fill.x;
    let to_clip = mat4x4<f32>(plane.clip_x, plane.clip_y, plane.clip_z, plane.clip_w);
    var out: Fragment;
    out.clip_position = to_clip * vec4<f32>(local, 0.0, 1.0);
    out.local = local;
    out.tint_and_opacity = plane.tint_and_opacity;
    out.footprint = plane.footprint;
    out.origin = plane.origin;
    out.radius_and_fill = plane.radius_and_fill;
    return out;
}

const SPACINGS: array<f32, 8> = array<f32, 8>(1.0, 5.0, 10.0, 50.0, 100.0, 500.0, 1000.0, 5000.0);
/// Lines closer together than this many pixels vanish; those this far apart are at full strength.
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
        let spacing = SPACINGS[i];
        let distance = abs(position - round(position / spacing) * spacing) / pixel;
        let coverage = clamp(vec2<f32>(HALF_LINE_WIDTH + 0.5) - distance, vec2(0.0), vec2(1.0));
        let gap = spacing / pixel;
        let strength = clamp(log2(gap / HIDDEN_GAP) / log2(FULL_GAP / HIDDEN_GAP), vec2(0.0), vec2(1.0));
        let shown = coverage * strength;
        lines = max(lines, max(shown.x, shown.y));
    }
    let fade = 1.0 - smoothstep(0.2, 1.0, length(in.local) / in.radius_and_fill.x);
    let inside = all(in.local >= in.footprint.xy) && all(in.local <= in.footprint.zw);
    let fill = select(0.0, in.radius_and_fill.y, inside);
    let alpha = max(lines * fade * LINE_STRENGTH, fill) * in.tint_and_opacity.a;
    return vec4<f32>(in.tint_and_opacity.rgb, alpha);
}
