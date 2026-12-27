//! Keeps to where the user put parts, for as long as they fit there.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::layout::{self, Layout, Pieces, Place, Sheet, Size, Stock};
use super::parts::{Group, Whereabouts};
use super::placing::{can_be_cut, left_over, nearest_spot};

/// Where a part was put.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Put {
    pub part: Whereabouts,
    pub place: Place,
    /// Whether the user put it there, rather than it being there already when another was moved.
    pub is_moved: bool,
}

/// A sheet or a length, whether it is in stock or not.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Filled {
    pub size: Size,
    pub parts: Vec<Put>,
}

/// Where everything of one kind was when the user last moved a part.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Arrangement {
    pub sheets: Vec<Filled>,
}

/// A layout that knows which part each of its pieces is.
#[derive(Clone, Debug, PartialEq)]
pub struct Assigned {
    pub layout: Layout,
    /// For each piece of each sheet, which one of its row it is.
    pub parts: Vec<Vec<usize>>,
    /// Those that are where the user put them.
    pub moved: Vec<Whereabouts>,
}

impl Assigned {
    /// Takes the parts of each row in turn.
    pub fn in_turn(layout: Layout) -> Self {
        let mut taken: HashMap<usize, usize> = HashMap::new();
        let mut next = |row: usize| {
            let next = taken.entry(row).or_default();
            *next += 1;
            *next - 1
        };
        let sheets = layout.sheets.iter();
        let parts = sheets.map(|sheet| sheet.pieces.iter().map(|(row, _)| next(*row)).collect());
        Self {
            parts: parts.collect(),
            layout,
            moved: Vec::new(),
        }
    }
}

/// A sheet while parts are being put on it.
struct Open {
    size: Size,
    trim: Size,
    is_bought: bool,
    /// Which row each comes from, which one of that it is, and where it goes.
    pieces: Vec<(usize, usize, Place)>,
}

impl Open {
    fn room(&self) -> Size {
        self.size.trimmed(self.trim)
    }

    fn places(&self) -> Vec<Place> {
        self.pieces.iter().map(|(.., place)| *place).collect()
    }
}

impl Arrangement {
    /// Whether it is one that could have come about here, for those from a file.
    pub fn is_usable(&self) -> bool {
        let is_sound = |size: Size| {
            let sides = [size.length, size.width];
            sides
                .iter()
                .all(|side| (1..=layout::LONGEST).contains(side))
        };
        let is_on_sheet = |put: &Put| {
            let at = [put.place.at.length, put.place.at.width];
            is_sound(put.place.size) && at.iter().all(|at| (0..=layout::LONGEST).contains(at))
        };
        let mut sheets = self.sheets.iter();
        sheets.all(|sheet| is_sound(sheet.size) && sheet.parts.iter().all(is_on_sheet))
    }

    /// Leaves every part where it was if it still fits there, and finds room for the others: first on
    /// the same sheets, and then on as few more as possible. That last step may take long, so without
    /// `is_patient` nothing is returned if it is needed.
    pub fn keep_to(&self, group: &Group, stock: &Stock, is_patient: bool) -> Option<Assigned> {
        let pieces = group.pieces();
        let rows = group.rows.iter().enumerate();
        let mut loose: HashMap<Whereabouts, (usize, usize)> = rows
            .filter(|(row, _)| pieces[*row].count > 0)
            .flat_map(|(row, own)| {
                let parts = own.parts.iter().enumerate();
                parts.map(move |(index, (part, _))| (*part, (row, index)))
            })
            .collect();
        let mut stock = stock.clone();
        let mut moved = Vec::new();
        let mut open: Vec<Open> = Vec::new();
        for sheet in &self.sheets {
            let trim = stock.trim_of(sheet.size);
            let room = sheet.size.trimmed(trim);
            let kept = still_fitting((sheet, room), &pieces, &loose, stock.blade);
            if kept.is_empty() {
                continue;
            }
            let Some(is_bought) = stock.take(sheet.size) else {
                continue;
            };
            let mut own = Open {
                size: sheet.size,
                trim,
                is_bought,
                pieces: Vec::new(),
            };
            for put in kept {
                // A file could name the same part twice.
                if let Some((row, index)) = loose.remove(&put.part) {
                    own.pieces.push((row, index, put.place));
                    moved.extend(put.is_moved.then_some(put.part));
                }
            }
            if !own.pieces.is_empty() {
                open.push(own);
            }
        }
        let mut loose: Vec<_> = loose.into_values().collect();
        loose.sort_unstable();
        loose.retain(|&(row, index)| {
            let place = open.iter().enumerate().find_map(|(sheet, own)| {
                let mut sizes = pieces[row].ways().into_iter();
                let corner = Size::default();
                let (room, places) = (own.room(), own.places());
                let spot =
                    sizes.find_map(|size| nearest_spot(room, &places, size, corner, stock.blade));
                Some((sheet, spot?))
            });
            if let Some((sheet, place)) = place {
                open[sheet].pieces.push((row, index, place));
            }
            place.is_none()
        });
        let mut rest = Assigned::in_turn(Layout::default());
        if !loose.is_empty() {
            if !is_patient {
                return None;
            }
            let mut wanted = pieces;
            wanted.iter_mut().for_each(|own| own.count = 0);
            for (row, _) in &loose {
                wanted[*row].count += 1;
            }
            rest = Assigned::in_turn(layout::lay_out(&stock, &wanted));
            for (sheet, parts) in rest.layout.sheets.iter().zip(&mut rest.parts) {
                for ((row, _), part) in sheet.pieces.iter().zip(parts) {
                    let mut own = loose.iter().filter(|(own, _)| own == row);
                    *part = own.nth(*part).map_or(0, |(_, index)| *index);
                }
            }
        }
        let mut parts = Vec::new();
        let mut sheets = Vec::new();
        for own in open {
            parts.push(own.pieces.iter().map(|(_, index, _)| *index).collect());
            sheets.push(Sheet {
                size: own.size,
                trim: own.trim,
                is_bought: own.is_bought,
                left_over: left_over(own.room(), &own.places(), stock.blade),
                pieces: own
                    .pieces
                    .into_iter()
                    .map(|(row, _, place)| (row, place))
                    .collect(),
            });
        }
        sheets.append(&mut rest.layout.sheets);
        parts.append(&mut rest.parts);
        Some(Assigned {
            layout: Layout {
                sheets,
                left_out: rest.layout.left_out,
            },
            parts,
            moved,
        })
    }
}

/// The parts of a sheet with this much room that can stay where they are, going by those that the user put there first.
fn still_fitting<'a>(
    (sheet, room): (&'a Filled, Size),
    pieces: &[Pieces],
    loose: &HashMap<Whereabouts, (usize, usize)>,
    blade: i64,
) -> Vec<&'a Put> {
    let is_as_it_was = |put: &&Put| {
        let row = loose.get(&put.part).map(|(row, _)| pieces[*row]);
        row.is_some_and(|own| own.ways().contains(&put.place.size))
    };
    let same: Vec<_> = sheet.parts.iter().filter(is_as_it_was).collect();
    let places: Vec<_> = same.iter().map(|put| put.place).collect();
    if can_be_cut(room, &places, blade) {
        return same;
    }
    let (first, second): (Vec<&Put>, Vec<&Put>) = same.into_iter().partition(|put| put.is_moved);
    let mut kept = Vec::new();
    let mut places = Vec::new();
    for put in first.into_iter().chain(second) {
        places.push(put.place);
        if can_be_cut(room, &places, blade) {
            kept.push(put);
        } else {
            places.pop();
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::super::kind::Kind;
    use super::super::layout::Pile;
    use super::super::parts::Row;
    use super::*;
    use crate::kernel::protocol::BodyId;

    const KIND: Kind = Kind {
        material: None,
        thickness: 18.0,
        across: None,
    };

    const fn mm(length: i64, width: i64) -> Size {
        Size::new(length * 1000, width * 1000)
    }

    fn part(body: u32) -> Whereabouts {
        Whereabouts {
            body: BodyId(body),
            board: None,
        }
    }

    /// Parts of one size for each row.
    fn group(rows: &[([f64; 2], &[u32])]) -> Group {
        let rows = rows.iter().map(|([length, width], bodies)| Row {
            parts: bodies
                .iter()
                .map(|body| (part(*body), String::new()))
                .collect(),
            length: *length,
            width: *width,
            can_turn: false,
            is_against_grain: false,
            section: KIND,
        });
        Group {
            kind: KIND,
            rows: rows.collect(),
        }
    }

    fn stock(counts: &[Option<usize>]) -> Stock {
        let piles = counts.iter().map(|&count| Pile {
            size: mm(1000, 600),
            trim: Size::default(),
            count,
        });
        Stock {
            piles: piles.collect(),
            blade: 3000,
        }
    }

    fn put(body: u32, at: Size, is_moved: bool) -> Put {
        Put {
            part: part(body),
            place: Place {
                at,
                size: mm(400, 200),
            },
            is_moved,
        }
    }

    /// Two on one sheet, and one that the user moved to another.
    fn arrangement() -> Arrangement {
        let on = |parts: &[Put]| Filled {
            size: mm(1000, 600),
            parts: parts.to_vec(),
        };
        Arrangement {
            sheets: vec![
                on(&[put(1, mm(0, 0), false), put(3, mm(0, 203), false)]),
                on(&[put(2, mm(403, 0), true)]),
            ],
        }
    }

    /// Which bodies are on each sheet, and where.
    fn found(group: &Group, assigned: &Assigned) -> Vec<Vec<(u32, Size)>> {
        let sheets = assigned.layout.sheets.iter().zip(&assigned.parts);
        let sheets = sheets.map(|(sheet, parts)| {
            let parts = sheet.pieces.iter().zip(parts);
            let parts = parts
                .map(|((row, place), index)| (group.rows[*row].parts[*index].0.body.0, place.at));
            parts.collect()
        });
        sheets.collect()
    }

    #[test]
    fn parts_stay_where_they_were_put_whatever_there_is_in_stock() {
        let group = group(&[([400.0, 200.0], &[1, 2, 3])]);
        let as_put = [vec![(1, mm(0, 0)), (3, mm(0, 203))], vec![(2, mm(403, 0))]];
        for (counts, bought) in [
            (&[Some(2)][..], [false, false]),
            (&[Some(1), None], [false, true]),
            (&[None], [true, true]),
        ] {
            let kept = arrangement().keep_to(&group, &stock(counts), false);
            let kept = kept.expect("everything has a place");
            assert_eq!(found(&group, &kept), as_put);
            assert_eq!(kept.moved, [part(2)]);
            assert_eq!(kept.layout.left_out, []);
            let sheets = kept.layout.sheets.iter().map(|own| own.is_bought);
            assert_eq!(sheets.collect::<Vec<_>>(), bought);
        }
        // Without the second sheet, the user gets as much of it as there is.
        let kept = arrangement().keep_to(&group, &stock(&[Some(1)]), false);
        let kept = kept.expect("there is room on the first");
        assert_eq!(kept.layout.sheets.len(), 1);
        assert_eq!(kept.layout.sheets[0].pieces.len(), 3);
        assert_eq!(kept.moved, []);
    }

    #[test]
    fn a_part_that_changes_finds_another_place_and_the_others_stay() {
        // The third is larger now, the first is gone, and there is a new one.
        let group = group(&[([900.0, 500.0], &[3]), ([400.0, 200.0], &[2, 4])]);
        let stock = stock(&[None]);
        assert_eq!(arrangement().keep_to(&group, &stock, false), None);
        let kept = arrangement().keep_to(&group, &stock, true);
        let kept = kept.expect("as long as it takes");
        assert_eq!(
            found(&group, &kept),
            [vec![(2, mm(403, 0)), (4, mm(0, 0))], vec![(3, mm(0, 0))]]
        );
        assert_eq!(kept.moved, [part(2)]);
    }

    #[test]
    fn a_part_that_the_user_moved_is_the_last_to_give_way() {
        let group = group(&[([400.0, 200.0], &[1, 2])]);
        let both = Filled {
            size: mm(1000, 600),
            parts: vec![put(1, mm(0, 0), false), put(2, mm(403, 0), true)],
        };
        let arrangement = Arrangement { sheets: vec![both] };
        // A wider blade no longer goes between them.
        let mut stock = stock(&[None]);
        stock.blade = 5000;
        let kept = arrangement.keep_to(&group, &stock, false).expect("room");
        assert_eq!(kept.moved, [part(2)]);
        assert_eq!(found(&group, &kept)[0][0], (2, mm(403, 0)));
        assert_eq!(kept.layout.sheets[0].pieces.len(), 2);
    }

    #[test]
    fn parts_stay_when_the_edges_are_trimmed_for_as_long_as_there_is_room() {
        let group = group(&[([400.0, 200.0], &[1, 2, 3])]);
        // The one that the user moved reaches to 803 mm, so that with 100 mm off there is no room.
        for (trim, moved) in [(10, &[part(2)][..]), (98, &[part(2)]), (100, &[])] {
            let mut stock = stock(&[None]);
            stock.piles[0].trim = mm(trim, trim);
            let kept = arrangement().keep_to(&group, &stock, true).expect("room");
            assert_eq!(kept.moved, moved, "{trim}");
            assert_eq!(found(&group, &kept)[0][0], (1, mm(0, 0)));
            let mut sheets = kept.layout.sheets.iter();
            assert!(sheets.all(|own| own.trim == mm(trim, trim)));
            assert_eq!(kept.layout.left_out, []);
        }
    }
}
