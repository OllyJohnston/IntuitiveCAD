//! Works out how to cut pieces from sheets with a saw that only cuts straight across. A length is
//! laid out as a narrow sheet.
//!
//! Lengths are whole thousandths of a millimetre, so that sums of them are exact.

use std::cmp::Reverse;
use std::iter;

use serde::{Deserialize, Serialize};

/// How far over the edge of a sheet pieces may reach in all, as shapes are only known that well.
pub(super) const SLACK: i64 = 50;
/// Longer than anything can be.
pub(super) const LONGEST: i64 = 1_000_000_000;
/// What is left over counts as dust when it is narrower than this.
const DUST: i64 = 1000;
/// How many pieces are put in place in all while trying further orders.
const EFFORT: usize = 40_000;
const MOST_SHUFFLES: usize = 400;
/// More, as only this finds the best of several sizes to buy.
const MOST_SINGLE_SHUFFLES: usize = 2000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Size {
    /// Along the sheet, as the grain runs.
    pub length: i64,
    pub width: i64,
}

impl Size {
    pub const fn new(length: i64, width: i64) -> Self {
        Self { length, width }
    }

    pub fn area(self) -> i128 {
        i128::from(self.length) * i128::from(self.width)
    }

    fn turned(self) -> Self {
        Self::new(self.width, self.length)
    }

    pub(super) fn fits_in(self, other: Self) -> bool {
        self.length <= other.length && self.width <= other.width
    }

    pub(super) fn grown(self, by: i64) -> Self {
        Self::new(self.length + by, self.width + by)
    }

    /// What is left once `trim` is cut off both ends and both sides. That is next to nothing rather
    /// than nothing at all if there is too much to cut off.
    pub fn trimmed(self, trim: Self) -> Self {
        let left = |side: i64, trim: i64| (side - 2 * trim).max(1);
        Self::new(left(self.length, trim.length), left(self.width, trim.width))
    }
}

/// Pieces of one size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pieces {
    pub size: Size,
    pub count: usize,
    /// Whether they may lie across the sheet as well.
    pub can_turn: bool,
}

impl Pieces {
    /// The size as it may lie on a sheet, one way or both.
    pub fn ways(&self) -> Vec<Size> {
        let turned = self.can_turn.then_some(self.size.turned());
        iter::once(self.size).chain(turned).collect()
    }
}

/// Sheets of one size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pile {
    pub size: Size,
    /// What to cut off each end and each side before anything else.
    pub trim: Size,
    /// `None` for ones to buy, as many as it takes.
    pub count: Option<usize>,
}

impl Pile {
    /// How much of a sheet there is to cut from.
    fn room(&self) -> Size {
        self.size.trimmed(self.trim)
    }
}

/// All that there is to cut from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stock {
    pub piles: Vec<Pile>,
    /// What each cut turns into dust.
    pub blade: i64,
}

impl Stock {
    /// Takes one sheet of a size, from those in stock if it can. Returns whether it is to be bought,
    /// or nothing if there is none to be had.
    pub fn take(&mut self, size: Size) -> Option<bool> {
        let mut piles = self.piles.iter_mut().filter(|pile| pile.size == size);
        if let Some(count) = piles.find_map(|pile| pile.count.as_mut().filter(|count| **count > 0))
        {
            *count -= 1;
            return Some(false);
        }
        let mut piles = self.piles.iter();
        let is_bought = piles.any(|pile| pile.size == size && pile.count.is_none());
        is_bought.then_some(true)
    }

    /// What to cut off a sheet of this size.
    pub fn trim_of(&self, size: Size) -> Size {
        let mut piles = self.piles.iter();
        let pile = piles.find(|pile| pile.size == size);
        pile.map_or_else(Size::default, |pile| pile.trim)
    }

    fn is_bought(&self, pile: usize) -> bool {
        self.piles[pile].count.is_none()
    }

    /// Whether the sheets of a pile are worth saving, rather than offcuts to use up: those at least
    /// half as large as the largest there is.
    fn is_large(&self, pile: usize) -> bool {
        let areas = self.piles.iter().map(|pile| pile.size.area());
        2 * self.piles[pile].size.area() >= areas.max().unwrap_or(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub at: Size,
    pub size: Size,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sheet {
    /// Before anything is trimmed off.
    pub size: Size,
    pub trim: Size,
    pub is_bought: bool,
    /// Each with which of the sizes it is, and where in the room that trimming leaves.
    pub pieces: Vec<(usize, Place)>,
    /// The largest first.
    pub left_over: Vec<Place>,
}

impl Sheet {
    /// How much of it there is to cut from.
    pub fn room(&self) -> Size {
        self.size.trimmed(self.trim)
    }

    /// How much of the sheet ends up in pieces, from 0 to 1.
    pub fn used(&self) -> f64 {
        let used: i128 = self.pieces.iter().map(|(_, own)| own.size.area()).sum();
        used as f64 / self.size.area() as f64
    }
}

/// Why pieces are not on any sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    TooLong,
    TooWide,
    /// They would fit if the grain did not matter.
    AgainstGrain,
    /// All the sheets are full.
    NoRoom,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub sheets: Vec<Sheet>,
    /// Which size, and how many of it.
    pub left_out: Vec<(usize, usize, Reason)>,
}

/// Lays out as many of the pieces as there is room for, buying as little as it can find a way to,
/// cutting into as few large sheets as it can, and using up offcuts first. The same pieces always
/// end up in the same places.
pub fn lay_out(stock: &Stock, pieces: &[Pieces]) -> Layout {
    let mut left_out = Vec::new();
    let mut wanted = Vec::new();
    for (index, own) in pieces.iter().enumerate().filter(|(_, own)| own.count > 0) {
        match objection(stock, *own) {
            Some(reason) => left_out.push((index, own.count, reason)),
            None => wanted.push(index),
        }
    }
    // Turning pieces gives more to try but no certainty of finding better, so it has to be better.
    let straight: Vec<_> = pieces
        .iter()
        .map(|own| Pieces {
            can_turn: false,
            ..*own
        })
        .collect();
    let (score, mut best) = best_of(stock, &straight, wanted.clone());
    if pieces.iter().any(|own| own.can_turn) {
        let (turned_score, turned) = best_of(stock, pieces, wanted);
        if turned_score > score {
            best = turned;
        }
    }
    let missing = best.missing.iter().enumerate();
    let missing = missing.filter(|(_, count)| **count > 0);
    left_out.extend(missing.map(|(index, &count)| (index, count, Reason::NoRoom)));
    left_out.sort_by_key(|(index, ..)| *index);
    let sheets = best.finished(stock).into_iter();
    let sheets = sheets.map(|sheet| smallest_for(sheet, stock, pieces));
    Layout {
        sheets: sheets.collect(),
        left_out,
    }
}

/// The same pieces on the smallest sheet to buy that has room for them all.
fn smallest_for(sheet: Sheet, stock: &Stock, pieces: &[Pieces]) -> Sheet {
    if !sheet.is_bought {
        return sheet;
    }
    let mut own = pieces.to_vec();
    own.iter_mut().for_each(|own| own.count = 0);
    for (index, _) in &sheet.pieces {
        own[*index].count += 1;
    }
    let needed: i128 = own
        .iter()
        .map(|own| own.count as i128 * own.size.area())
        .sum();
    let is_candidate = |pile: &&Pile| {
        let is_smaller = pile.size.area() < sheet.size.area();
        pile.count.is_none() && is_smaller && pile.size.area() >= needed
    };
    let mut piles: Vec<_> = stock.piles.iter().filter(is_candidate).collect();
    piles.sort_by_key(|pile| pile.size.area());
    let smaller = piles.into_iter().find_map(|pile| {
        let count = Some(1);
        let one = Stock {
            piles: vec![Pile { count, ..*pile }],
            blade: stock.blade,
        };
        let layout = lay_out(&one, &own);
        let sheet = layout.sheets.into_iter().next();
        sheet.filter(|_| layout.left_out.is_empty())
    });
    let smaller = smaller.map(|smaller| Sheet {
        is_bought: true,
        ..smaller
    });
    smaller.unwrap_or(sheet)
}

/// Why pieces would not even fit on any empty sheet, going by the largest one.
fn objection(stock: &Stock, own: Pieces) -> Option<Reason> {
    let mut sizes: Vec<_> = stock
        .piles
        .iter()
        .filter(|pile| pile.count != Some(0))
        .map(Pile::room)
        .collect();
    sizes.sort_by_key(|size| Reverse(size.area()));
    let mut reasons = Vec::new();
    for size in sizes {
        reasons.push(objection_to(size, own)?);
    }
    let is_against_grain = reasons.contains(&Reason::AgainstGrain);
    let against_grain = is_against_grain.then_some(Reason::AgainstGrain);
    // With no sheets at all, there is nothing wrong with the piece.
    let reason = against_grain.or(reasons.first().copied());
    Some(reason.unwrap_or(Reason::NoRoom))
}

/// Why a piece would not even fit in this much room if nothing else was there.
pub(super) fn objection_to(room: Size, own: Pieces) -> Option<Reason> {
    let room = room.grown(SLACK);
    let turned = own.size.turned();
    if own.size.fits_in(room) || own.can_turn && turned.fits_in(room) {
        return None;
    }
    if turned.fits_in(room) {
        return Some(Reason::AgainstGrain);
    }
    let sorted = |size: Size| {
        if own.can_turn && size.length < size.width {
            size.turned()
        } else {
            size
        }
    };
    let is_too_long = sorted(own.size).length > sorted(room).length;
    Some(if is_too_long {
        Reason::TooLong
    } else {
        Reason::TooWide
    })
}

/// Which of the free places a piece goes in.
#[derive(Clone, Copy, Debug)]
enum Fit {
    /// The one with the least left beside it.
    Snug,
    /// The smallest.
    Small,
}

/// Which of the two cuts that free a piece goes all the way.
#[derive(Clone, Copy, Debug)]
enum Split {
    Lengthwise,
    Crosswise,
    /// Whichever leaves the largest place in one piece.
    KeepLarge,
}

/// How pieces of the same size are put next to each other.
#[derive(Clone, Copy, Debug)]
enum Stacking {
    None,
    InLine,
    SideBySide,
    Both,
}

/// When to start on another sheet, and which.
#[derive(Clone, Copy, Debug)]
enum Opening {
    /// Whenever a piece fits on a smaller one than those cut into so far.
    Eager,
    /// Once there is no room, the smallest that the piece fits on.
    Smallest,
    /// The same with the largest.
    Largest,
    /// The same with any, as drawn by dice that start from this. It may take several sizes to come out
    /// well.
    Any(u64),
}

#[derive(Clone, Copy, Debug)]
struct Rules {
    fit: Fit,
    split: Split,
    stacking: Stacking,
    opening: Opening,
}

impl Rules {
    fn all(stock: &Stock) -> Vec<Self> {
        // With one size of sheet there is nothing to choose.
        let openings: &[_] = if stock.piles.len() < 2 {
            &[Opening::Smallest]
        } else {
            &[Opening::Eager, Opening::Smallest, Opening::Largest]
        };
        let stackings = [
            Stacking::Both,
            Stacking::SideBySide,
            Stacking::InLine,
            Stacking::None,
        ];
        let splits = [Split::KeepLarge, Split::Lengthwise, Split::Crosswise];
        let mut all = Vec::new();
        for &opening in openings {
            for stacking in stackings {
                for split in splits {
                    all.extend([Fit::Snug, Fit::Small].map(|fit| Self {
                        fit,
                        split,
                        stacking,
                        opening,
                    }));
                }
            }
        }
        all
    }
}

/// Pieces of one size to put somewhere, one after the other.
#[derive(Clone, Copy, Debug)]
struct Run {
    index: usize,
    count: usize,
}

/// Tries the pieces in many orders and ways, and keeps the best.
fn best_of(stock: &Stock, pieces: &[Pieces], mut order: Vec<usize>) -> (Score, Attempt) {
    let size = |index: &usize| pieces[*index].size;
    type Rank<'a> = &'a dyn Fn(&usize) -> (i128, i128);
    let sorts: [Rank<'_>; 4] = [
        &|index| (size(index).area(), 0),
        &|index| longest_first(size(index)),
        &|index| (size(index).length.into(), size(index).width.into()),
        &|index| (size(index).width.into(), size(index).length.into()),
    ];
    let every_rule = Rules::all(stock);
    let scored = |runs: &[Run], rules: Rules| {
        let attempt = Attempt::new(stock, pieces, runs, rules);
        (attempt.score(stock, pieces), attempt)
    };
    let whole_runs = |order: &[usize]| -> Vec<Run> {
        let runs = order.iter().map(|&index| Run {
            index,
            count: pieces[index].count,
        });
        runs.collect()
    };
    let mut best = scored(&whole_runs(&order), every_rule[0]);
    let mut consider = |runs: &[Run], rules: Rules| {
        let own = scored(runs, rules);
        if own.0 > best.0 {
            best = own;
        }
    };
    for sort in sorts {
        order.sort_by_key(|index| (Reverse(sort(index)), *index));
        let runs = whole_runs(&order);
        for &rules in &every_rule {
            consider(&runs, rules);
        }
    }
    let count: usize = order.iter().map(|index| pieces[*index].count).sum();
    if order.len() > 1 {
        let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
        for _ in 0..(EFFORT / count).min(MOST_SHUFFLES) {
            dice.shuffle(&mut order);
            let rules = every_rule[dice.below(every_rule.len())];
            consider(&whole_runs(&order), rules);
        }
        // One by one, as several of a size do not always go best together.
        let singles = order.iter().flat_map(|&index| {
            let single = Run { index, count: 1 };
            iter::repeat_n(single, pieces[index].count)
        });
        let mut singles: Vec<_> = singles.collect();
        for _ in 0..(EFFORT / count).min(MOST_SINGLE_SHUFFLES) {
            dice.shuffle(&mut singles);
            let mut rules = every_rule[dice.below(every_rule.len())];
            if stock.piles.len() > 1 {
                rules.opening = Opening::Any(dice.0);
            }
            consider(&singles, rules);
        }
    }
    best
}

fn longest_first(size: Size) -> (i128, i128) {
    let longest = size.length.max(size.width);
    (longest.into(), size.length.min(size.width).into())
}

/// Numbers that look random, but are the same each time.
struct Dice(u64);

impl Dice {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % end as u64) as usize
    }

    fn shuffle<T>(&mut self, order: &mut [T]) {
        for last in (1..order.len()).rev() {
            order.swap(last, self.below(last + 1));
        }
    }
}

/// More is better, and what comes first matters most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Score {
    missing: Reverse<usize>,
    missing_area: Reverse<i128>,
    /// How much there is to buy.
    bought: Reverse<i128>,
    /// How many large sheets are cut into.
    large: Reverse<usize>,
    /// How much is cut from how large a sheet. The more comes from small ones, the less this is.
    from_large: Reverse<i128>,
    sheets: Reverse<usize>,
    largest_left_over: i128,
}

/// A sheet that is being cut up.
#[derive(Debug)]
struct Open {
    pile: usize,
    pieces: Vec<(usize, Place)>,
}

/// Every size in here is one blade larger than it really is, and so are the sheets, which makes room
/// for the cuts between pieces but not for any along the edges.
#[derive(Debug, Default)]
struct Attempt {
    sheets: Vec<Open>,
    free: Vec<(usize, Place)>,
    /// How many of each size there was no room for.
    missing: Vec<usize>,
}

/// Several pieces of one size in rows.
#[derive(Clone, Copy, Debug)]
struct Block {
    piece: Size,
    in_line: i64,
    side_by_side: i64,
}

impl Block {
    fn size(self) -> Size {
        let Self { piece, .. } = self;
        Size::new(piece.length * self.in_line, piece.width * self.side_by_side)
    }

    fn count(self) -> usize {
        (self.in_line * self.side_by_side) as usize
    }

    /// The most that go in a place, as many as there are at most.
    fn filling(room: Size, piece: Size, most: usize, stacking: Stacking) -> Option<Self> {
        if !piece.fits_in(room) {
            return None;
        }
        let most = most as i64;
        let in_line = (room.length / piece.length).min(most);
        let side_by_side = (room.width / piece.width).min(most);
        let (in_line, side_by_side) = match stacking {
            Stacking::None => (1, 1),
            Stacking::InLine => (in_line, 1),
            Stacking::SideBySide => (1, side_by_side),
            Stacking::Both => {
                let rows = (1..=side_by_side).map(|rows| ((most / rows).min(in_line), rows));
                rows.max_by_key(|(in_line, rows)| in_line * rows)?
            }
        };
        Some(Self {
            piece,
            in_line,
            side_by_side,
        })
    }
}

impl Attempt {
    fn new(stock: &Stock, pieces: &[Pieces], runs: &[Run], rules: Rules) -> Self {
        let mut own = Self {
            missing: vec![0; pieces.len()],
            ..Self::default()
        };
        for &Run { index, count } in runs {
            let mut left = count;
            while left > 0 {
                if matches!(rules.opening, Opening::Eager) {
                    own.lay_ready(stock);
                }
                let found = own.best_place(stock, pieces[index], left, rules);
                let found = found.or_else(|| {
                    let pile = own.next_pile(stock, pieces[index], rules.opening)?;
                    own.add_sheet(stock, pile);
                    own.best_place(stock, pieces[index], left, rules)
                });
                let Some((free, block)) = found else {
                    own.missing[index] += left;
                    break;
                };
                own.put(index, free, block, rules.split);
                left -= block.count();
            }
        }
        own
    }

    fn is_out_of(&self, stock: &Stock, pile: usize) -> bool {
        let opened = self.sheets.iter().filter(|own| own.pile == pile).count();
        let count = stock.piles[pile].count;
        count.is_some_and(|count| opened >= count)
    }

    /// Has an empty sheet of every kind that is in stock to choose from.
    fn lay_ready(&mut self, stock: &Stock) {
        for pile in 0..stock.piles.len() {
            let is_empty = |own: &Open| own.pile == pile && own.pieces.is_empty();
            let is_ready = stock.is_bought(pile) || self.sheets.iter().any(is_empty);
            if !is_ready && !self.is_out_of(stock, pile) {
                self.add_sheet(stock, pile);
            }
        }
    }

    /// What to start on for a piece, if there is anything that it fits on. That is only bought if
    /// nothing in stock will do.
    fn next_pile(&self, stock: &Stock, piece: Pieces, opening: Opening) -> Option<usize> {
        let fits = |pile: &usize| {
            let room = stock.piles[*pile].room();
            objection_to(room, piece).is_none() && !self.is_out_of(stock, *pile)
        };
        let area = |pile: &usize| stock.piles[*pile].size.area();
        let best = |is_bought: bool| {
            let piles = (0..stock.piles.len()).filter(|pile| stock.is_bought(*pile) == is_bought);
            let mut piles = piles.filter(fits);
            match opening {
                Opening::Eager | Opening::Smallest => piles.min_by_key(area),
                Opening::Largest => piles.max_by_key(area),
                Opening::Any(start) => {
                    let count = piles.clone().count();
                    let mut dice = Dice(start);
                    let drawn = (0..=self.sheets.len()).map(|_| dice.below(count.max(1)));
                    piles.nth(drawn.last()?)
                }
            }
        };
        best(false).or_else(|| best(true))
    }

    fn add_sheet(&mut self, stock: &Stock, pile: usize) {
        let whole = Place {
            at: Size::default(),
            size: stock.piles[pile].room().grown(stock.blade + SLACK),
        };
        self.free.push((self.sheets.len(), whole));
        self.sheets.push(Open {
            pile,
            pieces: Vec::new(),
        });
    }

    fn best_place(
        &self,
        stock: &Stock,
        pieces: Pieces,
        most: usize,
        rules: Rules,
    ) -> Option<(usize, Block)> {
        let piece = pieces.size.grown(stock.blade);
        let is_square = piece.length == piece.width;
        let turned = (pieces.can_turn && !is_square).then(|| piece.turned());
        let free = self.free.iter().enumerate();
        let options = free.flat_map(|(index, (sheet, place))| {
            let pile = self.sheets[*sheet].pile;
            let first = match rules.opening {
                Opening::Eager => (stock.is_bought(pile), stock.piles[pile].size.area()),
                Opening::Smallest | Opening::Largest | Opening::Any(_) => (false, 0),
            };
            let ways = [Some(piece), turned].into_iter().flatten();
            ways.filter_map(move |way| {
                let block = Block::filling(place.size, way, most, rules.stacking)?;
                let spare = Size::new(
                    place.size.length - block.size().length,
                    place.size.width - block.size().width,
                );
                let beside = spare.length.min(spare.width);
                let rank = match rules.fit {
                    Fit::Snug => (i128::from(beside), place.size.area()),
                    Fit::Small => (place.size.area(), beside.into()),
                };
                Some(((first, rank), index, block))
            })
        });
        let best = options.min_by_key(|(rank, index, _)| (*rank, *index));
        best.map(|(_, index, block)| (index, block))
    }

    /// Puts pieces in the corner of a free place, and divides the rest of that with two cuts.
    fn put(&mut self, index: usize, free: usize, block: Block, split: Split) {
        let (sheet, Place { at, size }) = self.free.swap_remove(free);
        for row in 0..block.side_by_side {
            for column in 0..block.in_line {
                let at = Size::new(
                    at.length + column * block.piece.length,
                    at.width + row * block.piece.width,
                );
                let size = block.piece;
                self.sheets[sheet].pieces.push((index, Place { at, size }));
            }
        }
        let taken = block.size();
        let rest = Size::new(size.length - taken.length, size.width - taken.width);
        let is_lengthwise = match split {
            Split::Lengthwise => true,
            Split::Crosswise => false,
            Split::KeepLarge => {
                let beside = Size::new(size.length, rest.width).area();
                beside > Size::new(rest.length, size.width).area()
            }
        };
        let (after, beside) = if is_lengthwise {
            (taken.width, size.length)
        } else {
            (size.width, taken.length)
        };
        let after = Place {
            at: Size::new(at.length + taken.length, at.width),
            size: Size::new(rest.length, after),
        };
        let beside = Place {
            at: Size::new(at.length, at.width + taken.width),
            size: Size::new(beside, rest.width),
        };
        let kept = [after, beside].into_iter();
        let kept = kept.filter(|own| own.size.length > 0 && own.size.width > 0);
        self.free.extend(kept.map(|own| (sheet, own)));
    }

    /// Those that something is cut from.
    fn used(&self) -> impl Iterator<Item = &Open> {
        self.sheets.iter().filter(|own| !own.pieces.is_empty())
    }

    fn score(&self, stock: &Stock, pieces: &[Pieces]) -> Score {
        let missing_area = self.missing.iter().zip(pieces);
        let missing_area = missing_area.map(|(count, own)| *count as i128 * own.size.area());
        let count = |is_counted: &dyn Fn(usize) -> bool| {
            Reverse(self.used().filter(|own| is_counted(own.pile)).count())
        };
        let bought = self.used().filter(|own| stock.is_bought(own.pile));
        let bought = bought.map(|own| stock.piles[own.pile].size.area()).sum();
        let from_large = self.used().map(|own| {
            let cut = own.pieces.iter();
            let cut: i128 = cut.map(|(index, _)| pieces[*index].size.area()).sum();
            cut * stock.piles[own.pile].size.area()
        });
        let left_over = self.free.iter().filter_map(|(sheet, place)| {
            let own = &self.sheets[*sheet];
            let room = stock.piles[own.pile].room();
            left_of(room, stock.blade, *place).filter(|_| !own.pieces.is_empty())
        });
        Score {
            missing: Reverse(self.missing.iter().sum()),
            missing_area: Reverse(missing_area.sum()),
            bought: Reverse(bought),
            large: count(&|pile| stock.is_large(pile)),
            from_large: Reverse(from_large.sum()),
            sheets: count(&|_| true),
            largest_left_over: left_over.map(|own| own.size.area()).max().unwrap_or(0),
        }
    }

    /// Everything in the size that it really has, with what to buy last.
    fn finished(self, stock: &Stock) -> Vec<Sheet> {
        let really = |(index, Place { at, size }): (usize, Place)| {
            let size = size.grown(-stock.blade);
            (index, Place { at, size })
        };
        let sheets = self.sheets.into_iter().map(|Open { pile, pieces }| {
            let sheet = Sheet {
                size: stock.piles[pile].size,
                trim: stock.piles[pile].trim,
                is_bought: stock.is_bought(pile),
                pieces: pieces.into_iter().map(really).collect(),
                left_over: Vec::new(),
            };
            (pile, sheet)
        });
        let mut sheets: Vec<_> = sheets.collect();
        for (sheet, place) in self.free {
            let (_, sheet) = &mut sheets[sheet];
            let left = left_of(sheet.room(), stock.blade, place);
            sheet.left_over.extend(left);
        }
        sheets.retain(|(_, sheet)| !sheet.pieces.is_empty());
        sheets.sort_by_key(|(pile, sheet)| (sheet.is_bought, *pile));
        for (_, sheet) in &mut sheets {
            let place = |own: &Place| (Reverse(own.size.area()), own.at.length, own.at.width);
            sheet.left_over.sort_by_key(place);
        }
        sheets.into_iter().map(|(_, sheet)| sheet).collect()
    }
}

/// What there really is of a free place once it is cut off, with this much `room` on the sheet.
pub(super) fn left_of(room: Size, blade: i64, Place { at, size }: Place) -> Option<Place> {
    let end = |at: i64, size: i64, room: i64| (at + size - blade).min(room) - at;
    let size = Size::new(
        end(at.length, size.length, room.length),
        end(at.width, size.width, room.width),
    );
    (size.length >= DUST && size.width >= DUST).then_some(Place { at, size })
}

#[cfg(test)]
mod tests {
    use super::super::placing;
    use super::*;

    const fn mm(length: i64, width: i64) -> Size {
        Size::new(length * 1000, width * 1000)
    }

    const PLYWOOD: Size = mm(2440, 1220);

    /// Sheets given by their size and how many there are, and a blade of 3 mm.
    fn having(piles: &[(Size, usize)]) -> Stock {
        let piles = piles.iter().map(|&(size, count)| Pile {
            size,
            trim: Size::default(),
            count: Some(count),
        });
        Stock {
            piles: piles.collect(),
            blade: 3000,
        }
    }

    /// The same, with sizes that can be bought as well.
    fn buying(piles: &[(Size, usize)], sizes: &[Size]) -> Stock {
        let mut stock = having(piles);
        let to_buy = sizes.iter().map(|&size| Pile {
            size,
            trim: Size::default(),
            count: None,
        });
        stock.piles.extend(to_buy);
        stock
    }

    fn bought(layout: &Layout) -> Vec<Size> {
        let sheets = layout.sheets.iter().filter(|own| own.is_bought);
        let mut sizes: Vec<_> = sheets.map(|own| own.size).collect();
        sizes.sort_by_key(|size| size.area());
        sizes
    }

    fn plenty() -> Stock {
        having(&[(PLYWOOD, 99)])
    }

    fn bookcase() -> [Pieces; 3] {
        [
            grained(1800, 300, 2),
            grained(764, 280, 4),
            grained(800, 280, 2),
        ]
    }

    /// How many are cut from each sheet.
    fn cut_from(layout: &Layout) -> Vec<(Size, usize)> {
        let sheets = layout.sheets.iter();
        sheets.map(|own| (own.size, own.pieces.len())).collect()
    }

    fn grained(length: i64, width: i64, count: usize) -> Pieces {
        Pieces {
            size: mm(length, width),
            count,
            can_turn: false,
        }
    }

    fn plain(length: i64, width: i64, count: usize) -> Pieces {
        Pieces {
            can_turn: true,
            ..grained(length, width, count)
        }
    }

    /// Whether a saw can free everything by cutting whatever it holds in two, each time.
    fn can_be_cut(mut places: Vec<Place>, blade: i64) -> bool {
        if places.len() < 2 {
            return true;
        }
        type Side = fn(&Place) -> (i64, i64);
        let sides: [Side; 2] = [
            |own| (own.at.length, own.at.length + own.size.length),
            |own| (own.at.width, own.at.width + own.size.width),
        ];
        for side in sides {
            places.sort_by_key(|own| side(own).0);
            let mut end = i64::MIN;
            for index in 0..places.len() {
                if index > 0 && side(&places[index]).0 >= end + blade {
                    let rest = places.split_off(index);
                    return can_be_cut(places, blade) && can_be_cut(rest, blade);
                }
                end = end.max(side(&places[index]).1);
            }
        }
        false
    }

    /// Lays pieces out, after which everything about that has to be possible.
    fn checked(stock: &Stock, pieces: &[Pieces]) -> Layout {
        let layout = lay_out(stock, pieces);
        for pile in &stock.piles {
            let is_same =
                |own: &&Sheet| own.size == pile.size && own.is_bought == pile.count.is_none();
            let used = layout.sheets.iter().filter(is_same).count();
            assert!(pile.count.is_none_or(|count| used <= count), "{pile:?}");
        }
        let mut counts = vec![0; pieces.len()];
        for sheet in &layout.sheets {
            assert!(!sheet.pieces.is_empty());
            for (index, place) in &sheet.pieces {
                counts[*index] += 1;
                let own = pieces[*index];
                let is_turned = place.size == own.size.turned();
                assert!(place.size == own.size || own.can_turn && is_turned);
            }
            let cut = sheet.pieces.iter().map(|(_, place)| *place);
            let all: Vec<_> = cut.chain(sheet.left_over.iter().copied()).collect();
            for Place { at, size } in &all {
                assert!(at.length >= 0 && at.width >= 0);
                let end = Size::new(at.length + size.length, at.width + size.width);
                assert!(end.fits_in(sheet.room().grown(SLACK)), "{end:?}");
            }
            assert!(can_be_cut(all, stock.blade), "{sheet:?}");
            // The user may go on from here.
            let pieces: Vec<_> = sheet.pieces.iter().map(|(_, place)| *place).collect();
            assert!(placing::can_be_cut(sheet.room(), &pieces, stock.blade));
            let left = placing::left_over(sheet.room(), &pieces, stock.blade);
            let all: Vec<_> = pieces.into_iter().chain(left).collect();
            assert!(placing::can_be_cut(sheet.room(), &all, stock.blade));
        }
        for (index, count, _) in &layout.left_out {
            counts[*index] += count;
        }
        assert!(
            counts
                .iter()
                .zip(pieces)
                .all(|(own, all)| *own == all.count)
        );
        layout
    }

    #[test]
    fn a_bookcase_goes_on_one_sheet_of_plywood() {
        let bookcase = bookcase();
        let layout = checked(&plenty(), &bookcase);
        assert_eq!((layout.sheets.len(), layout.left_out.len()), (1, 0));
        let sheet = &layout.sheets[0];
        assert!((sheet.used() - 0.8007).abs() < 0.001);
        let spare = sheet.left_over[0].size;
        assert!(spare.area() >= mm(637, 603).area(), "{spare:?}");
        assert_eq!(layout, lay_out(&plenty(), &bookcase), "the same each time");
    }

    #[test]
    fn a_cut_takes_the_thickness_of_the_blade_but_only_between_pieces() {
        let halves = |width| checked(&plenty(), &[grained(2440, width, 2)]).sheets.len();
        assert_eq!(halves(608), 1);
        assert_eq!(halves(609), 2);
        let whole = checked(&plenty(), &[grained(2440, 1220, 3)]);
        assert_eq!(whole.sheets.len(), 3);
        assert!(whole.sheets.iter().all(|own| own.left_over.is_empty()));
        // Not quite the size that was meant, as a shape never is.
        let mut close = grained(2440, 1220, 1);
        close.size = close.size.grown(20);
        assert_eq!(checked(&plenty(), &[close]).left_out, []);
    }

    #[test]
    fn only_a_piece_without_grain_is_turned_to_fit() {
        let layout = checked(&plenty(), &[plain(600, 2000, 2)]);
        assert_eq!((layout.sheets.len(), layout.left_out.len()), (1, 0));
        let layout = checked(&plenty(), &[grained(600, 2000, 2), grained(600, 1000, 1)]);
        assert_eq!(layout.left_out, [(0, 2, Reason::AgainstGrain)]);
        assert_eq!(layout.sheets.len(), 1);
    }

    #[test]
    fn a_piece_that_is_too_large_says_in_which_way() {
        for (piece, reason) in [
            (grained(2500, 300, 1), Reason::TooLong),
            (grained(2000, 1300, 1), Reason::TooWide),
            (grained(1500, 2500, 1), Reason::TooWide),
            (plain(300, 2500, 1), Reason::TooLong),
            (plain(1300, 2000, 1), Reason::TooWide),
        ] {
            let layout = checked(&plenty(), &[piece]);
            assert_eq!(layout.left_out, [(0, 1, reason)], "{piece:?}");
            assert!(layout.sheets.is_empty());
        }
    }

    #[test]
    fn there_are_no_more_sheets_than_there_are_to_cut_from() {
        let boards = [grained(1200, 600, 9)];
        assert_eq!(checked(&plenty(), &boards).sheets.len(), 3);
        let layout = checked(&having(&[(PLYWOOD, 2)]), &boards);
        assert_eq!(layout.sheets.len(), 2);
        assert_eq!(layout.left_out, [(0, 1, Reason::NoRoom)]);
        let none = having(&[]);
        assert_eq!(checked(&none, &boards).left_out, [(0, 9, Reason::NoRoom)]);
        assert_eq!(checked(&plenty(), &[]), Layout::default());
    }

    #[test]
    fn an_offcut_is_used_before_a_full_sheet_which_then_keeps_a_larger_rest() {
        let offcut = mm(1250, 620);
        for piles in [
            [(offcut, 1), (PLYWOOD, 2)],
            [(PLYWOOD, 2), (offcut, 1)], // in whichever order they are listed
        ] {
            let layout = checked(&having(&piles), &bookcase());
            assert_eq!(layout.left_out, []);
            let mut used = cut_from(&layout);
            used.sort_by_key(|(size, _)| size.length);
            assert_eq!(used, [(offcut, 2), (PLYWOOD, 6)]);
            let rest = layout.sheets.iter().find(|own| own.size == PLYWOOD);
            let rest = rest.unwrap().left_over[0].size;
            assert!(rest.area() >= mm(637, 1200).area(), "{rest:?}");
        }
    }

    #[test]
    fn no_more_large_sheets_are_cut_into_than_it_takes() {
        // One is enough for all of it, but not the smaller one.
        let nearly = mm(2000, 1220);
        let layout = checked(&having(&[(nearly, 1), (PLYWOOD, 1)]), &bookcase());
        assert_eq!(cut_from(&layout), [(PLYWOOD, 8)]);
        // Either would do here, so the larger one is kept.
        let layout = checked(&having(&[(PLYWOOD, 1), (nearly, 1)]), &bookcase()[..1]);
        assert_eq!(cut_from(&layout), [(nearly, 2)]);
        // Only a large piece needs the large one, though the small one comes first.
        let piles = [(mm(1000, 500), 1), (mm(2000, 1000), 1)];
        let pieces = [grained(900, 400, 1), grained(1900, 900, 1)];
        let layout = checked(&having(&piles), &pieces);
        assert_eq!(layout.left_out, []);
        // One offcut is enough, so the other is left whole.
        let layout = checked(&having(&[(mm(1000, 500), 2)]), &[grained(400, 200, 4)]);
        assert_eq!(layout.sheets.len(), 1);
    }

    #[test]
    fn as_many_sheets_are_bought_as_what_is_in_stock_leaves_to_cut() {
        let twice = bookcase().map(|own| Pieces {
            count: 2 * own.count,
            ..own
        });
        let layout = checked(&buying(&[], &[PLYWOOD]), &twice);
        assert_eq!(
            (bought(&layout), layout.left_out.len()),
            (vec![PLYWOOD; 2], 0)
        );
        // One of the two is there already.
        let layout = checked(&buying(&[(PLYWOOD, 1)], &[PLYWOOD]), &twice);
        assert_eq!(cut_from(&layout).len(), 2);
        assert_eq!(bought(&layout), [PLYWOOD]);
        let layout = checked(&buying(&[(PLYWOOD, 5)], &[PLYWOOD]), &twice);
        assert_eq!(bought(&layout), []);
    }

    #[test]
    fn the_sizes_to_buy_are_those_with_the_least_wood() {
        let half = mm(1220, 1220);
        for sizes in [[half, PLYWOOD], [PLYWOOD, half]] {
            let stock = buying(&[], &sizes);
            let small = checked(&stock, &[grained(600, 400, 4)]);
            assert_eq!(bought(&small), [half]);
            let large = checked(&stock, &[grained(1800, 300, 4)]);
            assert_eq!(bought(&large), [PLYWOOD]);
            // A whole one for the large pieces, and only half of one for the rest.
            let both = checked(&stock, &[grained(2400, 600, 2), grained(600, 400, 4)]);
            assert_eq!(bought(&both), [half, PLYWOOD]);
        }
    }

    #[test]
    fn pieces_are_turned_only_where_that_saves_something() {
        let freed = |own: Pieces| Pieces {
            can_turn: true,
            ..own
        };
        // They all fit as they are, with as large a rest as they can leave.
        let layout = checked(&plenty(), &bookcase().map(freed));
        assert_eq!(layout, checked(&plenty(), &bookcase()));

        // Two that stand upright beside four long ones, where the grain would take another sheet.
        let stock = buying(&[], &[PLYWOOD]);
        let pieces = [grained(1800, 300, 4), grained(800, 280, 2)];
        assert_eq!(bought(&checked(&stock, &pieces)).len(), 2);
        let layout = checked(&stock, &pieces.map(freed));
        assert_eq!(bought(&layout).len(), 1);
    }

    /// Lengths of which there are plenty to buy.
    fn lengths(sizes: &[i64]) -> Stock {
        let sizes: Vec<_> = sizes.iter().map(|&length| mm(length, 1)).collect();
        buying(&[], &sizes)
    }

    #[test]
    fn lengths_are_bought_in_the_mix_that_takes_the_least() {
        let bought = |stock: &Stock, pieces: &[(i64, usize)]| {
            let pieces = pieces
                .iter()
                .map(|&(length, count)| grained(length, 1, count));
            let layout = checked(stock, &pieces.collect::<Vec<_>>());
            assert_eq!(layout.left_out, []);
            let bought = bought(&layout).into_iter();
            bought.map(|size| size.length / 1000).collect::<Vec<_>>()
        };
        // Neither the shortest nor the longest that will do each time.
        let sizes = lengths(&[1800, 2400, 3000]);
        assert_eq!(
            bought(&sizes, &[(850, 1), (1150, 2), (300, 2)]),
            [1800, 2400]
        );
        // A frame, with a leg from an offcut.
        let mut sizes = lengths(&[2400, 3600]);
        sizes.piles.push(Pile {
            trim: Size::default(),
            size: mm(1000, 1),
            count: Some(1),
        });
        assert_eq!(bought(&sizes, &[(1400, 4), (850, 4), (600, 2)]), [3600; 3]);
        // As many as go on one, blades included.
        assert_eq!(bought(&lengths(&[2400]), &[(597, 4)]), [2400]);
        assert_eq!(bought(&lengths(&[2400]), &[(598, 4)]), [2400; 2]);
    }

    #[test]
    fn a_part_with_nothing_large_enough_there_says_so() {
        let piles = [(mm(300, 200), 1), (mm(1250, 620), 1)];
        let layout = checked(&having(&piles), &bookcase());
        assert_eq!(layout.left_out[0], (0, 2, Reason::TooLong));
        let mut others = layout.left_out[1..].iter();
        assert!(others.all(|(.., why)| *why == Reason::NoRoom));
        assert_eq!(layout.sheets.len(), 1);
    }

    #[test]
    fn a_kitchen_full_of_pieces_is_laid_out_tightly_and_soon() {
        let kitchen: Vec<_> = (0..24)
            .map(|index| {
                grained(
                    300 + 37 * index,
                    180 + 53 * (index * 7 % 11),
                    1 + index as usize % 5,
                )
            })
            .collect();
        let area: i128 = kitchen
            .iter()
            .map(|own| own.count as i128 * own.size.area())
            .sum();
        let layout = checked(&plenty(), &kitchen);
        assert_eq!(layout.left_out, []);
        let least = area as f64 / PLYWOOD.area() as f64;
        assert!((layout.sheets.len() as f64) < least * 1.2 + 1.0, "{least}");
        // The same with a workshop full of offcuts, each of which holds something.
        let offcuts = (0..12).map(|index| (mm(400 + 90 * index, 300 + 40 * (index * 5 % 7)), 2));
        let piles: Vec<_> = offcuts.chain([(PLYWOOD, 99)]).collect();
        let with_offcuts = checked(&having(&piles), &kitchen);
        assert_eq!(with_offcuts.left_out, []);
        let full = with_offcuts.sheets.iter().filter(|own| own.size == PLYWOOD);
        assert!(full.count() < layout.sheets.len());
        let many = checked(&plenty(), &[plain(50, 40, 3000)]);
        assert_eq!(many.sheets.len(), 3);
    }

    #[test]
    fn nothing_is_cut_from_what_is_trimmed_off() {
        let trimmed = |length: i64, width: i64, sheets: &[Size]| {
            let mut stock = buying(&[], sheets);
            stock.piles[0].trim = mm(length, width);
            stock
        };
        let sheet = mm(1000, 500);
        // It would have the whole sheet to itself, but for its edges.
        for (stock, piece, left_out) in [
            (trimmed(0, 0, &[sheet]), (1000, 500), None),
            (trimmed(10, 10, &[sheet]), (980, 480), None),
            (trimmed(10, 10, &[sheet]), (981, 480), Some(Reason::TooLong)),
            (trimmed(10, 10, &[sheet]), (980, 481), Some(Reason::TooWide)),
            // Only the ends of a length are trimmed.
            (trimmed(10, 0, &[sheet]), (980, 500), None),
            (trimmed(600, 600, &[sheet]), (5, 5), Some(Reason::TooLong)),
        ] {
            let layout = checked(&stock, &[grained(piece.0, piece.1, 1)]);
            let found = layout.left_out.first().map(|(.., reason)| *reason);
            assert_eq!(found, left_out, "{piece:?}");
            if let Some(own) = layout.sheets.first() {
                assert_eq!((own.size, own.trim), (sheet, stock.piles[0].trim));
            }
        }
        // What to buy is the whole sheet, and a smaller one only does if it does once trimmed.
        let sizes = [mm(500, 500), sheet];
        for (trim, expected) in [(0, sizes[0]), (10, sizes[1])] {
            let layout = checked(&trimmed(trim, trim, &sizes), &[grained(490, 490, 1)]);
            assert_eq!(bought(&layout), [expected], "{trim}");
        }
        // The second no longer goes beside the first.
        let two = [grained(490, 400, 2)];
        assert_eq!(checked(&trimmed(0, 0, &[sheet]), &two).sheets.len(), 1);
        assert_eq!(checked(&trimmed(10, 10, &[sheet]), &two).sheets.len(), 2);
    }
}
