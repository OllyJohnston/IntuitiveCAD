//! The lines over the edges of a sheet that are trimmed off.

use egui::{Pos2, Rect, pos2};

/// Lines over all of a `sheet` but the `room` in it, this far apart from one to the next along an
/// edge.
pub fn hatches(sheet: Rect, room: Rect, gap: f32) -> Vec<[Pos2; 2]> {
    let beside = Rect::from_x_y_ranges(sheet.x_range(), room.y_range());
    let edges = [
        sheet.with_max_y(room.top()),
        sheet.with_min_y(room.bottom()),
        beside.with_max_x(room.left()),
        beside.with_min_x(room.right()),
    ];
    let start = sheet.min.x + sheet.min.y;
    let edges = edges.into_iter().filter(|edge| edge.is_positive());
    let lines = edges.flat_map(|edge| {
        // Every line has the same sum of x and y all along, so that those of all edges match up.
        let first = ((edge.min.x + edge.min.y - start) / gap).ceil() as i32;
        let last = ((edge.max.x + edge.max.y - start) / gap).floor() as i32;
        (first..=last).map(move |nth| {
            let sum = start + nth as f32 * gap;
            let left = edge.left().max(sum - edge.bottom());
            let right = edge.right().min(sum - edge.top());
            [left, right].map(|x| pos2(x, sum - x))
        })
    });
    lines.collect()
}
