// The edges of a body as dark lines of constant width in pixels.

struct Scene {
    view_projection: mat4x4<f32>,
    /// The size of a pixel in normalised device coordinates.
    pixel: vec2<f32>,
    /// How far to draw lines towards the camera, as a share of depth.
    lift: f32,
}

@group(0) @binding(0) var<uniform> scene: Scene;

const COLOR: vec3<f32> = vec3<f32>(0.006, 0.007, 0.009);
/// In pixels.
const HALF_WIDTH: f32 = 0.9;

/// How far beyond the near plane a point is.
fn depth(point: vec4<f32>) -> f32 {
    return point.w - point.z;
}

@vertex
fn vs_main(
    @builtin(vertex_index) index: u32,
    @location(0) from_end: vec3<f32>,
    @location(1) to_end: vec3<f32>,
) -> @builtin(position) vec4<f32> {
    var start = scene.view_projection * vec4<f32>(from_end, 1.0);
    var end = scene.view_projection * vec4<f32>(to_end, 1.0);
    let depths = vec2<f32>(depth(start), depth(end));
    if max(depths.x, depths.y) < 0.0 {
        // Wholly behind the camera, so nowhere to be seen.
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    // Widening a line needs both ends on screen, which they are not behind the camera.
    let crossing = mix(start, end, depths.x / (depths.x - depths.y));
    start = select(start, crossing, depths.x < 0.0);
    end = select(end, crossing, depths.y < 0.0);

    let along = (end.xy / end.w - start.xy / start.w) / scene.pixel;
    // A line seen end-on has no direction, and no area to draw.
    let direction = select(vec2<f32>(0.0), along / max(length(along), 1e-6), length(along) > 1e-3);
    let side = f32(index >> 1u) * 2.0 - 1.0;
    // A little too long, so that the pieces of a curve leave no gaps between them.
    let onward = f32(index & 1u) * 2.0 - 1.0;
    let offset = (vec2<f32>(-direction.y, direction.x) * side + direction * onward * 0.5)
        * HALF_WIDTH * scene.pixel;
    let at_end = (index & 1u) == 1u;
    let position = select(start, end, at_end);
    let other = select(end, start, at_end);
    // The extra carries on sloping towards or away from the camera, or it would tilt the whole line
    // in front of others along the same edge.
    let slope = position.z / position.w - other.z / other.w;
    let extra = min(0.5 * HALF_WIDTH / max(length(along), 1e-6), 1.0);
    let height = (position.z / position.w + slope * extra) * (1.0 + scene.lift);
    return vec4<f32>(position.xy + offset * position.w, height * position.w, position.w);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(COLOR, 1.0);
}
