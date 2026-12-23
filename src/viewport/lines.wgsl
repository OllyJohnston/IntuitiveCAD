// Straight lines of constant width in pixels. Endpoints arrive already in front of the camera.

struct Line {
    @location(0) start: vec4<f32>,
    @location(1) end: vec4<f32>,
    @location(2) color_and_start_opacity: vec4<f32>,
    /// Opacity at the end, half the width in pixels, then the size of a pixel in normalised
    /// device coordinates.
    @location(3) end_opacity_width_pixel: vec4<f32>,
}

struct Fragment {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32, line: Line) -> Fragment {
    let pixel = line.end_opacity_width_pixel.zw;
    let along = (line.end.xy / line.end.w - line.start.xy / line.start.w) / pixel;
    // A line seen end-on has no direction, and no area to draw.
    let direction = select(vec2<f32>(0.0), along / max(length(along), 1e-6), length(along) > 1e-3);
    let side = f32(index >> 1u) * 2.0 - 1.0;
    let offset = vec2<f32>(-direction.y, direction.x) * side * line.end_opacity_width_pixel.y * pixel;

    let at_end = (index & 1u) == 1u;
    let position = select(line.start, line.end, at_end);
    var out: Fragment;
    out.clip_position = vec4<f32>(position.xy + offset * position.w, position.zw);
    out.color = vec4<f32>(
        line.color_and_start_opacity.rgb,
        select(line.color_and_start_opacity.a, line.end_opacity_width_pixel.x, at_end),
    );
    return out;
}

@fragment
fn fs_main(in: Fragment) -> @location(0) vec4<f32> {
    return in.color;
}
