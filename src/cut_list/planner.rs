//! Keeps the cut list up to date, working it out on a thread of its own.

use std::borrow::Cow;
use std::sync::Arc;
use std::thread;

use crossbeam_channel::{Receiver, TryRecvError, bounded};

use super::by_hand::{Arrangement, Assigned, Filled, Put};
use super::layout::{self, Layout, Place, Reason, Sheet, Size, Stock};
use super::parts::{Group, Part, Whereabouts, grouped};
use super::placing::nearest_spot;
use super::stock::{Cuts, Supply};
use crate::kernel::protocol::BodyId;

/// Which objects to make a cut list for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Selected,
}

/// Parts, and what to cut them from.
#[derive(Clone, Debug, PartialEq)]
struct Job {
    group: Group,
    stock: Stock,
    by_hand: Option<Arrangement>,
}

impl Job {
    /// What the user moved only counts for `Scope::All`, as there are other parts to go by.
    fn of(group: Group, cuts: &Cuts, scope: Scope) -> Self {
        let supply = cuts.supply_of(group.kind);
        Self {
            stock: supply.to_stock(cuts.blade),
            group: if supply.keep_grain {
                group
            } else {
                group.without_grain()
            },
            by_hand: supply.by_hand.filter(|_| scope == Scope::All),
        }
    }
}

/// Parts, and how to cut them.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub group: Group,
    pub stock: Stock,
    by_hand: Option<Arrangement>,
    pub layout: Layout,
    /// For each piece of each sheet, which one of its row it is.
    parts: Vec<Vec<usize>>,
    /// Those that are where the user put them.
    pub moved: Vec<Whereabouts>,
}

/// Where a part could be moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// One that is cut into already, counting from the first.
    Used(usize),
    /// Another of some size.
    Another(Size),
}

/// Where a part is on a sheet or a length, or one from each of several that are cut alike.
#[derive(Clone, Debug)]
pub struct Cut<'a> {
    pub parts: Vec<(Whereabouts, &'a str)>,
    pub place: Place,
    /// Whether the user put any of them there.
    pub is_moved: bool,
}

/// A sheet or a length with what is on it, or several that are cut alike or not at all.
#[derive(Clone, Debug)]
pub struct Drawing<'a> {
    pub sheet: Cow<'a, Sheet>,
    pub count: usize,
    pub cuts: Vec<Cut<'a>>,
    /// To move a part to it, or to the first of several.
    pub target: Target,
    /// Whether it is only there to move a part to, beyond those that the user wants drawn.
    pub is_extra: bool,
}

impl Drawing<'_> {
    pub fn is_blank(&self) -> bool {
        matches!(self.target, Target::Another(_))
    }
}

/// How many sheets or lengths of one size are cut into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Needed {
    pub size: Size,
    pub from_stock: usize,
    pub bought: usize,
}

impl Plan {
    fn of(job: Job) -> Self {
        let assigned = job.by_hand.as_ref();
        let assigned = assigned.and_then(|own| own.keep_to(&job.group, &job.stock, true));
        let assigned = assigned
            .unwrap_or_else(|| Assigned::in_turn(layout::lay_out(&job.stock, &job.group.pieces())));
        Self::made(job, assigned)
    }

    fn made(job: Job, assigned: Assigned) -> Self {
        Self {
            group: job.group,
            stock: job.stock,
            by_hand: job.by_hand,
            layout: assigned.layout,
            parts: assigned.parts,
            moved: assigned.moved,
        }
    }

    /// The same without taking long, if that is possible: by going by what is `known` already, or
    /// where the user put everything.
    fn at_once(job: &Job, known: &[Self]) -> Option<Self> {
        let assigned = if let Some(by_hand) = &job.by_hand {
            by_hand.keep_to(&job.group, &job.stock, false)?
        } else {
            let pieces = job.group.pieces();
            let mut known = known.iter().filter(|plan| plan.by_hand.is_none());
            let same =
                known.find(|plan| plan.stock == job.stock && plan.group.pieces() == pieces)?;
            Assigned::in_turn(same.layout.clone())
        };
        Some(Self::made(job.clone(), assigned))
    }

    fn is_of(&self, job: &Job) -> bool {
        (&self.group, &self.stock, &self.by_hand) == (&job.group, &job.stock, &job.by_hand)
    }

    /// What to cut from each sheet in turn.
    fn cuts(&self) -> impl Iterator<Item = (&Sheet, Vec<Cut<'_>>)> {
        let sheets = self.layout.sheets.iter().zip(&self.parts);
        sheets.map(|(sheet, parts)| {
            let cuts = sheet.pieces.iter().zip(parts);
            let cuts = cuts.map(|(&(row, place), index)| {
                let (at, name) = &self.group.rows[row].parts[*index];
                Cut {
                    parts: vec![(*at, name.as_str())],
                    place,
                    is_moved: self.moved.contains(at),
                }
            });
            (sheet, cuts.collect())
        })
    }

    /// Every sheet, or every different way that a length is cut, followed by those that are not cut
    /// into: as many as it takes to make up the number of them that the user wants, and one more of
    /// each size with none of those, if there is any to be had.
    pub fn drawings(&self, supply: &Supply) -> Vec<Drawing<'_>> {
        let mut drawings: Vec<Drawing<'_>> = Vec::new();
        for (index, (sheet, cuts)) in self.cuts().enumerate() {
            let is_alike =
                |own: &&mut Drawing<'_>| self.group.kind.is_length() && *own.sheet == *sheet;
            if let Some(own) = drawings.iter_mut().find(is_alike) {
                own.count += 1;
                for (own, cut) in own.cuts.iter_mut().zip(cuts) {
                    own.parts.extend(cut.parts);
                    own.is_moved |= cut.is_moved;
                }
            } else {
                drawings.push(Drawing {
                    sheet: Cow::Borrowed(sheet),
                    count: 1,
                    cuts,
                    target: Target::Used(index),
                    is_extra: false,
                });
            }
        }
        if !drawings.is_empty() {
            drawings.extend(self.blanks(supply));
        }
        drawings
    }

    fn blanks(&self, supply: &Supply) -> Vec<Drawing<'_>> {
        let needed = self.needed();
        let mut blanks = Vec::new();
        for (size, own) in supply.sized() {
            let used = needed.iter().find(|needed| needed.size == size);
            let (from_stock, bought) = used.map_or((0, 0), |own| (own.from_stock, own.bought));
            let left = (own.number as usize).saturating_sub(from_stock + bought);
            let is_bought = own.in_stock as usize <= from_stock;
            let is_extra = left == 0;
            let mut piles = self.stock.piles.iter();
            let can_buy = piles.any(|pile| pile.size == size && pile.count.is_none());
            if is_extra && is_bought && !can_buy {
                continue;
            }
            blanks.push(Drawing {
                sheet: Cow::Owned(Sheet {
                    size,
                    trim: self.stock.trim_of(size),
                    is_bought,
                    pieces: Vec::new(),
                    left_over: Vec::new(),
                }),
                count: left.max(1),
                cuts: Vec::new(),
                target: Target::Another(size),
                is_extra,
            });
        }
        // Those only appear now and then, below the others.
        blanks.sort_by_key(|own| own.is_extra);
        blanks
    }

    /// Where in the room on a sheet a part goes that is moved as close to `wish` as there is room, or why it cannot.
    pub fn spot_for(&self, part: Whereabouts, target: Target, wish: Size) -> Result<Place, Reason> {
        let mut rows = self.group.rows.iter();
        let row = rows.position(|row| row.parts.iter().any(|(at, _)| *at == part));
        let piece = row.map(|row| self.group.pieces()[row]);
        let piece = piece.ok_or(Reason::NoRoom)?;
        let mut now = None;
        let mut others = Vec::new();
        let mut size = None;
        for (index, (sheet, cuts)) in self.cuts().enumerate() {
            let is_target = target == Target::Used(index);
            size = size.or(is_target.then_some(sheet.size));
            for cut in cuts {
                if cut.parts[0].0 == part {
                    now = Some(cut.place.size);
                } else if is_target {
                    others.push(cut.place);
                }
            }
        }
        if let Target::Another(own) = target {
            size = Some(own);
        }
        let size = size.ok_or(Reason::NoRoom)?;
        let room = size.trimmed(self.stock.trim_of(size));
        // It stays the way round that it is if possible.
        let ways = now.into_iter().chain(piece.ways());
        let blade = self.stock.blade;
        let mut spots = ways.filter_map(|size| nearest_spot(room, &others, size, wish, blade));
        let reason = || layout::objection_to(room, piece).unwrap_or(Reason::NoRoom);
        spots.next().ok_or_else(reason)
    }

    /// Everything as it is now, but for one part that is moved.
    pub fn with_moved(&self, part: Whereabouts, target: Target, place: Place) -> Arrangement {
        let own = Put {
            part,
            place,
            is_moved: true,
        };
        let sheets = self.cuts().enumerate().map(|(index, (sheet, cuts))| {
            let others = cuts.into_iter().map(|cut| Put {
                part: cut.parts[0].0,
                place: cut.place,
                is_moved: cut.is_moved,
            });
            let others = others.filter(|put| put.part != part);
            let own = (target == Target::Used(index)).then_some(own);
            Filled {
                size: sheet.size,
                parts: others.chain(own).collect(),
            }
        });
        let another = match target {
            Target::Another(size) => Some(Filled {
                size,
                parts: vec![own],
            }),
            Target::Used(_) => None,
        };
        let sheets = sheets.chain(another);
        Arrangement {
            sheets: sheets.filter(|sheet| !sheet.parts.is_empty()).collect(),
        }
    }

    /// Whether there is anything to cut from yet.
    pub fn has_stock(&self) -> bool {
        !self.stock.piles.is_empty()
    }

    /// Whether the user has moved anything, even if it could not stay there since.
    pub fn is_by_hand(&self) -> bool {
        self.by_hand.is_some()
    }

    /// Each size that is cut into, and how many of it.
    pub fn needed(&self) -> Vec<Needed> {
        let mut all: Vec<Needed> = Vec::new();
        for sheet in &self.layout.sheets {
            let (from_stock, bought) = (!sheet.is_bought, sheet.is_bought);
            let (from_stock, bought) = (usize::from(from_stock), usize::from(bought));
            if let Some(own) = all.iter_mut().find(|own| own.size == sheet.size) {
                own.from_stock += from_stock;
                own.bought += bought;
            } else {
                all.push(Needed {
                    size: sheet.size,
                    from_stock,
                    bought,
                });
            }
        }
        all
    }

    /// How many parts of a row are not on any sheet, and why.
    pub fn left_out(&self, row: usize) -> Option<(usize, Reason)> {
        let left_out = self.layout.left_out.iter();
        let mut left_out = left_out.filter(|(own, ..)| *own == row);
        left_out.next().map(|&(_, count, reason)| (count, reason))
    }
}

pub struct CutList {
    pub scope: Scope,
    /// What it was last made of, unless that has changed since.
    made_of: Option<Vec<BodyId>>,
    parts: Vec<Part>,
    /// What those were last to be cut from, and for which objects.
    cut_from: (Cuts, Scope),
    wanted: Vec<Job>,
    plans: Vec<Plan>,
    running: Option<Receiver<Vec<Plan>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl CutList {
    /// Calls `wake` from another thread each time that there may be something new to `take`.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            scope: Scope::default(),
            made_of: None,
            parts: Vec::new(),
            cut_from: (Cuts::default(), Scope::default()),
            wanted: Vec::new(),
            plans: Vec::new(),
            running: None,
            wake: Arc::new(wake),
        }
    }

    /// Has the parts looked up again, as they may have changed.
    pub fn outdate(&mut self) {
        self.made_of = None;
    }

    /// The latest that was worked out.
    pub fn plans(&self) -> &[Plan] {
        &self.plans
    }

    /// Whether that is for everything as it was when last followed.
    pub fn is_up_to_date(&self) -> bool {
        let is_shown = |(plan, job): (&Plan, &Job)| plan.is_of(job);
        let mut shown = self.plans.iter().zip(&self.wanted);
        self.plans.len() == self.wanted.len() && shown.all(is_shown)
    }

    /// Whether there is nothing to cut at all.
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// Keeps up with the parts of `bodies`, which are only looked up if those may be different, and
    /// with what there is to cut them from.
    pub fn follow(
        &mut self,
        bodies: &[BodyId],
        cuts: &Cuts,
        parts: impl FnOnce(&[BodyId]) -> Vec<Part>,
    ) {
        let has_same_parts = self.made_of.as_deref() == Some(bodies);
        if has_same_parts && self.cut_from.0 == *cuts && self.cut_from.1 == self.scope {
            return;
        }
        if !has_same_parts {
            self.parts = parts(bodies);
            self.made_of = Some(bodies.to_vec());
        }
        self.cut_from = (cuts.clone(), self.scope);
        let groups = grouped(&self.parts, cuts).into_iter();
        let jobs = groups.map(|group| Job::of(group, cuts, self.scope));
        let jobs: Vec<_> = jobs.collect();
        if jobs == self.wanted {
            return;
        }
        self.wanted = jobs;
        if self.running.is_none() {
            self.start();
        }
    }

    /// Takes in what is finished, and reports whether there was anything.
    pub fn take(&mut self) -> bool {
        let Some(running) = &self.running else {
            return false;
        };
        match running.try_recv() {
            Ok(plans) => self.plans = plans,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                log::error!("Cut list could not be worked out");
                self.running = None;
                return false;
            }
        }
        self.running = None;
        if !self.is_up_to_date() {
            self.start();
        }
        true
    }

    /// Works out what is wanted, but for what is known already.
    fn start(&mut self) {
        let jobs = self.wanted.iter();
        let jobs = jobs.map(|job| (job.clone(), Plan::at_once(job, &self.plans)));
        let jobs: Vec<_> = jobs.collect();
        let is_known = jobs.iter().all(|(_, known)| known.is_some());
        let work = move || {
            let plans = jobs.into_iter();
            let plans = plans.map(|(job, known)| known.unwrap_or_else(|| Plan::of(job)));
            plans.collect()
        };
        if is_known {
            self.plans = work();
            return;
        }
        let (outbox, inbox) = bounded(1);
        let wake = Arc::clone(&self.wake);
        let work = move || {
            // The app may have closed meanwhile.
            let _ = outbox.send(work());
            wake();
        };
        match thread::Builder::new().name("cut list".into()).spawn(work) {
            Ok(_) => self.running = Some(inbox),
            Err(error) => log::error!(error:%; "Cut list thread could not be started"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use glam::{DVec2, DVec3};

    use super::super::kind::Kind;
    use super::super::stock::whole;
    use super::*;
    use crate::viewport::axes::Axis;
    use crate::viewport::finish::Material;

    const OAK: Kind = Kind {
        material: Some(Material::Oak),
        thickness: 18.0,
        across: None,
    };

    struct Rig {
        list: CutList,
        cuts: Cuts,
        woken: Receiver<()>,
        looked_up: usize,
        width: f64,
    }

    impl Rig {
        fn new() -> Self {
            let (wake, woken) = crossbeam_channel::unbounded();
            let mut cuts = Cuts::default();
            let mut sheets = cuts.supply_of(OAK);
            sheets.add_own();
            sheets.own[0].size = DVec2::new(2440.0, 1220.0);
            sheets.own[0].in_stock = 0;
            cuts.change(sheets);
            Self {
                list: CutList::new(move || wake.send(()).expect("still there")),
                cuts,
                woken,
                looked_up: 0,
                width: 300.0,
            }
        }

        /// A shelf for each number, all of the same size.
        fn follow(&mut self, bodies: &[u32]) {
            let bodies: Vec<_> = bodies.iter().map(|body| BodyId(*body)).collect();
            let (width, looked_up) = (self.width, &mut self.looked_up);
            self.list.follow(&bodies, &self.cuts, |bodies| {
                *looked_up += 1;
                let shelf = |&body| Part {
                    at: Whereabouts { body, board: None },
                    name: format!("Shelf {}", body.0),
                    size: DVec3::new(800.0, width, 18.0),
                    round_about: None,
                    made_of: Some((Material::Oak, Axis::X)),
                };
                bodies.iter().map(shelf).collect()
            });
        }

        fn wait(&mut self) {
            let soon = Duration::from_secs(20);
            self.woken.recv_timeout(soon).expect("an answer");
            assert!(self.list.take());
        }

        fn drawings(&self) -> Vec<Drawing<'_>> {
            let plan = &self.list.plans()[0];
            plan.drawings(&self.cuts.supply_of(plan.group.kind))
        }

        fn names(&self) -> Vec<&str> {
            let drawings = self.drawings().into_iter();
            let parts = drawings.flat_map(|own| own.cuts).flat_map(|cut| cut.parts);
            parts.map(|(_, name)| name).collect()
        }
    }

    #[test]
    fn what_is_needed_is_counted_by_size() {
        let mut rig = Rig::new();
        rig.width = 1200.0;
        rig.follow(&[1, 2, 3, 4, 5, 6, 7]);
        rig.wait();
        let plywood = Size::new(2_440_000, 1_220_000);
        // Three of these go on each.
        let needed = |from_stock, bought| Needed {
            size: plywood,
            from_stock,
            bought,
        };
        assert_eq!(rig.list.plans()[0].needed(), [needed(0, 3)]);

        for (count, expected) in [(1, needed(1, 2)), (5, needed(3, 0))] {
            let mut sheets = rig.cuts.supply_of(OAK);
            sheets.own[0].in_stock = count;
            rig.cuts.change(sheets);
            rig.follow(&[1, 2, 3, 4, 5, 6, 7]);
            rig.wait();
            assert_eq!(rig.list.plans()[0].needed(), [expected]);
        }
    }

    #[test]
    fn lengths_that_are_cut_alike_share_one_drawing() {
        let mut rig = Rig::new();
        rig.width = 60.0;
        rig.follow(&[1, 2, 3, 4, 5]);
        rig.wait();
        let kind = rig.list.plans()[0].group.kind;
        assert!(kind.is_length());
        let mut supply = rig.cuts.supply_of(kind);
        supply.add_own();
        supply.own[0].size.x = 1700.0;
        rig.cuts.change(supply);
        rig.follow(&[1, 2, 3, 4, 5]);
        rig.wait();
        // Two of them on each length, and the last one alone.
        let plan = &rig.list.plans()[0];
        let drawings = rig.drawings();
        let found = drawings.iter().map(|own| (own.count, own.cuts.len()));
        assert_eq!(found.collect::<Vec<_>>(), [(2, 2), (1, 1), (1, 0)]);
        assert_eq!(drawings[0].cuts[0].parts.len(), 2);
        assert_eq!(plan.needed()[0].bought, 3);
        assert_eq!(rig.names().len(), 5);
    }

    #[test]
    fn the_list_is_worked_out_again_only_when_something_about_it_changes() {
        let mut rig = Rig::new();
        rig.follow(&[1, 2]);
        assert!(rig.list.plans().is_empty() && !rig.list.is_empty());
        rig.wait();
        assert_eq!(rig.names(), ["Shelf 1", "Shelf 2"]);
        rig.follow(&[1, 2]);
        assert!(rig.list.running.is_none());
        assert_eq!(rig.looked_up, 1);
        // Two others of the same size go in the same places.
        rig.follow(&[3, 4]);
        assert!(rig.list.running.is_none());
        assert_eq!(rig.names(), ["Shelf 3", "Shelf 4"]);

        rig.width = 1300.0;
        rig.list.outdate();
        rig.follow(&[3, 4]);
        // The blade changes before that is done, so it is all done again.
        rig.cuts.blade = 5.0;
        rig.follow(&[3, 4]);
        rig.wait();
        rig.wait();
        let [plan] = rig.list.plans() else {
            panic!("one group");
        };
        assert_eq!(plan.stock.blade, 5000);
        assert_eq!(plan.left_out(0), Some((2, Reason::AgainstGrain)));
        assert!(!rig.list.take(), "nothing more to come");

        // Unless the grain does not matter.
        let mut sheets = rig.cuts.supply_of(OAK);
        sheets.keep_grain = false;
        rig.cuts.change(sheets);
        rig.follow(&[3, 4]);
        rig.wait();
        assert_eq!(rig.list.plans()[0].left_out(0), None);
        assert_eq!(rig.names(), ["Shelf 3", "Shelf 4"]);

        rig.follow(&[]);
        assert!(rig.list.is_empty() && rig.list.plans().is_empty());
    }

    const PLYWOOD: Size = Size::new(2_440_000, 1_220_000);

    #[test]
    fn whatever_is_not_cut_into_is_drawn_blank() {
        let mut rig = Rig::new();
        // How many there are, how many to draw, and what is drawn blank: whether that would be bought,
        // how many, and whether they are only there to move something to.
        for (in_stock, number, blank) in [
            (0, 1, (true, 1, true)),
            (0, 3, (true, 2, false)),
            (1, 1, (true, 1, true)),
            (5, 0, (false, 1, true)),
            (5, 2, (false, 1, false)),
            (1, 3, (true, 2, false)),
        ] {
            let mut sheets = rig.cuts.supply_of(OAK);
            (sheets.own[0].in_stock, sheets.own[0].number) = (in_stock, number);
            rig.cuts.change(sheets);
            rig.follow(&[1, 2]);
            if rig.list.running.is_some() {
                rig.wait();
            }
            let drawings = rig.drawings();
            assert!(!drawings[0].is_blank());
            let found = drawings[1..].iter();
            assert!(found.clone().all(Drawing::is_blank));
            let found = found.map(|own| (own.sheet.is_bought, own.count, own.is_extra));
            assert_eq!(found.collect::<Vec<_>>(), [blank], "{in_stock}, {number}");
        }
    }

    #[test]
    fn a_part_is_moved_and_the_others_stay_until_that_is_dropped() {
        let mut rig = Rig::new();
        let shelves = [1, 2, 3];
        rig.follow(&shelves);
        rig.wait();
        let before = rig.list.plans()[0].clone();
        let first = |rig: &Rig| rig.drawings()[0].cuts[0].parts[0].0;
        let part = first(&rig);
        let another = Target::Another(PLYWOOD);
        let place = before.spot_for(part, another, Size::new(9_000, 9_000));
        let place = place.expect("nothing else is there");
        assert_eq!(place.at, Size::default());

        let by_hand = |rig: &mut Rig, by_hand: Option<Arrangement>| {
            let mut sheets = rig.cuts.supply_of(OAK);
            sheets.by_hand = by_hand;
            rig.cuts.change(sheets);
            rig.follow(&shelves);
        };
        by_hand(&mut rig, Some(before.with_moved(part, another, place)));
        assert!(rig.list.running.is_none(), "it is there at once");
        let plan = rig.list.plans()[0].clone();
        let drawings = rig.drawings();
        let names = |index: usize| {
            let cuts = drawings[index].cuts.iter();
            let names = cuts.map(|cut| (cut.parts[0].1, cut.place.at, cut.is_moved));
            names.collect::<Vec<_>>()
        };
        // The very one that was moved, though all of them are the same size.
        assert_eq!(names(1), [("Shelf 1", Size::default(), true)]);
        let stayed = before.drawings(&rig.cuts.supply_of(OAK))[0].cuts[1..].to_vec();
        let stayed = stayed
            .iter()
            .map(|cut| (cut.parts[0].1, cut.place.at, false));
        assert_eq!(names(0), stayed.collect::<Vec<_>>());
        assert_eq!(plan.needed()[0].bought, 2);
        assert_eq!(plan.moved, [part]);

        // It still fits on a blank sheet with a little trimmed off, but not with so much.
        for (trim, expected) in [(20.0, Ok(Size::default())), (500.0, Err(Reason::TooWide))] {
            let mut trimmed = plan.clone();
            trimmed.stock.piles[0].trim = Size::new(whole(trim), whole(trim));
            let spot = trimmed.spot_for(part, another, Size::default());
            assert_eq!(spot.map(|place| place.at), expected, "{trim}");
        }

        // Back to where it came from, after which the other sheet is not needed.
        let back = Target::Used(0);
        let place = plan.spot_for(part, back, Size::default()).expect("room");
        by_hand(&mut rig, Some(plan.with_moved(part, back, place)));
        assert_eq!(rig.list.plans()[0].needed()[0].bought, 1);

        // With only some of the parts there is nothing to go by.
        rig.list.scope = Scope::Selected;
        rig.follow(&shelves);
        rig.wait();
        assert!(!rig.list.plans()[0].is_by_hand());
        rig.list.scope = Scope::All;
        rig.follow(&shelves);
        assert!(rig.list.plans()[0].is_by_hand());
        by_hand(&mut rig, None);
        rig.wait();
        assert_eq!(rig.list.plans()[0], before);
    }

    #[test]
    fn a_part_that_does_not_fit_says_why() {
        let mut rig = Rig::new();
        rig.width = 1200.0;
        rig.follow(&[1, 2, 3, 4]);
        rig.wait();
        let plan = &rig.list.plans()[0];
        let last = rig.drawings()[1].cuts[0].parts[0].0;
        for (target, reason) in [
            (Target::Used(0), Reason::NoRoom),
            (
                Target::Another(Size::new(700_000, 1_220_000)),
                Reason::TooLong,
            ),
            (
                Target::Another(Size::new(2_440_000, 600_000)),
                Reason::TooWide,
            ),
        ] {
            let found = plan.spot_for(last, target, Size::default());
            assert_eq!(found, Err(reason));
        }
    }
}
