//! Sorts the parts of the model by what they can be cut from.

use glam::DVec3;
use serde::{Deserialize, Serialize};

use super::is_same;
use super::kind::{Across, Kind};
use super::layout::{Pieces, Size};
use super::stock::{Cuts, LANE, whole};
use crate::kernel::protocol::BodyId;
use crate::viewport::axes::Axis;
use crate::viewport::finish::Material;

/// What is no wider than this many times its thickness, and at least that many times as long as it is
/// wide, comes from a length unless the user says otherwise.
const WIDEST_LENGTH: f64 = 6.0;
const SHORTEST_LENGTH: f64 = 3.0;

/// Where a part is in the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Whereabouts {
    pub body: BodyId,
    /// Which of the boards that the body was merged from, if it was.
    pub board: Option<usize>,
}

/// Something to cut in one piece.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub at: Whereabouts,
    pub name: String,
    /// Along its own axes, in millimetres.
    pub size: DVec3,
    /// Which of those it is round about, if it is.
    pub round_about: Option<Axis>,
    /// What it is made of and which of its own axes the grain goes along, unless that is mixed.
    pub made_of: Option<(Material, Axis)>,
}

/// Parts of the same size.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Each with its name.
    pub parts: Vec<(Whereabouts, String)>,
    /// Along the grain, or else the longest side.
    pub length: f64,
    pub width: f64,
    pub can_turn: bool,
    /// Whether the grain goes some way that it never does in what this is cut from: straight through
    /// a sheet, or across a length.
    pub is_against_grain: bool,
    /// The lengths that it comes from, or would if it did not come from a sheet.
    pub section: Kind,
}

/// Parts that can come from the same sheet or length.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub kind: Kind,
    /// The longest first.
    pub rows: Vec<Row>,
}

impl Row {
    /// Each different name once.
    pub fn names(&self) -> Vec<&str> {
        let mut names = Vec::new();
        for (_, name) in &self.parts {
            if !names.contains(&name.as_str()) {
                names.push(name.as_str());
            }
        }
        names
    }
}

impl Group {
    /// The same parts where it does not matter which way the grain goes.
    pub fn without_grain(self) -> Self {
        let mut freed = Self {
            rows: Vec::new(),
            ..self
        };
        for row in self.rows {
            let row = Row {
                is_against_grain: false,
                ..row
            };
            freed.add(if self.kind.is_length() {
                row
            } else {
                Row {
                    length: row.length.max(row.width),
                    width: row.length.min(row.width),
                    can_turn: true,
                    ..row
                }
            });
        }
        freed.sort();
        freed
    }

    fn sort(&mut self) {
        self.rows.sort_by(|a, b| {
            let by_length = b.length.total_cmp(&a.length);
            by_length.then(b.width.total_cmp(&a.width))
        });
    }

    fn add(&mut self, row: Row) {
        let is_alike = |own: &&mut Row| {
            is_same(own.length, row.length)
                && is_same(own.width, row.width)
                && (own.can_turn, own.is_against_grain) == (row.can_turn, row.is_against_grain)
                && own.section.is_like(&row.section)
        };
        match self.rows.iter_mut().find(is_alike) {
            Some(own) => own.parts.extend(row.parts),
            None => self.rows.push(row),
        }
    }

    /// What to lay out, with nothing of those that cannot be.
    pub fn pieces(&self) -> Vec<Pieces> {
        let is_length = self.kind.is_length();
        let pieces = self.rows.iter().map(|row| Pieces {
            size: Size::new(
                whole(row.length),
                if is_length { LANE } else { whole(row.width) },
            ),
            count: if row.is_against_grain {
                0
            } else {
                row.parts.len()
            },
            can_turn: row.can_turn,
        });
        pieces.collect()
    }
}

/// Sorts parts by material, then by thickness with the thickest first, and has those that are long
/// and narrow cut from lengths unless the user chose otherwise.
pub fn grouped(parts: &[Part], cuts: &Cuts) -> Vec<Group> {
    let sticks: Vec<_> = parts.iter().map(Stick::of).collect();
    let mut long: Vec<Kind> = Vec::new();
    for stick in sticks.iter().filter(|stick| stick.is_long()) {
        if !long.iter().any(|own| own.is_like(&stick.section)) {
            long.push(stick.section);
        }
    }
    let mut groups: Vec<Group> = Vec::new();
    for (part, stick) in parts.iter().zip(sticks) {
        let is_length = cuts.is_length(&stick.section).unwrap_or_else(|| {
            // A short one comes from the same length as the others.
            !stick.is_crosswise && long.iter().any(|own| own.is_like(&stick.section))
        });
        let (kind, row) = if is_length {
            (stick.section, stick.row(part))
        } else {
            sheet_row(part, stick.section)
        };
        if let Some(group) = groups.iter_mut().find(|group| group.kind.is_like(&kind)) {
            group.add(row);
        } else {
            groups.push(Group {
                kind,
                rows: vec![row],
            });
        }
    }
    let place = |kind: Kind| {
        let place = Material::all().position(|own| Some(own) == kind.material);
        place.unwrap_or(usize::MAX)
    };
    let width = |kind: Kind| match kind.across {
        None => f64::INFINITY,
        Some(Across::Flat(width)) => width,
        Some(Across::Round) => 0.0,
    };
    groups.sort_by(|Group { kind: a, .. }, Group { kind: b, .. }| {
        let by_material = place(*a).cmp(&place(*b));
        let by_thickness = by_material.then(b.thickness.total_cmp(&a.thickness));
        by_thickness.then(width(*b).total_cmp(&width(*a)))
    });
    groups.iter_mut().for_each(Group::sort);
    groups
}

/// Which way the grain of a part goes, if it has any.
fn grain_of(part: &Part) -> Option<Axis> {
    let made_of = part.made_of.filter(|(material, _)| material.has_grain());
    made_of.map(|(_, along)| along)
}

/// A part as something to cut from a length.
struct Stick {
    section: Kind,
    length: f64,
    /// Whether the grain goes across it.
    is_crosswise: bool,
}

impl Stick {
    fn of(part: &Part) -> Self {
        let grain = grain_of(part);
        let size = |axis: Axis| part.size[axis as usize];
        let longest = part.size.max_element();
        // Of sides that are as long as each other, the grain goes along the length.
        let along = part.round_about.unwrap_or_else(|| {
            let mut sides = Axis::ALL.into_iter();
            let is_longest = |axis: &Axis| is_same(size(*axis), longest);
            let grain = grain.filter(is_longest);
            grain.or_else(|| sides.find(is_longest)).unwrap_or(Axis::X)
        });
        let others = Axis::ALL.into_iter().filter(|axis| *axis != along);
        let others = others.map(size);
        let (thickness, width) = others.fold((f64::INFINITY, 0.0), |(least, most), own| {
            (own.min(least), own.max(most))
        });
        let across = match part.round_about {
            Some(_) => Across::Round,
            None => Across::Flat(width),
        };
        Self {
            section: Kind {
                material: part.made_of.map(|(material, _)| material),
                thickness,
                across: Some(across),
            },
            length: size(along),
            is_crosswise: grain.is_some_and(|grain| grain != along),
        }
    }

    fn width(&self) -> f64 {
        match self.section.across {
            Some(Across::Flat(width)) => width,
            Some(Across::Round) | None => self.section.thickness,
        }
    }

    fn is_long(&self) -> bool {
        !self.is_crosswise
            && self.width() <= WIDEST_LENGTH * self.section.thickness
            && self.length >= SHORTEST_LENGTH * self.width()
    }

    fn row(&self, part: &Part) -> Row {
        Row {
            parts: vec![(part.at, part.name.clone())],
            length: self.length,
            width: self.width(),
            can_turn: false,
            is_against_grain: self.is_crosswise,
            section: self.section,
        }
    }
}

/// The sheets that a part can come from, and a row for it alone.
fn sheet_row(part: &Part, section: Kind) -> (Kind, Row) {
    let grain = grain_of(part);
    let size = |axis: Axis| part.size[axis as usize];
    let thinnest = part.size.min_element();
    let is_thinnest = |axis: &Axis| is_same(size(*axis), thinnest);
    // Of a square timber, the side that the grain goes along is never the thickness.
    let across = Axis::ALL.into_iter().filter(is_thinnest);
    let across = across.min_by_key(|axis| Some(*axis) == grain);
    let across = across.unwrap_or(Axis::Z);
    let mut sides = Axis::ALL.into_iter().filter(|axis| *axis != across);
    let mut sides = [sides.next(), sides.next()].map(|axis| axis.unwrap_or(across));
    let is_end_grain = Some(across) == grain;
    let is_grained = grain.is_some() && !is_end_grain;
    let is_swapped = if is_grained {
        Some(sides[1]) == grain
    } else {
        size(sides[1]) > size(sides[0])
    };
    if is_swapped {
        sides.reverse();
    }
    let kind = Kind {
        thickness: size(across),
        ..section.as_sheet()
    };
    let row = Row {
        parts: vec![(part.at, part.name.clone())],
        length: size(sides[0]),
        width: size(sides[1]),
        can_turn: !is_grained,
        is_against_grain: is_end_grain,
        section,
    };
    (kind, row)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OAK: Option<(Material, Axis)> = Some((Material::Oak, Axis::X));

    fn part(body: u32, name: &str, size: [f64; 3], made_of: Option<(Material, Axis)>) -> Part {
        Part {
            at: Whereabouts {
                body: BodyId(body),
                board: None,
            },
            name: name.into(),
            size: size.into(),
            round_about: None,
            made_of,
        }
    }

    #[test]
    fn parts_are_sorted_by_what_they_are_cut_from() {
        let plain = Some((Material::Plain, Axis::X));
        let groups = grouped(
            &[
                part(0, "Back", [900.0, 6.0, 700.0], OAK),
                part(1, "Side", [700.0, 18.0, 300.0], OAK),
                part(2, "Shelf", [800.0, 280.0, 18.001], OAK),
                part(3, "Block", [40.0, 50.0, 18.0], plain),
                part(4, "Mix", [40.0, 50.0, 18.0], None),
            ],
            &Cuts::default(),
        );
        let found = groups
            .iter()
            .map(|group| (group.kind.material, group.kind.thickness));
        let found: Vec<_> = found.collect();
        let oak = Some(Material::Oak);
        let expected = [
            (Some(Material::Plain), 18.0),
            (oak, 18.0),
            (oak, 6.0),
            (None, 18.0),
        ];
        assert_eq!(found, expected);
        let names = groups[1].rows.iter().map(|row| row.names()[0]);
        assert_eq!(names.collect::<Vec<_>>(), ["Shelf", "Side"]);
    }

    #[test]
    fn parts_of_one_size_are_counted_together_whichever_way_they_stand() {
        let steel = |along| Some((Material::Steel, along));
        let [group] = &grouped(
            &[
                part(0, "Plate", [40.0, 3.0, 60.0], steel(Axis::X)),
                part(1, "Plate", [60.0, 40.0001, 3.0], steel(Axis::Y)),
                part(2, "Lid", [3.0, 60.0, 40.0], steel(Axis::X)),
            ],
            &Cuts::default(),
        )[..] else {
            panic!("one group");
        };
        let [row] = &group.rows[..] else {
            panic!("one row: {group:?}");
        };
        assert_eq!((row.length, row.width), (60.0, 40.0));
        assert_eq!(row.names(), ["Plate", "Lid"]);
        let bodies: Vec<_> = row.parts.iter().map(|(at, _)| at.body.0).collect();
        assert_eq!(bodies, [0, 1, 2]);
        assert!(group.pieces()[0].can_turn);
    }

    #[test]
    fn where_the_grain_does_not_matter_parts_of_one_size_are_alike_however_it_goes() {
        let pine = |along| Some((Material::Pine, along));
        let mut groups = grouped(
            &[
                part(0, "Along", [900.0, 300.0, 18.0], pine(Axis::X)),
                part(1, "Across", [900.0, 300.0, 18.0], pine(Axis::Y)),
                part(2, "Through", [900.0, 300.0, 18.0], pine(Axis::Z)),
                part(3, "Long", [1000.0, 200.0, 18.0], pine(Axis::X)),
            ],
            &Cuts::default(),
        );
        let group = groups.remove(0);
        assert_eq!((groups.len(), group.rows.len()), (0, 4));
        let freed = group.without_grain();
        let rows = freed.rows.iter();
        let rows: Vec<_> = rows
            .map(|row| (row.length, row.width, row.parts.len()))
            .collect();
        assert_eq!(rows, [(1000.0, 200.0, 1), (900.0, 300.0, 3)]);
        let mut pieces = freed.pieces().into_iter();
        assert!(pieces.all(|own| own.can_turn && own.count > 0));
    }

    /// Choices that keep a part of pine on a sheet, however it is seen.
    fn as_sheets(size: [f64; 3]) -> Cuts {
        let mut cuts = Cuts::default();
        for along in Axis::ALL {
            let part = part(0, "Part", size, Some((Material::Pine, along)));
            cuts.cut_from_lengths(Stick::of(&part).section, false);
        }
        cuts
    }

    #[test]
    fn long_and_narrow_parts_come_from_lengths() {
        let pine = Some((Material::Pine, Axis::X));
        let steel = Some((Material::Steel, Axis::X));
        let rod = |body, name, size, about| Part {
            round_about: Some(about),
            ..part(body, name, size, steel)
        };
        let groups = grouped(
            &[
                part(0, "Rail", [1400.0, 45.0, 95.0], pine),
                part(
                    1,
                    "Leg",
                    [95.01, 850.0, 45.0],
                    Some((Material::Pine, Axis::Y)),
                ),
                part(2, "Block", [100.0, 95.0, 45.0], pine), // from the same length
                part(3, "Shelf", [800.0, 280.0, 45.0], pine), // too wide
                part(
                    4,
                    "Across",
                    [700.0, 95.0, 45.0],
                    Some((Material::Pine, Axis::Y)),
                ),
                rod(5, "Rod", [20.0, 20.0, 400.0], Axis::Z),
                rod(6, "Disc", [400.0, 400.0, 20.0], Axis::Z),
            ],
            &Cuts::default(),
        );
        let found = groups.iter().map(|group| {
            let names = group.rows.iter().map(|row| (row.names()[0], row.length));
            (group.kind.across, names.collect::<Vec<_>>())
        });
        let expected = [
            (None, vec![("Shelf", 800.0), ("Across", 95.0)]),
            (
                Some(Across::Flat(95.0)),
                vec![("Rail", 1400.0), ("Leg", 850.0), ("Block", 100.0)],
            ),
            (None, vec![("Disc", 400.0)]),
            (Some(Across::Round), vec![("Rod", 400.0)]),
        ];
        assert_eq!(found.collect::<Vec<_>>(), expected);
    }

    #[test]
    fn everything_with_one_cross_section_goes_where_the_user_says() {
        let pine = |along| Some((Material::Pine, along));
        let parts = [
            part(0, "Rail", [1400.0, 45.0, 95.0], pine(Axis::X)),
            part(1, "Across", [700.0, 95.0, 45.0], pine(Axis::Y)),
            part(2, "Shelf", [800.0, 280.0, 45.0], pine(Axis::X)),
        ];
        let section = Stick::of(&parts[0]).section;
        let mut cuts = Cuts::default();
        cuts.cut_from_lengths(section, false);
        let [sheets] = &grouped(&parts, &cuts)[..] else {
            panic!("all on sheets");
        };
        assert_eq!((sheets.kind.across, sheets.rows.len()), (None, 3));
        // The way back is the same from there.
        assert!(sheets.rows.iter().any(|row| row.section.is_like(&section)));

        cuts.cut_from_lengths(section, true);
        let groups = grouped(&parts, &cuts);
        let lengths = groups.iter().find(|group| group.kind.is_length());
        let lengths = lengths.expect("lengths").clone();
        let rows: Vec<_> = lengths.rows.iter().map(|row| row.names()[0]).collect();
        assert_eq!(rows, ["Rail", "Across"]);
        let counts =
            |group: &Group| -> Vec<_> { group.pieces().iter().map(|own| own.count).collect() };
        assert_eq!(counts(&lengths), [1, 0], "the grain goes across that");
        assert_eq!(counts(&lengths.without_grain()), [1, 1]);
    }

    #[test]
    fn wood_goes_along_the_grain_even_where_that_is_the_short_side() {
        let row = |size, along| {
            let mut groups = grouped(
                &[part(0, "Part", size, Some((Material::Pine, along)))],
                &as_sheets(size),
            );
            let mut group = groups.remove(0);
            (group.kind.thickness, group.rows.remove(0))
        };
        let (_, short) = row([18.0, 300.0, 900.0], Axis::Y);
        assert_eq!((short.length, short.width), (300.0, 900.0));
        assert!(!short.can_turn);
        // A square leg has two sides that could be its thickness, or three as a cube.
        for size in [[40.0, 40.0, 700.0], [40.0, 700.0, 40.0], [40.0; 3]] {
            for along in Axis::ALL {
                let (thickness, leg) = row(size, along);
                assert_eq!(thickness, 40.0);
                assert_eq!(leg.length, size[along as usize]);
                assert!(!leg.is_against_grain && !leg.can_turn);
            }
        }
        let (thickness, end) = row([18.0, 300.0, 900.0], Axis::X);
        assert_eq!(
            (thickness, end.length, end.is_against_grain),
            (18.0, 900.0, true)
        );
        let group = &grouped(
            &[part(0, "Part", [18.0, 300.0, 900.0], OAK)],
            &Cuts::default(),
        )[0];
        assert_eq!(group.pieces()[0].count, 0, "it is not laid out at all");
    }
}
