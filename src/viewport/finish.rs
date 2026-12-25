//! What bodies are made of, and which way the grain of that goes through them.

use glam::{DMat3, DVec3};
use serde::{Deserialize, Serialize};

use super::axes::Axis;
use super::changes::End;
use super::frame::{Frame, OwnBox};
use super::mesh::Mesh;

/// How far, in millimetres, the heart of the tree is outside a body to either side.
const HEART: [f64; 2] = [22.0, 34.0];
/// How much further along the tree a body is cut from for each millimetre that it is elsewhere, so
/// that no two that lie side by side look the same.
const APART: f64 = 3.0;
/// The sine of the widest angle between two directions that count as the same.
const PARALLEL: f64 = 1e-6;

/// Renaming any of these would keep files that have them from being read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Material {
    #[default]
    Plain,
    Pine,
    Oak,
    Beech,
    Walnut,
}

impl Material {
    pub const WOODS: [Self; 4] = [Self::Pine, Self::Oak, Self::Beech, Self::Walnut];

    pub fn name(self) -> &'static str {
        match self {
            Self::Plain => "Plain",
            Self::Pine => "Pine",
            Self::Oak => "Oak",
            Self::Beech => "Beech",
            Self::Walnut => "Walnut",
        }
    }

    pub fn has_grain(self) -> bool {
        Self::WOODS.contains(&self)
    }

    /// What `scene.wgsl` knows it by, which is nothing for a plain one.
    pub fn number(self) -> u32 {
        let wood = Self::WOODS.iter().position(|wood| *wood == self);
        wood.map_or(0, |wood| wood as u32 + 1)
    }
}

/// What to make a whole body look like.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Coat {
    pub material: Material,
    /// Which of the body's own axes the grain goes along.
    pub along: Axis,
    /// The axis that it went most nearly along, which it is called after.
    pub called: Axis,
}

impl Coat {
    /// One for a body in this box, with the grain along its own axis `along`.
    pub fn new(material: Material, along: Axis, own: &OwnBox) -> Self {
        Self {
            material,
            along,
            called: own.frame.called()[along as usize],
        }
    }

    /// What makes a body of this, unless it is already. From one wood to another, the grain goes on
    /// the same way.
    pub fn over(mesh: &Mesh, own: &OwnBox, material: Material) -> Option<Self> {
        let current = Self::on(mesh, own);
        match current {
            Some(current) if current.material == material => None,
            Some(current) if current.material.has_grain() && material.has_grain() => {
                Some(Self::new(material, current.along, own))
            }
            _ => Some(Self::lengthways(material, own)),
        }
    }

    /// What gives a wooden body its grain along the next one of its axes.
    pub fn turned(mesh: &Mesh, own: &OwnBox) -> Option<Self> {
        let current = Self::on(mesh, own).filter(|current| current.material.has_grain())?;
        let next = match current.along {
            Axis::X => Axis::Y,
            Axis::Y => Axis::Z,
            Axis::Z => Axis::X,
        };
        Some(Self::new(current.material, next, own))
    }

    /// What a body has now, if all of it is made of the same material.
    pub fn on(mesh: &Mesh, own: &OwnBox) -> Option<Self> {
        let mut faces = mesh.vertices.iter().map(|vertex| vertex.face);
        let first = mesh.finishes.get(&faces.next()?);
        let material = |finish: Option<&Finish>| finish.map_or(Material::Plain, |it| it.material);
        let is_same = |face| material(mesh.finishes.get(&face)) == material(first);
        let along = first.map_or(Axis::X, |finish| finish.along(own.frame));
        faces
            .all(is_same)
            .then(|| Self::new(material(first), along, own))
    }

    /// One with the grain along the longest side of a body.
    pub fn lengthways(material: Material, own: &OwnBox) -> Self {
        let size = own.reach[1] - own.reach[0];
        let longest = Axis::ALL.into_iter().reduce(|best, axis| {
            // Sides as good as equal always give the same one.
            let is_longer = size[axis as usize] > size[best as usize] + own.rounding();
            if is_longer { axis } else { best }
        });
        Self::new(material, longest.unwrap_or(Axis::X), own)
    }
}

/// What a face is made of. It goes along with its body, but never grows or bends with that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finish {
    pub material: Material,
    /// Its X goes along the grain, right through the heart of the tree.
    grain: Frame,
}

impl Finish {
    /// That of every face of a body in this box, unless it is to be plain.
    pub fn new(coat: Coat, own: &OwnBox) -> Option<Self> {
        let [x, y, z] = Axis::ALL.map(|axis| own.frame.direction(axis));
        let directions = match coat.along {
            Axis::X => [x, y, z],
            Axis::Y => [y, z, x],
            Axis::Z => [z, x, y],
        };
        let corner = own.corner([End::Min; 3]);
        let along = directions[0] * corner.element_sum() * APART;
        let heart = corner - along - directions[1] * HEART[0] - directions[2] * HEART[1];
        coat.material.has_grain().then(|| Self {
            material: coat.material,
            grain: Frame::along(directions).moved(heart),
        })
    }

    /// Where in the tree a point of the body comes from.
    pub fn in_tree(&self, point: DVec3) -> DVec3 {
        self.grain.to_own(point)
    }

    /// Which own axis of a body that stands like this the grain goes along.
    pub fn along(&self, body: Frame) -> Axis {
        let grain = self.grain.direction(Axis::X);
        let lean = |axis: Axis| body.direction(axis).dot(grain).abs();
        let nearest = Axis::ALL.into_iter();
        let nearest = nearest.max_by(|a, b| lean(*a).total_cmp(&lean(*b)));
        nearest.unwrap_or(Axis::X)
    }

    /// Whether two parts could be one piece of the same tree.
    pub fn runs_on_into(&self, other: &Self) -> bool {
        let [one, other_way] = [self, other].map(|finish| finish.grain.direction(Axis::X));
        self.material == other.material && one.cross(other_way).length() < PARALLEL
    }

    pub fn moved(self, by: DVec3) -> Self {
        Self {
            grain: self.grain.moved(by),
            ..self
        }
    }

    pub fn turned(self, by: DMat3, pivot: DVec3) -> Self {
        Self {
            grain: self.grain.turned(by, pivot),
            ..self
        }
    }

    pub fn scaled(self, about: DVec3, factor: f64) -> Self {
        Self {
            grain: self.grain.scaled(about, factor),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    fn own(size: DVec3, turn: DMat3) -> OwnBox {
        OwnBox {
            frame: Frame::default().tipped(turn),
            reach: [DVec3::ZERO, size],
            mitres: None,
        }
    }

    #[test]
    fn the_grain_goes_along_the_longest_side_however_the_body_stands() {
        for (size, longest) in [
            ([600.0, 40.0, 20.0], Axis::X),
            ([40.0, 600.0, 20.0], Axis::Y),
            ([40.0, 20.0, 600.0], Axis::Z),
            ([20.0, 20.0, 20.0], Axis::X),
        ] {
            for degrees in [0.0_f64, 30.0, 90.0] {
                let own = own(size.into(), DMat3::from_rotation_y(degrees.to_radians()));
                let coat = Coat::lengthways(Material::Oak, &own);
                assert_eq!(coat.along, longest);
                let finish = Finish::new(coat, &own).expect("has grain");
                assert_eq!(finish.along(own.frame), longest);
                // Going that way goes along the tree, and never nearer to its heart.
                let way = own.frame.direction(longest) * 10.0;
                let gone = finish.in_tree(way) - finish.in_tree(DVec3::ZERO);
                assert!(gone.abs_diff_eq(DVec3::X * 10.0, 1e-9), "{gone}");
            }
        }
        let own = own(DVec3::ONE, DMat3::IDENTITY);
        let plain = Coat::lengthways(Material::Plain, &own);
        assert_eq!(Finish::new(plain, &own), None);
    }

    #[test]
    fn another_wood_keeps_the_way_that_the_grain_was_turned() {
        use Material::{Oak, Pine, Plain};
        let mut mesh = Mesh::default();
        mesh.push_box(Vec3::ZERO, Vec3::new(20.0, 90.0, 30.0), Vec3::ONE);
        let own = own(DVec3::new(20.0, 90.0, 30.0), DMat3::IDENTITY);
        let coated = |coat: Coat| mesh.coated(coat, &own);
        let coat = |material, along| Coat::new(material, along, &own);
        assert_eq!(Coat::over(&mesh, &own, Plain), None);
        assert_eq!(Coat::turned(&mesh, &own), None);
        let oak = Coat::over(&mesh, &own, Oak).expect("something new");
        assert_eq!(oak, coat(Oak, Axis::Y));
        assert_eq!(Coat::over(&coated(oak), &own, Oak), None);
        let mut turned = oak;
        for along in [Axis::Z, Axis::X, Axis::Y, Axis::Z] {
            turned = Coat::turned(&coated(turned), &own).expect("has grain");
            assert_eq!(turned, coat(Oak, along));
        }
        let pine = Coat::over(&coated(turned), &own, Pine);
        assert_eq!(pine, Some(coat(Pine, Axis::Z)));
        // One that is partly plain is made of nothing in particular.
        let mut mixed = coated(oak);
        mixed.finishes.pop_last();
        assert_eq!(Coat::on(&mixed, &own), None);
        assert_eq!(Coat::over(&mixed, &own, Oak), Some(oak));
        assert_eq!(Coat::turned(&mixed, &own), None);
    }

    #[test]
    fn a_finish_goes_along_with_its_body_and_keeps_its_size() {
        let own = own(DVec3::new(90.0, 30.0, 20.0), DMat3::IDENTITY);
        let coat = Coat::lengthways(Material::Pine, &own);
        let finish = Finish::new(coat, &own).expect("has grain");
        let point = DVec3::new(12.0, 7.0, 3.0);
        let (by, turn) = (DVec3::new(5.0, -8.0, 2.0), DMat3::from_rotation_z(0.7));
        let is_same = |finish: Finish, to: DVec3| {
            let [one, other] = [
                self::Finish::in_tree(&finish, to),
                finish_at(point, &own, coat),
            ];
            assert!(one.abs_diff_eq(other, 1e-9), "{one} {other}");
        };
        is_same(finish.moved(by), point + by);
        is_same(finish.turned(turn, by), by + turn * (point - by));
        // A longer board has more grain in it, rather than longer grain.
        let scaled = finish.scaled(DVec3::ZERO, 3.0);
        let length = scaled.in_tree(point * 3.0) - scaled.in_tree(DVec3::ZERO);
        assert!((length.length() - point.length() * 3.0).abs() < 1e-9);
    }

    fn finish_at(point: DVec3, own: &OwnBox, coat: Coat) -> DVec3 {
        Finish::new(coat, own).expect("has grain").in_tree(point)
    }
}
