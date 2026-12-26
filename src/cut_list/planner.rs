//! Keeps the cut list up to date, working it out on a thread of its own.

use std::sync::Arc;
use std::thread;

use crossbeam_channel::{Receiver, TryRecvError, bounded};

use super::layout::{self, Layout, Place, Reason, Size, Stock};
use super::parts::{Group, Part, Whereabouts, grouped};
use super::stock::{Cuts, Pile};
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
}

impl Job {
    fn of(group: &Group, cuts: &Cuts) -> Self {
        let sheets = cuts.sheets_for(group.material, group.thickness);
        let group = group.clone();
        Self {
            group: if sheets.keep_grain {
                group
            } else {
                group.without_grain()
            },
            stock: sheets.to_stock(cuts.blade),
        }
    }
}

/// Parts, and how to cut them.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub group: Group,
    pub stock: Stock,
    pub layout: Layout,
}

/// A part on a sheet.
#[derive(Clone, Copy, Debug)]
pub struct Cut<'a> {
    pub at: Whereabouts,
    pub name: &'a str,
    pub place: Place,
}

impl Plan {
    fn of(Job { group, stock }: Job) -> Self {
        let layout = layout::lay_out(&stock, &group.pieces());
        Self {
            group,
            stock,
            layout,
        }
    }

    /// What is on each of the sheets.
    pub fn cuts(&self) -> Vec<Vec<Cut<'_>>> {
        let mut parts: Vec<_> = self.group.rows.iter().map(|row| row.parts.iter()).collect();
        let sheets = self.layout.sheets.iter();
        let sheets = sheets.map(|sheet| {
            let cuts = sheet.pieces.iter().filter_map(|&(row, place)| {
                let (at, name) = parts[row].next()?;
                let (at, name) = (*at, name.as_str());
                Some(Cut { at, name, place })
            });
            cuts.collect()
        });
        sheets.collect()
    }

    /// Each size to buy, and how many of it.
    pub fn purchases(&self) -> Vec<(Size, usize)> {
        let mut purchases: Vec<(Size, usize)> = Vec::new();
        for sheet in self.layout.sheets.iter().filter(|sheet| sheet.is_bought) {
            match purchases.iter_mut().find(|(size, _)| *size == sheet.size) {
                Some((_, count)) => *count += 1,
                None => purchases.push((sheet.size, 1)),
            }
        }
        purchases
    }

    /// How many to buy of one size, or `None` while that is still being worked out.
    pub fn needed(&self, sheets: &Pile) -> Option<usize> {
        let size = sheets.to_size();
        let mut piles = self.stock.piles.iter();
        piles.find(|pile| pile.size == size && pile.count.is_none())?;
        let purchases = self.purchases().into_iter();
        let mut counts = purchases.filter(|(own, _)| *own == size);
        Some(counts.next().map_or(0, |(_, count)| count))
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
    groups: Vec<Group>,
    /// What those were last to be cut from.
    cut_from: Cuts,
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
            groups: Vec::new(),
            cut_from: Cuts::default(),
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

    /// Whether there is nothing to cut at all.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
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
        if has_same_parts && self.cut_from == *cuts {
            return;
        }
        if !has_same_parts {
            self.groups = grouped(parts(bodies));
            self.made_of = Some(bodies.to_vec());
        }
        self.cut_from = cuts.clone();
        let jobs = self.groups.iter().map(|group| Job::of(group, cuts));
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
        let shown = self.plans.iter().map(|plan| (&plan.group, &plan.stock));
        let wanted = self.wanted.iter().map(|job| (&job.group, &job.stock));
        if !shown.eq(wanted) {
            self.start();
        }
        true
    }

    /// Works out what is wanted, but for what is known already.
    fn start(&mut self) {
        let known = |job: &Job| {
            let pieces = job.group.pieces();
            let mut plans = self.plans.iter();
            let same = plans.find(|plan| plan.stock == job.stock && plan.group.pieces() == pieces);
            same.map(|plan| plan.layout.clone())
        };
        let jobs = self.wanted.iter().map(|job| (job.clone(), known(job)));
        let jobs: Vec<_> = jobs.collect();
        let is_known = jobs.iter().all(|(_, known)| known.is_some());
        let work = move || {
            let plans = jobs.into_iter().map(|(job, known)| match known {
                Some(layout) => Plan {
                    group: job.group,
                    stock: job.stock,
                    layout,
                },
                None => Plan::of(job),
            });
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

    use super::*;
    use crate::viewport::axes::Axis;
    use crate::viewport::finish::Material;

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
            let mut sheets = cuts.sheets_for(Some(Material::Oak), 18.0);
            sheets.add_own();
            sheets.own[0].size = DVec2::new(2440.0, 1220.0);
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

        fn names(&self) -> Vec<&str> {
            let cuts = self.list.plans()[0].cuts();
            cuts.into_iter().flatten().map(|cut| cut.name).collect()
        }
    }

    #[test]
    fn purchases_are_counted_by_size() {
        let mut rig = Rig::new();
        rig.width = 1200.0;
        rig.follow(&[1, 2, 3, 4, 5, 6, 7]);
        rig.wait();
        let plywood = Size::new(2_440_000, 1_220_000);
        // Three of these go on each.
        assert_eq!(rig.list.plans()[0].purchases(), [(plywood, 3)]);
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
        let mut sheets = rig.cuts.sheets_for(Some(Material::Oak), 18.0);
        sheets.keep_grain = false;
        rig.cuts.change(sheets);
        rig.follow(&[3, 4]);
        rig.wait();
        assert_eq!(rig.list.plans()[0].left_out(0), None);
        assert_eq!(rig.names(), ["Shelf 3", "Shelf 4"]);

        rig.follow(&[]);
        assert!(rig.list.is_empty() && rig.list.plans().is_empty());
    }
}
