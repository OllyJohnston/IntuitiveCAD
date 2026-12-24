//! Says what other objects one that is being moved has come to.

use glam::DVec3;

use crate::viewport::axes::Axis;
use crate::viewport::faces::is_same_way;
use crate::viewport::joins::Join;
use crate::viewport::landmarks::Kind;
use crate::viewport::surroundings::InLine;

/// Another body that the one being moved touches or is in line with.
#[derive(Clone, Debug, PartialEq)]
pub struct Met {
    /// What to call it, such as "box 2".
    pub name: String,
    pub is_touching: bool,
    /// Which way those sides look that are in line with its own.
    pub sides: Vec<DVec3>,
}

impl Met {
    fn new(name: String, is_touching: bool, sides: Vec<DVec3>) -> Self {
        Self {
            name,
            is_touching,
            sides,
        }
    }
}

/// What a body has come to that meets others like this, by their index, and is in line with some.
/// Also returns the lines around those sides that no touching area marks.
pub fn gather(
    joins: &[(usize, Vec<Join>)],
    in_line: Vec<InLine>,
    name: impl Fn(usize) -> String,
) -> (Vec<Met>, Vec<[DVec3; 2]>) {
    let mut met: Vec<(usize, Met)> = Vec::new();
    // The ways that a body is held already. It takes only one thing to explain each of them.
    let mut held: Vec<DVec3> = Vec::new();
    for (other, joins) in joins {
        let touching: Vec<_> = joins.iter().filter(|join| join.is_touching()).collect();
        if !touching.is_empty() {
            let sides = touching.iter().flat_map(|join| &join.sides);
            let sides = sides.filter(|side| side.out == 0.0);
            let sides = sides.map(|side| side.outwards).collect();
            held.extend(touching.iter().map(|join| join.towards));
            met.push((*other, Met::new(name(*other), true, sides)));
        }
    }
    let is_touched = |line: &InLine| met.iter().any(|(other, _)| *other == line.other);
    let (near, far): (Vec<_>, Vec<_>) = in_line.into_iter().partition(is_touched);
    let mut outlines = Vec::new();
    for InLine {
        other,
        side,
        outlines: around,
    } in near
    {
        let touched = met.iter_mut().find(|(touched, _)| *touched == other);
        if let Some((_, met)) = touched
            && !is_along(&held, side)
            && !met.sides.iter().any(|&known| is_same_way(known, side))
        {
            met.sides.push(side);
            outlines.extend(around);
        }
    }
    held.extend(met.iter().flat_map(|(_, met)| &met.sides));
    for InLine {
        other,
        side,
        outlines: around,
    } in far
    {
        if is_along(&held, side) {
            continue;
        }
        outlines.extend(around);
        if let Some((_, met)) = met.iter_mut().find(|(known, _)| *known == other) {
            met.sides.push(side);
        } else {
            met.push((other, Met::new(name(other), false, vec![side])));
        }
    }
    (met.into_iter().map(|(_, met)| met).collect(), outlines)
}

/// Whether a direction, either way along it, is one of these.
fn is_along(ways: &[DVec3], side: DVec3) -> bool {
    let mut ways = ways.iter();
    ways.any(|&way| is_same_way(way, side) || is_same_way(-way, side))
}

/// Says that the point a body is held by is on one of the body with this name.
pub fn landing(held: Kind, on: Kind, name: &str) -> String {
    let on = on.name().to_lowercase();
    format!("{} on {on} of {name}", held.name())
}

/// One line for each thing there is to say.
pub fn describe(met: &[Met]) -> Vec<String> {
    let touching: Vec<_> = met.iter().filter(|met| met.is_touching).collect();
    let touched = match touching.as_slice() {
        [] => None,
        [one] => Some(one.name.clone()),
        [one, other] => Some(format!("{} and {}", one.name, other.name)),
        _ => Some(format!("{} objects", touching.len())),
    };
    let touched = touched.map(|names| format!("Touching {names}"));
    let in_line = met.iter().filter(|met| !met.sides.is_empty()).map(|met| {
        let sides = list(&names_of(&met.sides));
        // The only one that is touched has just been named.
        if met.is_touching && touching.len() == 1 {
            format!("{sides} in line")
        } else {
            format!("{sides} in line with {}", met.name)
        }
    });
    touched.into_iter().chain(in_line).collect()
}

fn names_of(sides: &[DVec3]) -> Vec<&'static str> {
    let mut names: Vec<_> = sides.iter().map(|&side| name_of(side)).collect();
    // The same order whichever was found first.
    names.sort_by_key(|(place, _)| *place);
    names.dedup();
    names.into_iter().map(|(_, name)| name).collect()
}

/// What to call a side that looks this way, and its place among the others.
fn name_of(side: DVec3) -> (u8, &'static str) {
    let named = [
        (-Axis::Y.direction(), "front"),
        (Axis::Y.direction(), "back"),
        (-Axis::X.direction(), "left"),
        (Axis::X.direction(), "right"),
        (Axis::Z.direction(), "top"),
        (-Axis::Z.direction(), "bottom"),
    ];
    let mut named = (0..).zip(named);
    let found = named.find(|(_, (way, _))| is_same_way(*way, side));
    found.map_or((u8::MAX, "slanted side"), |(place, (_, name))| {
        (place, name)
    })
}

/// Such as "Front, top and bottom".
fn list(names: &[&str]) -> String {
    let listed = match names {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    };
    let first = listed.chars().take(1).flat_map(char::to_uppercase);
    first.chain(listed.chars().skip(1)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport::floor_contact::FloorContact;
    use crate::viewport::joins;
    use crate::viewport::surroundings::Surroundings;
    use crate::viewport::test_scene::block;

    const X: DVec3 = DVec3::X;
    const Y: DVec3 = DVec3::Y;
    const Z: DVec3 = DVec3::Z;

    #[test]
    fn a_point_on_a_point_is_said_in_plain_words() {
        let said = landing(Kind::Corner, Kind::Corner, "box 2");
        assert_eq!(said, "Corner on corner of box 2");
        let said = landing(Kind::FaceMiddle, Kind::EdgeMiddle, "shape 1");
        assert_eq!(said, "Middle of face on middle of edge of shape 1");
    }

    #[test]
    fn a_body_that_is_touched_is_told_of_once_and_has_marks_of_its_own() {
        let [moving, beside, far] = [[30.0, 0.0], [0.0, 0.0], [200.0, 0.0]].map(|[x, y]| {
            let mesh = block([[x, y, 0.0], [30.0, 30.0, 20.0]]);
            let contact = FloorContact::of(&mesh).expect("not empty");
            (mesh, contact)
        });
        let body = (&moving.0, &moving.1);
        let others = [(4, (&beside.0, &beside.1)), (7, (&far.0, &far.1))];
        let joins = others.map(|(index, other)| (index, joins::between(body, other)));
        let all = Surroundings::new(body, DVec3::X * 30.0, others);
        let name = |index| format!("box {index}");
        let (met, outlines) = gather(&joins, all.in_line(&[X, Y]), name);
        let expected = ["Touching box 4", "Front, back, top and bottom in line"];
        assert_eq!(describe(&met), expected);
        assert!(outlines.is_empty(), "it has marks of its own");
        // Without the nearer one, the other is all that is left to be in line with.
        let all = Surroundings::new(body, DVec3::X * 30.0, others[1..].iter().copied());
        let (met, outlines) = gather(&joins[1..], all.in_line(&[X, Y]), name);
        assert_eq!(describe(&met), ["Front and back in line with box 7"]);
        assert_eq!(outlines.len(), 16);
    }

    fn met(name: &str, is_touching: bool, sides: &[DVec3]) -> Met {
        Met::new(name.into(), is_touching, sides.to_vec())
    }

    #[test]
    fn each_way_is_explained_once_and_by_what_is_touched_first() {
        let [moving, wall] = [
            [[30.0, 0.0, 0.0], [30.0, 30.0, 20.0]],
            [[0.0, -10.0, -10.0], [30.0, 60.0, 60.0]],
        ]
        .map(|solid| {
            let mesh = block(solid);
            let contact = FloorContact::of(&mesh).expect("not empty");
            (mesh, contact)
        });
        let joins = joins::between((&moving.0, &moving.1), (&wall.0, &wall.1));
        let line = |other, side| InLine {
            other,
            side,
            outlines: vec![[DVec3::ZERO, X]],
        };
        // A wall with a part that sticks out and is in line, and something further away.
        let in_line = vec![line(7, X), line(7, -Y), line(7, Z), line(4, Y), line(4, X)];
        let (met, outlines) = gather(&[(4, joins)], in_line, |index| format!("box {index}"));
        let expected = ["Touching box 4", "Back in line", "Top in line with box 7"];
        assert_eq!(describe(&met), expected);
        assert_eq!(outlines.len(), 2, "one for each of the sides told of");
    }

    #[test]
    fn what_was_met_is_told_in_plain_words() {
        for (all, expected) in [
            (vec![], &[][..]),
            (vec![met("box 2", true, &[])], &["Touching box 2"]),
            (
                vec![met("box 2", true, &[Z, -Z, -Y])],
                &["Touching box 2", "Front, top and bottom in line"],
            ),
            (
                vec![met("box 3", false, &[-X, Y])],
                &["Back and left in line with box 3"],
            ),
            (
                vec![met("box 2", true, &[X]), met("cylinder 1", false, &[Z])],
                &[
                    "Touching box 2",
                    "Right in line",
                    "Top in line with cylinder 1",
                ],
            ),
            (
                vec![met("box 2", true, &[X]), met("box 3", true, &[])],
                &["Touching box 2 and box 3", "Right in line with box 2"],
            ),
            (
                vec![
                    met("box 1", true, &[]),
                    met("box 2", true, &[]),
                    met("box 3", true, &[]),
                ],
                &["Touching 3 objects"],
            ),
        ] {
            assert_eq!(describe(&all), expected);
        }
    }

    #[test]
    fn sides_at_an_angle_are_only_told_of_once() {
        let slanted = DVec3::new(0.6, 0.8, 0.0);
        let sides = [slanted, slanted.cross(Z), Z];
        let expected = "Top and slanted side in line with box 1";
        assert_eq!(describe(&[met("box 1", false, &sides)]), [expected]);
    }
}
