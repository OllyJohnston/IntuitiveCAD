//! Works out where on a sheet there is room for a piece, among others that stay where they are.

use std::cmp::Reverse;

use super::layout::{Place, SLACK, Size, left_of};

/// Both along the sheet and across it, from where something starts to where it ends. A piece takes up
/// the cut after it as well.
#[derive(Clone, Copy, Debug)]
struct Span {
    start: [i64; 2],
    end: [i64; 2],
}

const SIDES: [usize; 2] = [0, 1];
/// With more pieces than this, it would take too long to compare every way to cut between them.
const MOST_COMPARED: usize = 100;

impl Span {
    fn of(Place { at, size }: Place, blade: i64) -> Self {
        let size = size.grown(blade);
        Self {
            start: [at.length, at.width],
            end: [at.length + size.length, at.width + size.width],
        }
    }

    fn place(self) -> Place {
        let [length, width] = SIDES.map(|side| self.end[side] - self.start[side]);
        let [along, across] = self.start;
        Place {
            at: Size::new(along, across),
            size: Size::new(length, width),
        }
    }

    fn overlaps(self, other: Self) -> bool {
        let is_apart = |side: usize| {
            self.end[side] <= other.start[side] || other.end[side] <= self.start[side]
        };
        !SIDES.into_iter().any(is_apart)
    }

    fn cut(self, side: usize, at: i64) -> [Self; 2] {
        let [mut before, mut after] = [self; 2];
        (before.end[side], after.start[side]) = (at, at);
        [before, after]
    }
}

/// Some room, and the pieces in it.
type Filled = (Span, Vec<Span>);

/// Whether a saw that only cuts straight across can get all of these pieces out of a sheet.
pub fn can_be_cut(sheet: Size, pieces: &[Place], blade: i64) -> bool {
    let is_on_it = |piece: &Place| {
        let end = Size::new(
            piece.at.length + piece.size.length,
            piece.at.width + piece.size.width,
        );
        piece.at.length >= 0 && piece.at.width >= 0 && end.fits_in(sheet.grown(SLACK))
    };
    if !pieces.iter().all(is_on_it) {
        return false;
    }
    let all: Vec<_> = pieces.iter().map(|own| Span::of(*own, blade)).collect();
    let mut uncut = vec![all];
    while let Some(mut pieces) = uncut.pop() {
        if pieces.len() < 2 {
            continue;
        }
        let gap = SIDES.into_iter().find_map(|side| {
            let gaps = gaps(&mut pieces, side);
            gaps.first().map(|(_, index)| *index)
        });
        let Some(index) = gap else {
            return false;
        };
        let after = pieces.split_off(index);
        uncut.extend([pieces, after]);
    }
    true
}

/// What is left of a sheet once pieces that can all be cut out of it are, the largest first.
pub fn left_over(sheet: Size, pieces: &[Place], blade: i64) -> Vec<Place> {
    let whole = Place {
        at: Size::default(),
        size: sheet,
    };
    let pieces: Vec<_> = pieces.iter().map(|own| Span::of(*own, blade)).collect();
    let mut left = Vec::new();
    let mut uncut = vec![(Span::of(whole, blade), pieces)];
    while let Some((room, pieces)) = uncut.pop() {
        if pieces.is_empty() {
            left.push(room);
        } else if let Some(halves) = best_cut(room, pieces) {
            uncut.extend(halves);
        }
    }
    let left = left.into_iter();
    let left = left.filter_map(|own| left_of(sheet, blade, own.place()));
    let mut left: Vec<_> = left.collect();
    left.sort_by_key(|own| (Reverse(own.size.area()), own.at.length, own.at.width));
    left
}

/// Sorts the pieces from one end to the other, and finds where a cut can go between them: right after
/// some of them, and before the one with this index.
fn gaps(pieces: &mut [Span], side: usize) -> Vec<(i64, usize)> {
    pieces.sort_by_key(|own| own.start[side]);
    let mut gaps = Vec::new();
    let mut end = i64::MIN;
    for (index, own) in pieces.iter().enumerate() {
        if index > 0 && own.start[side] >= end {
            gaps.push((end, index));
        }
        end = end.max(own.end[side]);
    }
    gaps
}

/// Cuts some room in two so that the largest places are left in one piece, as far as that shows one
/// cut ahead. There is nothing to return once it only holds a piece as large as itself.
fn best_cut(room: Span, mut pieces: Vec<Span>) -> Option<[Filled; 2]> {
    let mut best: Option<(i128, [Filled; 2])> = None;
    for side in SIDES {
        let mut cuts = gaps(&mut pieces, side);
        let (start, end) = reach(&pieces, side);
        cuts.extend((end < room.end[side]).then_some((end, pieces.len())));
        cuts.extend((start > room.start[side]).then_some((start, 0)));
        for (at, index) in cuts {
            let [first, second] = room.cut(side, at);
            let (before, after) = pieces.split_at(index);
            let worth = worth(first, before) + worth(second, after);
            if best.as_ref().is_none_or(|(most, _)| worth > *most) {
                let halves = [(first, before.to_vec()), (second, after.to_vec())];
                best = Some((worth, halves));
            }
            if pieces.len() > MOST_COMPARED {
                break;
            }
        }
    }
    best.map(|(_, halves)| halves)
}

/// From where the first of some pieces starts to where the last one ends.
fn reach(pieces: &[Span], side: usize) -> (i64, i64) {
    let start = pieces.iter().map(|own| own.start[side]).min();
    let end = pieces.iter().map(|own| own.end[side]).max();
    (start.unwrap_or_default(), end.unwrap_or_default())
}

/// How good some room is to have, going by the largest strip to one side of every piece. One large
/// place is worth more than two half as large.
fn worth(room: Span, pieces: &[Span]) -> i128 {
    let square = |own: Span| own.place().size.area().pow(2);
    if pieces.is_empty() {
        return square(room);
    }
    let strips = SIDES.into_iter().flat_map(|side| {
        let (start, end) = reach(pieces, side);
        // A piece may reach over the edge a little.
        let end = end.min(room.end[side]);
        [room.cut(side, start)[0], room.cut(side, end)[1]]
    });
    strips.map(square).max().unwrap_or(0)
}

/// The place closest to `wish` where a piece fits in with the others: up against them or the edges of
/// the sheet, and so that everything can still be cut out.
pub fn nearest_spot(
    sheet: Size,
    pieces: &[Place],
    size: Size,
    wish: Size,
    blade: i64,
) -> Option<Place> {
    let spans: Vec<_> = pieces.iter().map(|own| Span::of(*own, blade)).collect();
    let starts = SIDES.map(|side| {
        let beside = spans
            .iter()
            .flat_map(|own| [own.start[side], own.end[side]]);
        let mut starts: Vec<_> = beside.chain([0]).collect();
        starts.sort_unstable();
        starts.dedup();
        starts
    });
    let [along, across] = &starts;
    let spots = along.iter().flat_map(|&length| {
        across.iter().map(move |&width| Place {
            at: Size::new(length, width),
            size,
        })
    });
    let is_free = |spot: &Place| {
        let own = Span::of(*spot, blade);
        !spans.iter().any(|other| own.overlaps(*other))
    };
    let mut spots: Vec<_> = spots.filter(is_free).collect();
    spots.sort_by_key(|Place { at, .. }| {
        let [length, width] = [at.length - wish.length, at.width - wish.width].map(i128::from);
        length * length + width * width
    });
    let mut all = pieces.to_vec();
    spots.into_iter().find(|spot| {
        all.push(*spot);
        let is_possible = can_be_cut(sheet, &all, blade);
        all.pop();
        is_possible
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn mm(length: i64, width: i64) -> Size {
        Size::new(length * 1000, width * 1000)
    }

    const SHEET: Size = mm(1000, 600);
    const BLADE: i64 = 3000;

    fn place(along: i64, across: i64, length: i64, width: i64) -> Place {
        Place {
            at: mm(along, across),
            size: mm(length, width),
        }
    }

    #[test]
    fn what_is_left_is_cut_off_in_the_largest_pieces() {
        let whole = left_over(SHEET, &[], BLADE);
        assert_eq!(whole, [place(0, 0, 1000, 600)]);
        let pieces = [place(0, 0, 400, 200), place(403, 0, 300, 200)];
        assert_eq!(
            left_over(SHEET, &pieces, BLADE),
            [place(0, 203, 1000, 397), place(706, 0, 294, 200)]
        );
        // Taking the first away leaves room there.
        assert_eq!(
            left_over(SHEET, &pieces[1..], BLADE),
            [
                place(0, 203, 1000, 397),
                place(0, 0, 400, 200),
                place(706, 0, 294, 200),
            ]
        );
        let full = left_over(SHEET, &[place(0, 0, 1000, 600)], BLADE);
        assert_eq!(full, []);
    }

    #[test]
    fn a_narrow_strip_does_not_spoil_the_large_ones() {
        // A bookcase with one of its shelves moved elsewhere.
        let pieces = [
            place(0, 0, 1800, 300),
            place(0, 303, 1800, 300),
            place(0, 606, 800, 280),
            place(803, 606, 800, 280),
            place(1606, 606, 764, 280),
            place(0, 889, 764, 280),
            place(0, 1172, 764, 280),
        ];
        assert_eq!(
            left_over(mm(2500, 1800), &pieces, BLADE),
            [
                place(767, 889, 1733, 911),
                place(1803, 0, 697, 603),
                place(0, 1455, 764, 345),
                place(2373, 606, 127, 280),
            ]
        );
    }

    #[test]
    fn a_saw_cannot_go_round_corners() {
        // Four around a fifth, like the sails of a windmill.
        let sails = [
            place(0, 0, 400, 200),
            place(403, 0, 200, 400),
            place(203, 403, 400, 197),
            place(0, 203, 200, 397),
        ];
        assert!(!can_be_cut(SHEET, &sails, BLADE));
        assert!(can_be_cut(SHEET, &sails[1..], BLADE));
        for (second, is_possible) in [
            (place(403, 0, 100, 100), true),
            (place(402, 0, 100, 100), false), // the blade needs more
            (place(200, 100, 100, 100), false),
            (place(903, 0, 100, 100), false), // off the sheet
        ] {
            let pieces = [place(0, 0, 400, 200), second];
            let found = can_be_cut(SHEET, &pieces, BLADE);
            assert_eq!(found, is_possible, "{second:?}");
        }
    }

    #[test]
    fn a_piece_goes_to_the_nearest_place_with_room() {
        let pieces = [place(0, 0, 400, 200), place(0, 203, 300, 200)];
        for (wish, expected) in [
            (mm(-50, 10), Some(place(0, 406, 250, 150))),
            (mm(330, 220), Some(place(303, 203, 250, 150))),
            (mm(900, 0), Some(place(403, 0, 250, 150))),
        ] {
            let found = nearest_spot(SHEET, &pieces, mm(250, 150), wish, BLADE);
            assert_eq!(found, expected, "{wish:?}");
        }
        let too_large = nearest_spot(SHEET, &pieces, mm(700, 400), mm(0, 0), BLADE);
        assert_eq!(too_large, None);
        let anywhere = nearest_spot(SHEET, &[], SHEET, mm(300, 300), BLADE);
        assert_eq!(anywhere, Some(place(0, 0, 1000, 600)));
    }
}
