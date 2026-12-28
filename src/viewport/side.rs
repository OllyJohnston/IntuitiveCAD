//! A flat side of a body as a sheet of paper to draw on.

use glam::{DVec2, DVec3};

use super::axes::Axis;
use super::faces::{Body, Flat, Region};
use super::floor_contact::FloorContact;
use super::frame::{Frame, OwnBox};
use super::mesh::Mesh;
use super::picking::Ray;

/// The cosine of the widest angle between two directions that still count as one.
const SAME_WAY: f64 = 1.0 - 1e-9;
/// Lines shorter than this many millimetres are not drawn.
const SHORTEST: f64 = 1e-3;
/// The most lines to rule a side with each way, however large it is.
const MOST_LINES: f64 = 400.0;

/// Places on it are how far along each of its two ways they are from the origin.
pub struct Side {
    flat: Flat,
    region: Region,
    /// What to call each of those ways.
    pub called: [Axis; 2],
    /// Its own lowest and highest corner.
    pub reach: [DVec2; 2],
}

impl Side {
    /// The side of a body with this number, if that is flat.
    pub fn new(mesh: &Mesh, contact: &FloorContact, number: u32) -> Option<Self> {
        Self::along(mesh, contact, number, None)
    }

    /// The same, with these for its ways if there are any to go by.
    pub fn along(
        mesh: &Mesh,
        contact: &FloorContact,
        number: u32,
        ways: Option<[DVec3; 2]>,
    ) -> Option<Self> {
        let body = Body::new(mesh, contact.bounds);
        let faces = body.flat_faces();
        let face = faces.iter().find(|face| face.number == number)?;
        let out = face.normal;
        let own = OwnBox::of(mesh, contact).frame.directions();
        let of_body = || match own.iter().position(|way| way.dot(out).abs() > SAME_WAY) {
            Some(across) => [own[(across + 1) % 3], own[(across + 2) % 3]],
            None => {
                // It slopes, or is of a part that was turned before it was merged.
                let edges = body.edges_of(face, body.slack).into_iter();
                let longest = edges.max_by(|(a, _), (b, _)| a.length().total_cmp(&b.length()));
                let along = longest.map_or(out.any_orthonormal_vector(), |(edge, _)| {
                    edge.direction().reject_from_normalized(out).normalize()
                });
                [along, out.cross(along)]
            }
        };
        let [u, v] = ways.unwrap_or_else(of_body);
        let [u, v] = right_handed(upwards(u), upwards(v), out);
        let flat = Flat {
            normal: out,
            origin: out * face.height,
            u,
            v,
        };
        let corners = body.triangles_of(face).flatten();
        let corners = corners.map(|corner| flat.lay(corner));
        let nowhere = [DVec2::INFINITY, DVec2::NEG_INFINITY];
        let reach = corners.fold(nowhere, |[min, max], at| [min.min(at), max.max(at)]);
        let names = Frame::along([u, v, out]).called();
        Some(Self {
            region: Region::new(body.triangles_of(face), &flat),
            called: [names[0], names[1]],
            reach,
            flat,
        })
    }

    /// Its ways, and which way it looks.
    pub fn ways(&self) -> [DVec3; 3] {
        [self.flat.u, self.flat.v, self.flat.normal]
    }

    pub fn out(&self) -> DVec3 {
        self.flat.normal
    }

    pub fn middle(&self) -> DVec2 {
        self.reach[0].midpoint(self.reach[1])
    }

    /// The place on it that is straight in front of a point, or behind that.
    pub fn lay(&self, point: DVec3) -> DVec2 {
        self.flat.lay(point)
    }

    /// Where a place on it is, or this far out of it.
    pub fn place(&self, at: DVec2, out: f64) -> DVec3 {
        self.flat.lift(at) + self.flat.normal * out
    }

    /// Where a ray that comes from in front meets its plane, and how far along that is.
    pub fn met(&self, ray: Ray) -> Option<(DVec2, f64)> {
        let out = self.flat.normal;
        let approach = -ray.direction.dot(out);
        let distance = (ray.origin - self.flat.origin).dot(out) / approach;
        let is_in_front = approach > 0.0 && distance > 0.0 && distance.is_finite();
        is_in_front.then(|| (self.flat.lay(ray.at(distance)), distance))
    }

    /// Whether there is any of the side at a place.
    pub fn has(&self, at: DVec2) -> bool {
        let [min, max] = self.reach;
        let is_near = at.cmpge(min).all() && at.cmple(max).all();
        let ends = [at - DVec2::X * SHORTEST, at + DVec2::X * SHORTEST];
        is_near
            && !self
                .region
                .clip(ends, DVec2::ZERO, SHORTEST / 4.0)
                .is_empty()
    }

    /// Lines both ways this far apart, counting from the lowest corner, wherever the side is, each with
    /// the way that it is across.
    pub fn ruled(&self, apart: f64) -> Vec<(usize, [DVec2; 2])> {
        let [min, max] = self.reach;
        let apart = apart.max((max - min).max_element() / MOST_LINES);
        let lines = [0, 1].into_iter().flat_map(|across| {
            let count = ((max - min)[across] / apart - SHORTEST).ceil() as usize;
            (1..count).map(move |line| (across, min[across] + line as f64 * apart))
        });
        let lines = lines.map(|(across, at)| (across, self.line(across, at)));
        lines
            .flat_map(|(across, line)| line.into_iter().map(move |ends| (across, ends)))
            .collect()
    }

    /// The line on it that is this far along one way.
    pub fn line(&self, across: usize, at: f64) -> Vec<[DVec2; 2]> {
        let ends = self.reach.map(|mut end| {
            end[across] = at;
            end
        });
        self.region.clip(ends, DVec2::ZERO, SHORTEST)
    }

    /// The edges round it.
    pub fn edges(&self) -> Vec<[DVec3; 2]> {
        let edges = self.region.boundary();
        edges
            .map(|ends| ends.map(|end| self.place(end, 0.0)))
            .collect()
    }
}

/// The same line, going up along whichever axis it goes the most.
fn upwards(way: DVec3) -> DVec3 {
    let most = way.abs().max_position();
    if way[most] < 0.0 { -way } else { way }
}

/// Two ways in the order in which turning from the first to the second goes round `out` as it should.
fn right_handed(u: DVec3, v: DVec3, out: DVec3) -> [DVec3; 2] {
    if u.cross(v).dot(out) < 0.0 {
        [v, u]
    } else {
        [u, v]
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;
    use crate::shape_maker::Placed;
    use crate::viewport::rotation::Rotation;

    fn sides(mesh: &Mesh) -> Vec<Side> {
        let contact = FloorContact::of(mesh).expect("not empty");
        let mut faces: Vec<_> = mesh.vertices.iter().map(|vertex| vertex.face).collect();
        faces.dedup();
        let sides = faces.iter().map(|face| Side::new(mesh, &contact, *face));
        sides.flatten().collect()
    }

    fn assert_is_paper(side: &Side) {
        let [u, v, out] = side.ways();
        assert!(u.cross(v).abs_diff_eq(out, 1e-9), "{u} {v} {out}");
        assert!(side.called[0] != side.called[1]);
        let above = side.place(side.middle(), 50.0);
        let ray = |direction| Ray {
            origin: above,
            direction,
        };
        let (at, distance) = side.met(ray(-out)).expect("in front");
        assert!(at.abs_diff_eq(side.middle(), 1e-9) && (distance - 50.0).abs() < 1e-9);
        assert!(side.met(ray(out)).is_none());
        assert!(side.has(at) && !side.has(side.reach[1] + 1.0));
    }

    #[test]
    fn every_side_of_a_box_goes_by_the_axes_however_that_is_turned() {
        let min = DVec3::new(10.0, 20.0, 5.0);
        let size = DVec3::new(100.0, 60.0, 18.0);
        let mesh = Placed::Box { min, size }.preview();
        let all = sides(&mesh);
        assert_eq!(all.len(), 6);
        for side in &all {
            assert_is_paper(side);
            for (way, called) in side.ways().into_iter().zip(side.called) {
                assert_eq!(
                    way,
                    called.direction(),
                    "it counts the way that the axis does"
                );
            }
        }
        let top = all.iter().find(|side| side.out() == DVec3::Z);
        let top = top.expect("a top");
        assert_eq!(top.reach, [DVec2::new(10.0, 20.0), DVec2::new(110.0, 80.0)]);
        // From its corner, and not along its own edges.
        assert_eq!(top.ruled(20.0).len(), 4 + 2);
        assert!(top.ruled(1e-6).len() < 1000);

        let turn = Rotation::new(Axis::Z, 30.0, None).expect("a turn");
        let turned = mesh.turned(turn.matrix(), DVec3::ZERO);
        let all = sides(&turned);
        assert_eq!(all.len(), 6);
        all.iter().for_each(assert_is_paper);
        let spans = all.iter().map(|side| {
            let span = side.reach[1] - side.reach[0];
            let (long, short) = (span.max_element(), span.min_element());
            [long, short].map(|length| length.round() as u32)
        });
        let mut spans: Vec<_> = spans.collect();
        spans.sort_unstable();
        let pairs = [[60, 18], [100, 18], [100, 60]];
        assert_eq!(spans, pairs.map(|pair| [pair; 2]).concat());
    }

    #[test]
    fn a_slope_is_drawn_on_along_its_edges_and_a_round_side_is_not() {
        let outline = [DVec3::ZERO, DVec3::Z * 30.0, DVec3::X * 40.0];
        let wedge = Mesh::prism(&outline, DVec3::Y * 90.0, Vec3::ONE);
        let slope = DVec3::new(0.6, 0.0, 0.8);
        let all = sides(&wedge);
        let side = all.iter().find(|side| side.out().dot(slope) > 0.999);
        let side = side.expect("the slope");
        assert_is_paper(side);
        let span = side.reach[1] - side.reach[0];
        let mut span = span.to_array();
        span.sort_by(f64::total_cmp);
        assert!((span[0] - 50.0).abs() < 1e-3 && (span[1] - 90.0).abs() < 1e-3);

        let rod = Mesh::rod([DVec3::ZERO, DVec3::Z * 40.0], 10.0, Vec3::ONE);
        let ends = sides(&rod);
        assert!(ends.iter().all(|end| end.out().z.abs() > 0.999));
        assert_eq!(ends.len(), 2);
    }
}
