//! One exact solid, and the operations that make a new one out of it.

use std::collections::{HashMap, HashSet};
use std::slice;

use cadrum::{Color, Edge, Error, Face, Solid, SurfaceKind, Tessellation};
use glam::{DVec3, Vec3};

use super::protocol::{Anchor, Boolean};

/// The smallest and largest lengths, in millimetres, that the library can be trusted with.
const LENGTHS: std::ops::RangeInclusive<f64> = 1e-3..=1e7;

/// Lengths closer together than this many millimetres are the same.
const PRECISION: f64 = 1e-6;

/// Why an operation could not be done, in words for the user.
pub type Outcome<T> = Result<T, String>;

pub struct Shape {
    pub solid: Solid,
    pub names: Names,
}

impl Shape {
    pub fn cuboid(min: DVec3, size: DVec3, color: Vec3) -> Outcome<Self> {
        check_point(min)?;
        size.to_array().into_iter().try_for_each(check_length)?;
        Ok(Self::painted(Solid::cube(min, min + size), color))
    }

    pub fn cylinder(base: DVec3, height: DVec3, radius: f64, color: Vec3) -> Outcome<Self> {
        check_point(base)?;
        check_length(height.length())?;
        check_length(radius)?;
        let solid = Solid::cylinder(radius, height).translate(base);
        Ok(Self::painted(solid, color))
    }

    pub fn prism(outline: &[DVec3], sweep: DVec3, color: Vec3) -> Outcome<Self> {
        outline.iter().copied().try_for_each(check_point)?;
        check_length(sweep.length())?;
        let solid = Edge::polygon(outline)
            .map_err(explain)
            .and_then(|edges| swept(&edges, sweep))?;
        if solid.volume().abs() < PRECISION {
            return Err("The outline has no area.".into());
        }
        Ok(Self::painted(solid, color))
    }

    /// A new body of one colour, which each face keeps when the body is worked into another.
    fn painted(solid: Solid, color: Vec3) -> Self {
        // The solid's own colour is for the faces that later operations add to it.
        let mut solid = solid.color(to_paint(color));
        paint_faces(&mut solid, to_paint(color));
        Self {
            names: Names::default().carried_to(&solid),
            solid,
        }
    }

    /// The same body after a change to it.
    fn becomes(&self, solid: Solid) -> Self {
        Self {
            names: self.names.carried_to(&solid),
            solid,
        }
    }

    pub fn extrude(&self, face: u32, distance: f64) -> Outcome<Self> {
        check_length(distance.abs())?;
        let face = self.face(face)?;
        let is_flat =
            |face: &Face| matches!(face.surface(), Some(s) if s.kind == SurfaceKind::Plane);
        if !is_flat(face) {
            return Err("Only a flat face can be extruded.".into());
        }
        let (_, outwards) = face.project(face.center());
        if let Some(moved) = self.moved(face, outwards, distance) {
            return Ok(self.becomes(moved));
        }
        let mut added = swept(outline_of(face), outwards * distance)?;
        if let Some(&color) = self.solid.colormap().get(&face.id()) {
            paint_faces(&mut added, color);
        }
        let joined = if distance > 0.0 {
            &self.solid + &added
        } else {
            &self.solid - &added
        };
        self.becomes(joined.build().map_err(explain)?).seamless()
    }

    /// The body with a flat face moved to where extruding would put it, if that comes to the same.
    /// Unlike adding or cutting away a part, this leaves every face its number.
    fn moved(&self, face: &Face, outwards: DVec3, distance: f64) -> Option<Solid> {
        let beside = self.faces_beside_edges();
        let runs_straight_out = face.iter_edge().all(|edge| {
            beside[&edge.id()]
                .iter()
                .filter(|other| other.id() != face.id())
                .all(|other| {
                    let (_, normal) = other.project(edge.start_point());
                    normal.dot(outwards).abs() < 1e-9
                })
        });
        if !runs_straight_out {
            return None;
        }
        let moved = self.solid.offset(distance, [face]).ok()?;
        // It comes out differently when the face runs into another part of the body on its way.
        let gained = moved.volume() - self.solid.volume();
        let expected = face.area() * distance;
        let is_same = (gained - expected).abs() < 1e-9 * self.solid.volume();
        (is_same && moved.volume() > PRECISION).then_some(moved)
    }

    /// The faces on either side of each edge, by the identity of the edge.
    pub fn faces_beside_edges(&self) -> HashMap<u64, Vec<&Face>> {
        let mut beside: HashMap<_, Vec<_>> = HashMap::new();
        for face in self.solid.iter_face() {
            for edge in face.iter_edge() {
                beside.entry(edge.id()).or_default().push(face);
            }
        }
        beside
    }

    /// Merges the faces and edges that carry straight on into one another.
    fn seamless(&self) -> Outcome<Self> {
        Ok(self.becomes(self.solid.clean().map_err(explain)?))
    }

    pub fn resize(&self, size: DVec3, anchors: [Anchor; 3]) -> Outcome<Self> {
        size.to_array().into_iter().try_for_each(check_length)?;
        let fixed = self.anchored_at(anchors)?;
        let mut resized = self.becomes(self.solid.shallow());
        for axis in 0..3 {
            let extent = resized.extent(axis)?;
            let change = size[axis] - extent.length();
            if change.abs() > PRECISION {
                let moved = resized
                    .solid
                    .offset(change / extent.growth, extent.movable.iter().copied())
                    .map_err(explain)?;
                resized = resized.becomes(moved);
            }
        }
        // Changing one width of a round body changes the other as well.
        for axis in 0..3 {
            if (resized.extent(axis)?.length() - size[axis]).abs() > PRECISION {
                return Err("A round body has to stay round, so both widths must match.".into());
            }
        }
        let shift = fixed - resized.anchored_at(anchors)?;
        Ok(resized.becomes(resized.solid.shallow().translate(shift)))
    }

    /// The point of the body that its anchors hold in place.
    fn anchored_at(&self, anchors: [Anchor; 3]) -> Outcome<DVec3> {
        let mut point = DVec3::ZERO;
        for (axis, anchor) in anchors.into_iter().enumerate() {
            point[axis] = self.extent(axis)?.at(anchor);
        }
        Ok(point)
    }

    pub fn moved_by(&self, by: DVec3) -> Outcome<Self> {
        check_point(by)?;
        Ok(self.becomes(self.solid.shallow().translate(by)))
    }

    pub fn fillet(&self, edges: &[u32], radius: f64) -> Outcome<Self> {
        check_length(radius)?;
        if edges.is_empty() {
            return Err("No edges were chosen.".into());
        }
        let edges = edges
            .iter()
            .map(|&edge| self.edge(edge))
            .collect::<Outcome<Vec<_>>>()?;
        let rounded = self.solid.fillet_edges(radius, edges).map_err(explain)?;
        Ok(self.becomes(rounded))
    }

    pub fn combine(&self, tool: &Self, operation: Boolean) -> Outcome<Self> {
        let (body, tool) = (&self.solid, &tool.solid);
        let combined = match operation {
            Boolean::Union => body + tool,
            Boolean::Subtract => body - tool,
            Boolean::Intersect => body * tool,
        };
        self.becomes(combined.build().map_err(explain)?).seamless()
    }

    fn face(&self, number: u32) -> Outcome<&Face> {
        self.solid
            .iter_face()
            .find(|face| self.names.faces.get(&face.id()) == Some(&number))
            .ok_or_else(|| "That face is no longer there.".into())
    }

    fn edge(&self, number: u32) -> Outcome<&Edge> {
        self.solid
            .iter_edge()
            .find(|edge| self.names.edges.get(&edge.id()) == Some(&number))
            .ok_or_else(|| "That edge is no longer there.".into())
    }

    /// Where the body starts and ends along an axis, if it has flat or round sides there.
    fn extent(&self, axis: usize) -> Outcome<Extent<'_>> {
        let [min, max] = self.solid.bounding_box().map(|corner| corner[axis]);
        // The library leaves some room around the box.
        let is_at = |place: f64, side: f64| (place - side).abs() < 1e-5;
        let (mut low, mut high, mut tops) = (None, None, Vec::new());
        for face in self.solid.iter_face() {
            let Some(surface) = face.surface() else {
                continue;
            };
            let along = surface.axis_z[axis].abs();
            match surface.kind {
                SurfaceKind::Plane if along > 1.0 - 1e-12 => {
                    let place = surface.origin[axis];
                    if is_at(place, min) {
                        low = Some(place);
                    } else if is_at(place, max) {
                        high = Some(place);
                        tops.push(face);
                    }
                }
                SurfaceKind::Cylinder { radius } if along < 1e-12 => {
                    let reach = [-radius, radius].map(|side| surface.origin[axis] + side);
                    if is_at(reach[0], min) && is_at(reach[1], max) {
                        return Ok(Extent {
                            reach,
                            movable: vec![face],
                            growth: 2.0,
                        });
                    }
                }
                _ => {}
            }
        }
        let reach = low.zip(high).map(|(low, high)| [low, high]);
        Ok(Extent {
            reach: reach.ok_or("This body has no flat or round side to move.")?,
            movable: tops,
            growth: 1.0,
        })
    }
}

/// How far a body reaches along one axis, and the faces to move to change that.
struct Extent<'a> {
    reach: [f64; 2],
    movable: Vec<&'a Face>,
    /// How much longer the reach gets for each millimetre that the faces move out.
    growth: f64,
}

impl Extent<'_> {
    fn length(&self) -> f64 {
        self.reach[1] - self.reach[0]
    }

    fn at(&self, anchor: Anchor) -> f64 {
        let [low, high] = self.reach;
        match anchor {
            Anchor::Min => low,
            Anchor::Center => f64::midpoint(low, high),
            Anchor::Max => high,
        }
    }
}

/// Small lasting numbers for the faces and edges of one body.
///
/// The library's own identities are memory addresses, which are later reused. These never are, so
/// asking for a face that has gone fails instead of finding a different one.
#[derive(Default)]
pub struct Names {
    next: u32,
    pub faces: HashMap<u64, u32>,
    pub edges: HashMap<u64, u32>,
}

impl Names {
    /// The names for what a solid has become, while the solid named so far still exists.
    fn carried_to(&self, solid: &Solid) -> Self {
        let mut origins: HashMap<_, Vec<_>> = HashMap::new();
        for [new, old] in solid.iter_history() {
            origins.entry(new).or_default().push(old);
        }
        let mut names = Self {
            next: self.next,
            ..Self::default()
        };
        let mut taken = HashSet::new();
        for id in solid.iter_face().map(Face::id) {
            let origins = origins.get(&id).map_or(slice::from_ref(&id), Vec::as_slice);
            // Of several faces merged, the oldest gives the number.
            let kept = origins.iter().filter_map(|origin| self.faces.get(origin));
            // Of a face cut in two, one half keeps it.
            let name = kept.min().copied().filter(|&name| taken.insert(name));
            let name = name.unwrap_or_else(|| names.new_name());
            names.faces.insert(id, name);
        }
        for id in solid.iter_edge().map(Edge::id) {
            let kept = self.edges.get(&id).copied();
            let name = kept.unwrap_or_else(|| names.new_name());
            names.edges.insert(id, name);
        }
        names
    }

    fn new_name(&mut self) -> u32 {
        let name = self.next;
        self.next += 1;
        name
    }
}

/// Sweeps an outline along a straight line.
fn swept<'a>(outline: impl IntoIterator<Item = &'a Edge>, sweep: DVec3) -> Outcome<Solid> {
    let solid = Solid::extrude(outline, sweep).map_err(explain)?;
    // The library uses one face, in two places, for both ends. A copy gives each its own identity.
    Ok(solid.clone())
}

/// The edges around a face, one after another: first its outer edge, then those of any holes.
fn outline_of(face: &Face) -> Vec<&Edge> {
    let meets = |a: DVec3, b: DVec3| a.distance(b) <= Edge::precision_distance();
    let mut rest: Vec<_> = face.iter_edge().collect();
    let mut loops = Vec::new();
    while let Some(first) = rest.pop() {
        let (start, mut end) = (first.start_point(), first.end_point());
        let mut around = vec![first];
        while !meets(start, end)
            && let Some(next) = rest
                .iter()
                .position(|edge| meets(end, edge.start_point()) || meets(end, edge.end_point()))
        {
            let next = rest.swap_remove(next);
            end = if meets(end, next.start_point()) {
                next.end_point()
            } else {
                next.start_point()
            };
            around.push(next);
        }
        loops.push(around);
    }
    // A hole takes up less room than what it is in.
    loops.sort_by(|a, b| room_taken(b).total_cmp(&room_taken(a)));
    loops.concat()
}

/// The diagonal of the box around some edges.
fn room_taken(edges: &[&Edge]) -> f64 {
    let points = edges
        .iter()
        .flat_map(|edge| edge.approximation_segments(Tessellation::default()));
    points
        .map(|point| (point, point))
        .reduce(|(min, max), (point, _)| (min.min(point), max.max(point)))
        .map_or(0.0, |(min, max)| min.distance(max))
}

fn paint_faces(solid: &mut Solid, color: Color) {
    let faces: Vec<_> = solid.iter_face().map(Face::id).collect();
    let paints = faces.into_iter().map(|face| (face, color));
    solid.colormap_mut().extend(paints);
}

fn to_paint(color: Vec3) -> Color {
    let [r, g, b] = color.to_array();
    Color { r, g, b }
}

/// The library stops the whole program when given an impossible size, so none may reach it.
fn check_length(length: f64) -> Outcome<()> {
    if LENGTHS.contains(&length) {
        Ok(())
    } else {
        Err(format!("{length} mm is not a size that can be made."))
    }
}

fn check_point(point: DVec3) -> Outcome<()> {
    if point.is_finite() && point.abs().max_element() <= *LENGTHS.end() {
        Ok(())
    } else {
        Err(format!("{point} is too far away to put anything."))
    }
}

/// Puts the library's reasons in plain words, and logs the original.
pub fn explain(error: Error) -> String {
    log::info!(error:%; "Kernel operation failed");
    match error {
        Error::NotOne(0) => "Nothing would be left of the body.",
        Error::NotOne(_) => "The result would be separate pieces, not one body.",
        Error::Fillet(_) => "The radius is too large for these edges.",
        Error::Offset(_) => "The body cannot be changed that far without folding into itself.",
        Error::Extrude(_) | Error::Edge(_) => "The outline is not a closed flat shape.",
        Error::Io(error) => return format!("The file could not be written: {error}."),
        _ => "The shape could not be worked out.",
    }
    .into()
}

#[cfg(test)]
pub mod test_support {
    use super::*;

    pub const GREY: Vec3 = Vec3::splat(0.4);

    pub fn cube(size: f64) -> Shape {
        Shape::cuboid(DVec3::ZERO, DVec3::splat(size), GREY).expect("a good cube")
    }

    impl Shape {
        /// The exact lowest and highest points along each axis.
        pub fn reach(&self) -> [DVec3; 2] {
            let ends = [0, 1, 2].map(|axis| self.extent(axis).expect("has sides").reach);
            [0, 1].map(|end| DVec3::from_array(ends.map(|reach| reach[end])))
        }

        pub fn face_towards(&self, direction: DVec3) -> u32 {
            let face = self
                .solid
                .iter_face()
                .filter(|face| (face.project(face.center()).1 - direction).length() < 1e-9)
                .max_by(|a, b| {
                    let height = |face: &Face| face.center().dot(direction);
                    height(a).total_cmp(&height(b))
                })
                .expect("a face looking that way");
            self.names.faces[&face.id()]
        }

        /// The edges whose middle passes a test.
        pub fn edges_where(&self, passes: impl Fn(DVec3) -> bool) -> Vec<u32> {
            self.solid
                .iter_edge()
                .filter(|edge| passes((edge.start_point() + edge.end_point()) / 2.0))
                .map(|edge| self.names.edges[&edge.id()])
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::test_support::*;
    use super::*;

    /// Nanometres: far finer than anything can be shown or made.
    const EXACT: f64 = 1e-6;

    fn assert_volume(shape: &Shape, expected: f64) {
        let volume = shape.solid.volume();
        assert!(
            (volume - expected).abs() < expected * 1e-9,
            "{volume} instead of {expected}"
        );
    }

    fn assert_reach(shape: &Shape, min: DVec3, max: DVec3) {
        let [low, high] = shape.reach();
        assert!(low.abs_diff_eq(min, EXACT), "starts at {low} not {min}");
        assert!(high.abs_diff_eq(max, EXACT), "ends at {high} not {max}");
    }

    fn rod(radius: f64, height: f64) -> Shape {
        Shape::cylinder(DVec3::ZERO, DVec3::Z * height, radius, GREY).expect("a good rod")
    }

    #[test]
    fn a_box_has_exactly_the_size_and_place_asked_for() {
        let (min, size) = (DVec3::new(60.0, -70.0, 0.02), DVec3::new(30.0, 40.0, 20.0));
        let shape = Shape::cuboid(min, size, GREY).expect("a good box");
        assert_volume(&shape, 24_000.0);
        assert_reach(&shape, min, min + size);
    }

    #[test]
    fn a_cylinder_is_truly_round_and_stands_where_asked() {
        let base = DVec3::new(10.0, 20.0, 5.0);
        let shape = Shape::cylinder(base, DVec3::Z * 40.0, 15.0, GREY).expect("a good cylinder");
        assert_volume(&shape, PI * 225.0 * 40.0);
        let reach = DVec3::new(15.0, 15.0, 0.0);
        assert_reach(&shape, base - reach, base + reach + DVec3::Z * 40.0);
    }

    #[test]
    fn a_prism_fills_its_outline() {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]].map(|[y, z]| DVec3::new(0.0, y, z));
        let shape = Shape::prism(&outline, DVec3::X * 20.0, GREY).expect("a good prism");
        assert_volume(&shape, 12_000.0);
        assert_eq!(shape.solid.iter_face().count(), 5);
    }

    #[test]
    fn every_face_and_edge_has_an_identity_of_its_own() {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]].map(|[y, z]| DVec3::new(0.0, y, z));
        let swept = Shape::prism(&outline, DVec3::X * 20.0, GREY).expect("a good prism");
        let slope = swept.face_towards(DVec3::new(0.0, -0.6, 0.8));
        let raised = swept.extrude(slope, 10.0).expect("room to grow");
        let joined = cube(20.0)
            .combine(&swept, Boolean::Union)
            .expect("they touch");
        for shape in [cube(20.0), rod(5.0, 20.0), swept, raised, joined] {
            let numbers: HashSet<_> = shape.names.faces.values().collect();
            assert_eq!(numbers.len(), shape.solid.iter_face().count());
            assert_eq!(shape.names.edges.len(), shape.solid.iter_edge().count());
        }
    }

    #[test]
    fn impossible_sizes_are_turned_down() {
        for bad in [0.0, -5.0, f64::NAN, f64::INFINITY, 1e-9, 1e12] {
            let size = DVec3::new(10.0, bad, 10.0);
            assert!(Shape::cuboid(DVec3::ZERO, size, GREY).is_err(), "{bad}");
            assert!(Shape::cylinder(DVec3::ZERO, DVec3::Z, bad, GREY).is_err());
            assert!(cube(50.0).resize(size, [Anchor::Min; 3]).is_err());
            assert!(cube(50.0).fillet(&[], bad).is_err());
        }
        for bad in [0.0, f64::NAN, f64::INFINITY, 1e-9, 1e12] {
            assert!(Shape::cylinder(DVec3::ZERO, DVec3::Z * bad, 5.0, GREY).is_err());
            assert!(cube(50.0).extrude(0, bad).is_err());
        }
        for bad in [f64::NAN, f64::INFINITY, 1e12] {
            assert!(Shape::cuboid(DVec3::splat(bad), DVec3::ONE, GREY).is_err());
        }
        let line = [DVec3::ZERO, DVec3::X, DVec3::X * 2.0];
        assert!(Shape::prism(&line, DVec3::Z, GREY).is_err());
        assert!(Shape::prism(&line[..2], DVec3::Z, GREY).is_err());
    }

    #[test]
    fn pushing_a_50_mm_cube_out_by_30_makes_exactly_80() {
        let cube = cube(50.0);
        let pushed = cube.extrude(cube.face_towards(DVec3::Z), 30.0);
        let pushed = pushed.expect("room to grow");
        assert_reach(&pushed, DVec3::ZERO, DVec3::new(50.0, 50.0, 80.0));
        assert_volume(&pushed, 200_000.0);
        // Still a plain box, with no seam where the new part joins on.
        assert_eq!(pushed.solid.iter_face().count(), 6);
        assert_eq!(pushed.solid.iter_edge().count(), 12);

        let back = pushed.extrude(pushed.face_towards(DVec3::Z), -30.0);
        let back = back.expect("room to shrink");
        assert_reach(&back, DVec3::ZERO, DVec3::splat(50.0));
        assert_volume(&back, 125_000.0);
    }

    #[test]
    fn a_sloping_face_moves_straight_out() {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]].map(|[y, z]| DVec3::new(0.0, y, z));
        let ramp = Shape::prism(&outline, DVec3::X * 20.0, GREY).expect("a good prism");
        let slope = ramp.face_towards(DVec3::new(0.0, -0.6, 0.8));
        let raised = ramp.extrude(slope, 10.0).expect("room to grow");
        assert_volume(&raised, 12_000.0 + 50.0 * 20.0 * 10.0);
    }

    #[test]
    fn a_pushed_face_keeps_its_number_and_goes_straight_even_from_leaning_sides() {
        let outline = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];
        let outline = outline.map(|[x, y]| DVec3::new(x, y, 0.0));
        for (lean, end) in [(0.0, 20.0), (10.0, 30.0)] {
            let sweep = DVec3::new(lean, 0.0, 20.0);
            let block = Shape::prism(&outline, sweep, GREY).expect("a good prism");
            let top = block.face_towards(DVec3::Z);
            let pushed = block.extrude(top, 10.0).expect("room to grow");
            assert_volume(&pushed, 8000.0 + 4000.0);
            let [_, max] = pushed.solid.bounding_box();
            assert!(max.abs_diff_eq(DVec3::new(end, 20.0, 30.0), 1e-5), "{max}");
            assert!(lean != 0.0 || pushed.face_towards(DVec3::Z) == top);
        }
    }

    #[test]
    fn pushing_a_face_into_another_part_of_the_body_joins_them() {
        // A 20 mm slot, 30 mm deep, in the top of a cube. Its floor rises out of it.
        let slot = Shape::cuboid(
            DVec3::new(10.0, -5.0, 20.0),
            DVec3::new(20.0, 60.0, 40.0),
            GREY,
        );
        let slotted = cube(50.0).combine(&slot.expect("a good box"), Boolean::Subtract);
        let slotted = slotted.expect("a slot");
        let wall = slotted.solid.iter_face().find(|face| {
            let (_, normal) = face.project(face.center());
            normal.abs_diff_eq(DVec3::X, 1e-9) && face.center().x < 20.0
        });
        let wall = slotted.names.faces[&wall.expect("a wall in the slot").id()];
        let filled = slotted.extrude(wall, 25.0).expect("room to grow");
        assert_volume(&filled, 125_000.0);
        // Cuts the wider side of the slot down to below its floor.
        let wider = DVec3::new(40.0, 25.0, 50.0);
        let mut faces = slotted.solid.iter_face();
        let side = faces.find(|face| face.center().abs_diff_eq(wider, 1e-6));
        let side = slotted.names.faces[&side.expect("a top beside the slot").id()];
        let deeper = slotted.extrude(side, -40.0).expect("something left");
        assert_volume(&deeper, 125_000.0 - 30_000.0 - 1000.0 * 40.0);
    }

    #[test]
    fn a_face_with_a_hole_keeps_it_when_pushed_out() {
        let at = |x, y| DVec3::new(x, y, -5.0);
        let mut plate = cube(50.0);
        for (place, radius) in [(at(15.0, 15.0), 5.0), (at(35.0, 30.0), 8.0)] {
            let drill = Shape::cylinder(place, DVec3::Z * 60.0, radius, GREY);
            let drill = drill.expect("a good cylinder");
            plate = plate.combine(&drill, Boolean::Subtract).expect("holes");
        }
        let thicker = plate.extrude(plate.face_towards(DVec3::Z), 10.0);
        let thicker = thicker.expect("room to grow");
        assert_volume(&thicker, (2500.0 - PI * (25.0 + 64.0)) * 60.0);
        // Four sides, two ends and two holes, all without seams.
        assert_eq!(thicker.solid.iter_face().count(), 8);
    }

    #[test]
    fn a_round_side_cannot_be_pushed_straight_out() {
        let rod = rod(5.0, 20.0);
        let side = rod.solid.iter_face().find(|face| face.area() > 200.0);
        let side = rod.names.faces[&side.expect("a round side").id()];
        assert!(rod.extrude(side, 5.0).is_err());
        let top = rod.extrude(rod.face_towards(DVec3::Z), 5.0);
        assert_volume(&top.expect("a flat end"), PI * 25.0 * 25.0);
    }

    #[test]
    fn cutting_a_body_away_completely_is_turned_down() {
        let cube = cube(50.0);
        assert!(cube.extrude(cube.face_towards(DVec3::Z), -50.0).is_err());
    }

    #[test]
    fn a_resized_body_keeps_its_anchored_sides_in_place() {
        let min = DVec3::splat(10.0);
        let shape = Shape::cuboid(min, DVec3::splat(20.0), GREY).expect("a good box");
        let size = DVec3::new(30.0, 40.0, 15.0);
        let resized = shape
            .resize(size, [Anchor::Min, Anchor::Center, Anchor::Max])
            .expect("a good size");
        let expected = DVec3::new(10.0, 0.0, 15.0);
        assert_reach(&resized, expected, expected + size);
        assert_volume(&resized, 18_000.0);
    }

    #[test]
    fn bodies_of_several_parts_can_be_resized_too() {
        let tower = Shape::cuboid(DVec3::splat(10.0), DVec3::new(10.0, 10.0, 60.0), GREY);
        let joined = cube(50.0).combine(&tower.expect("a good box"), Boolean::Union);
        let taller = joined
            .expect("they overlap")
            .resize(DVec3::new(50.0, 50.0, 90.0), [Anchor::Min; 3])
            .expect("a good size");
        assert_reach(&taller, DVec3::ZERO, DVec3::new(50.0, 50.0, 90.0));
        assert_volume(&taller, 125_000.0 + 100.0 * 40.0);
    }

    #[test]
    fn a_cylinder_stays_round_when_resized() {
        let wider = rod(5.0, 20.0)
            .resize(DVec3::new(30.0, 30.0, 25.0), [Anchor::Min; 3])
            .expect("equal both ways");
        assert_volume(&wider, PI * 225.0 * 25.0);
        let corner = DVec3::new(-5.0, -5.0, 0.0);
        assert_reach(&wider, corner, corner + DVec3::new(30.0, 30.0, 25.0));

        let oval = rod(5.0, 20.0).resize(DVec3::new(30.0, 20.0, 20.0), [Anchor::Min; 3]);
        assert!(oval.is_err());
    }

    #[test]
    fn a_rounded_edge_is_a_true_quarter_circle() {
        let cube = cube(20.0);
        let edges = cube.edges_where(|middle| middle.x == 20.0 && middle.y == 20.0);
        assert_eq!(edges.len(), 1);
        let rounded = cube.fillet(&edges, 4.0).expect("a small enough radius");
        assert_volume(&rounded, 8000.0 - (16.0 - PI * 4.0) * 20.0);
        let is_round = |face: &Face| {
            face.surface().is_some_and(
                |surface| matches!(surface.kind, SurfaceKind::Cylinder { radius } if radius == 4.0),
            )
        };
        assert_eq!(
            rounded
                .solid
                .iter_face()
                .filter(|face| is_round(face))
                .count(),
            1
        );
        assert!(cube.fillet(&edges, 40.0).is_err());
        assert!(cube.fillet(&[], 4.0).is_err());
    }

    #[test]
    fn joining_cutting_and_overlapping_are_exact() {
        let block = cube(20.0);
        let drill = Shape::cylinder(DVec3::new(10.0, 10.0, -5.0), DVec3::Z * 30.0, 4.0, GREY);
        let drill = drill.expect("a good cylinder");
        let (within, whole) = (PI * 16.0 * 20.0, PI * 16.0 * 30.0);
        let volume_of = |operation, expected| {
            let made = block.combine(&drill, operation).expect("they overlap");
            assert_volume(&made, expected);
        };
        volume_of(Boolean::Subtract, 8000.0 - within);
        volume_of(Boolean::Intersect, within);
        volume_of(Boolean::Union, 8000.0 + whole - within);
    }

    #[test]
    fn boxes_joined_flush_become_one_plain_box() {
        let beside = Shape::cuboid(DVec3::X * 20.0, DVec3::splat(20.0), GREY);
        let joined = cube(20.0).combine(&beside.expect("a good box"), Boolean::Union);
        let joined = joined.expect("they touch");
        assert_volume(&joined, 16_000.0);
        assert_eq!(joined.solid.iter_edge().count(), 12);
    }

    #[test]
    fn results_that_are_not_one_body_are_turned_down() {
        let block = cube(20.0);
        let apart = Shape::cuboid(DVec3::splat(50.0), DVec3::ONE, GREY).expect("a good box");
        assert!(block.combine(&apart, Boolean::Union).is_err());
        assert!(block.combine(&apart, Boolean::Intersect).is_err());
        let slab = Shape::cuboid(
            DVec3::new(-5.0, -5.0, 8.0),
            DVec3::new(30.0, 30.0, 4.0),
            GREY,
        );
        let slab = slab.expect("a good box");
        assert!(block.combine(&slab, Boolean::Subtract).is_err());
    }

    #[test]
    fn untouched_faces_keep_their_numbers_and_new_ones_are_never_reused() {
        let cube = cube(20.0);
        let [top, right, left] = [DVec3::Z, DVec3::X, -DVec3::X].map(|to| cube.face_towards(to));
        let edges = cube.edges_where(|middle| middle.x == 20.0 && middle.y == 20.0);
        let rounded = cube.fillet(&edges, 4.0).expect("a small enough radius");
        for (number, towards) in [(top, DVec3::Z), (right, DVec3::X), (left, -DVec3::X)] {
            assert_eq!(rounded.face_towards(towards), number);
        }
        let before: HashSet<_> = cube
            .names
            .faces
            .values()
            .chain(cube.names.edges.values())
            .collect();
        let round = rounded
            .names
            .faces
            .values()
            .filter(|number| !before.contains(number));
        assert_eq!(round.count(), 1);
        assert_eq!(rounded.names.faces.len(), 7);
        // The edge that was rounded off has gone, and nothing took over its number.
        assert!(rounded.fillet(&edges, 1.0).is_err());
    }
}
