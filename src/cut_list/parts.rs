//! Sorts the parts of the model by what they can be cut from.

use glam::DVec3;

use super::layout::{Pieces, Size};
use super::stock::{TOLERANCE, whole};
use crate::kernel::protocol::BodyId;
use crate::viewport::axes::Axis;
use crate::viewport::finish::Material;

/// Where a part is in the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
    /// Whether the grain goes straight through, which that of no sheet does.
    pub is_end_grain: bool,
}

/// Parts that can come from the same sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub material: Option<Material>,
    pub thickness: f64,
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
            freed.add(Row {
                length: row.length.max(row.width),
                width: row.length.min(row.width),
                can_turn: true,
                is_end_grain: false,
                ..row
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

    /// What to lay out, with nothing of those that cannot be.
    pub fn pieces(&self) -> Vec<Pieces> {
        let pieces = self.rows.iter().map(|row| Pieces {
            size: Size::new(whole(row.length), whole(row.width)),
            count: if row.is_end_grain { 0 } else { row.parts.len() },
            can_turn: row.can_turn,
        });
        pieces.collect()
    }
}

fn is_same(one: f64, other: f64) -> bool {
    (one - other).abs() < TOLERANCE
}

/// Sorts parts by material, then by thickness with the thickest first.
pub fn grouped(parts: impl IntoIterator<Item = Part>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for part in parts {
        let material = part.made_of.map(|(material, _)| material);
        let (thickness, row) = row_of(part);
        let is_here =
            |group: &&mut Group| group.material == material && is_same(group.thickness, thickness);
        if let Some(group) = groups.iter_mut().find(is_here) {
            group.add(row);
        } else {
            groups.push(Group {
                material,
                thickness,
                rows: vec![row],
            });
        }
    }
    let place = |material: Option<Material>| {
        let place = Material::all().position(|own| Some(own) == material);
        place.unwrap_or(usize::MAX)
    };
    groups.sort_by(|a, b| {
        let by_material = place(a.material).cmp(&place(b.material));
        by_material.then(b.thickness.total_cmp(&a.thickness))
    });
    groups.iter_mut().for_each(Group::sort);
    groups
}

impl Group {
    fn add(&mut self, row: Row) {
        let is_alike = |own: &&mut Row| {
            is_same(own.length, row.length)
                && is_same(own.width, row.width)
                && (own.can_turn, own.is_end_grain) == (row.can_turn, row.is_end_grain)
        };
        match self.rows.iter_mut().find(is_alike) {
            Some(own) => own.parts.extend(row.parts),
            None => self.rows.push(row),
        }
    }
}

/// How thick a part is, and a row for it alone.
fn row_of(part: Part) -> (f64, Row) {
    let grain = part.made_of.filter(|(material, _)| material.has_grain());
    let grain = grain.map(|(_, along)| along);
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
    let row = Row {
        parts: vec![(part.at, part.name)],
        length: size(sides[0]),
        width: size(sides[1]),
        can_turn: !is_grained,
        is_end_grain,
    };
    (size(across), row)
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
            made_of,
        }
    }

    #[test]
    fn parts_are_sorted_by_what_they_are_cut_from() {
        let plain = Some((Material::Plain, Axis::X));
        let groups = grouped([
            part(0, "Back", [900.0, 6.0, 700.0], OAK),
            part(1, "Side", [700.0, 18.0, 300.0], OAK),
            part(2, "Shelf", [800.0, 280.0, 18.001], OAK),
            part(3, "Block", [40.0, 50.0, 18.0], plain),
            part(4, "Mix", [40.0, 50.0, 18.0], None),
        ]);
        let found = groups.iter().map(|group| (group.material, group.thickness));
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
        let [group] = &grouped([
            part(0, "Plate", [40.0, 3.0, 60.0], steel(Axis::X)),
            part(1, "Plate", [60.0, 40.0001, 3.0], steel(Axis::Y)),
            part(2, "Lid", [3.0, 60.0, 40.0], steel(Axis::X)),
        ])[..] else {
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
        let mut groups = grouped([
            part(0, "Along", [900.0, 300.0, 18.0], pine(Axis::X)),
            part(1, "Across", [900.0, 300.0, 18.0], pine(Axis::Y)),
            part(2, "Through", [900.0, 300.0, 18.0], pine(Axis::Z)),
            part(3, "Long", [1000.0, 200.0, 18.0], pine(Axis::X)),
        ]);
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

    #[test]
    fn wood_goes_along_the_grain_even_where_that_is_the_short_side() {
        let row = |size, along| {
            let mut groups = grouped([part(0, "Part", size, Some((Material::Pine, along)))]);
            let mut group = groups.remove(0);
            (group.thickness, group.rows.remove(0))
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
                assert!(!leg.is_end_grain && !leg.can_turn);
            }
        }
        let (thickness, end) = row([18.0, 300.0, 900.0], Axis::X);
        assert_eq!(
            (thickness, end.length, end.is_end_grain),
            (18.0, 900.0, true)
        );
        let group = &grouped([part(0, "Part", [18.0, 300.0, 900.0], OAK)])[0];
        assert_eq!(group.pieces()[0].count, 0, "it is not laid out at all");
    }
}
