//! Cutting others with the body selected, from asking for that until it is done or given up.

use crate::kernel::protocol::{
    Bite, BodyId, CutChecked, CutOut, CutPlan, CutSite, KernelCommand, KernelResult,
};
use crate::viewport::picking::Ray;

/// How near to where a body is hit its board has to be, in millimetres, and as a share of how far away
/// that is. Meshes are in single precision.
const TOUCHING: (f64, f64) = (0.01, 1e-5);

/// How to go about it, as chosen so far.
#[derive(Clone, Debug, Default, PartialEq)]
struct Choices {
    /// Whether the cutter stays there.
    keeps: bool,
    /// How much room to leave on each side of it then, in millimetres.
    clearance: f64,
    left_out: Vec<CutSite>,
}

/// What came of asking for a cut.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// The cutter was used up, and only this body was cut.
    Cut(BodyId),
    /// It was not possible with this cutter, and why.
    Refused(BodyId, String),
}

#[derive(Debug, Default)]
pub struct Carver {
    cutter: Option<BodyId>,
    choices: Choices,
    /// What the kernel was last asked about, unless something may have changed since.
    asked: Option<CutPlan>,
    is_waiting: bool,
    /// Whether to cut as soon as it is known that that is possible.
    is_asked_for: bool,
    /// The last answer, which stays until the next one so that nothing flickers.
    found: Option<Box<CutChecked>>,
    /// Why there was no answer to that.
    failure: Option<String>,
    /// The cutter that is being used up, and the only body that it cuts.
    cutting: Option<(BodyId, BodyId)>,
}

impl Carver {
    /// Follows which body would do the cutting, and works out what to ask of the kernel about that, if
    /// anything. It is asked one thing at a time, however fast somebody types.
    pub fn follow(&mut self, cutter: Option<BodyId>) -> Option<KernelCommand> {
        if self.cutter != cutter {
            self.cutter = cutter;
            self.choices = Choices::default();
            self.is_asked_for = false;
            self.asked = None;
            self.found = None;
            self.failure = None;
        }
        let plan = self.plan()?;
        if self.is_waiting || self.asked.as_ref() == Some(&plan) {
            return None;
        }
        self.is_waiting = true;
        self.asked = Some(plan.clone());
        Some(KernelCommand::CheckCut(plan))
    }

    fn plan(&self) -> Option<CutPlan> {
        Some(CutPlan {
            cutter: self.cutter?,
            clearance: self.clearance(),
            left_out: self.choices.left_out.clone(),
        })
    }

    /// Goes about it some other way, which has to be asked for anew.
    fn choose(&mut self, choices: Choices) {
        if self.choices != choices {
            self.is_asked_for = false;
        }
        self.choices = choices;
    }

    /// Takes note of what the kernel has done, and says what came of a cut.
    pub fn hear(&mut self, result: &KernelResult) -> Option<Outcome> {
        match result {
            KernelResult::CutChecked(checked) => {
                self.is_waiting = false;
                if self.asked.as_ref() == Some(&checked.plan) {
                    self.found = Some(checked.clone());
                    self.failure = None;
                }
            }
            KernelResult::KernelError {
                command: "CheckCut",
                message,
                ..
            } => {
                self.is_waiting = false;
                if self.asked.is_some() {
                    self.failure = Some(message.clone());
                }
            }
            KernelResult::KernelError {
                command: "CutWith",
                body: Some(body),
                message,
            } => {
                self.cutting = None;
                return Some(Outcome::Refused(*body, message.clone()));
            }
            KernelResult::Rebuilt { removed, .. } => {
                self.is_asked_for = false;
                self.asked = None;
                let cutting = self.cutting.take_if(|(cutter, _)| removed.contains(cutter));
                return cutting.map(|(_, cut)| Outcome::Cut(cut));
            }
            KernelResult::MeshUpdate { .. } | KernelResult::BodyDeleted { .. } => self.asked = None,
            _ => {}
        }
        None
    }

    /// All that the cutter overlaps, whether it is left out or not.
    pub fn bites(&self) -> &[Bite] {
        self.found.as_ref().map_or(&[], |found| &found.bites)
    }

    /// Those that are to be cut.
    pub fn wanted(&self) -> impl Iterator<Item = &Bite> {
        let left_out = &self.choices.left_out;
        let bites = self.bites().iter();
        bites.filter(|bite| !left_out.contains(&bite.site))
    }

    /// Whether it is still to be found out what there is to cut.
    pub fn is_unsure(&self) -> bool {
        self.found.is_none() && self.failure.is_none()
    }

    /// The first body that could not be cut, unless it is about all of them, and why.
    pub fn refused(&self) -> Option<(Option<BodyId>, &str)> {
        if let Some(reason) = &self.failure {
            return Some((None, reason));
        }
        let (body, reason) = self.found.as_ref()?.refused.as_ref()?;
        Some((Some(*body), reason))
    }

    pub fn keeps(&self) -> bool {
        self.choices.keeps
    }

    pub fn set_keeps(&mut self, keeps: bool) {
        let choices = self.choices.clone();
        self.choose(Choices { keeps, ..choices });
    }

    /// How much room to leave on each side of the cutter, if that stays there.
    pub fn clearance(&self) -> Option<f64> {
        self.choices.keeps.then_some(self.choices.clearance)
    }

    pub fn set_clearance(&mut self, clearance: f64) {
        self.choose(Choices {
            clearance,
            ..self.choices.clone()
        });
    }

    /// Leaves something out, or puts it back.
    pub fn toggle(&mut self, site: CutSite) {
        let mut choices = self.choices.clone();
        let left_out = &mut choices.left_out;
        let before = left_out.len();
        left_out.retain(|other| *other != site);
        if left_out.len() == before {
            left_out.push(site);
        }
        self.choose(choices);
    }

    /// What there is to cut where a ray meets a body at a distance. Of one that was merged that is the
    /// board there, if the cutter reaches it.
    pub fn under(&self, body: BodyId, ray: Ray, distance: f64) -> Option<&Bite> {
        let reach = distance * TOUCHING.1 + TOUCHING.0;
        self.bites()
            .iter()
            .filter(|bite| bite.site.body == body)
            .find(|bite| {
                let hits = bite.meshes.iter().filter_map(|mesh| mesh.nearest_to(ray));
                let mut hits = hits.map(|hit| (hit - distance).abs());
                bite.site.board.is_none() || hits.any(|off| off <= reach)
            })
    }

    /// Whether the kernel has said all there is to say of what is chosen now.
    fn is_settled(&self) -> bool {
        !self.is_waiting && self.asked.is_some() && self.asked == self.plan()
    }

    /// Whether nothing speaks against cutting, as far as that is known.
    pub fn may_cut(&self) -> bool {
        let is_refused = self.is_settled() && self.refused().is_some();
        !is_refused && self.wanted().next().is_some()
    }

    /// Has the cut made as soon as it is known to be possible, unless anything else is chosen before.
    pub fn ask(&mut self) {
        self.is_asked_for = true;
    }

    /// Works out what to ask of the kernel to make the cut that was asked for, once it is known to be
    /// possible.
    pub fn cut(&mut self) -> Option<KernelCommand> {
        if !self.is_asked_for || !self.is_settled() {
            return None;
        }
        self.is_asked_for = false;
        let cutter = self.cutter.filter(|_| self.may_cut())?;
        let from: Vec<_> = self.wanted().map(|bite| bite.site).collect();
        let clearance = self.clearance();
        let first = from.first()?.body;
        let is_only_one = from.iter().all(|site| site.body == first);
        self.cutting = (clearance.is_none() && is_only_one).then_some((cutter, first));
        Some(KernelCommand::CutWith(CutOut {
            cutter,
            from,
            clearance,
            drawn: None,
            is_separate: false,
            reshaped: Vec::new(),
            rows: Vec::new(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use glam::DVec3;

    use super::*;
    use crate::kernel::protocol::{BoardRef, PartId, StepId};
    use crate::shape_maker::Placed;

    const DRILL: BodyId = BodyId(0);
    const BOX: BodyId = BodyId(1);
    const SHELVES: BodyId = BodyId(2);

    fn board(nth: usize) -> CutSite {
        let id = PartId {
            merge: StepId(3),
            body: SHELVES,
        };
        CutSite {
            body: SHELVES,
            board: Some(BoardRef { id, nth }),
        }
    }

    const WHOLE: CutSite = CutSite {
        body: BOX,
        board: None,
    };

    /// Something 10 mm on each side, starting so far up.
    fn bite(site: CutSite, up: f64) -> Bite {
        let min = DVec3::Z * up;
        let size = DVec3::splat(10.0);
        Bite {
            site,
            named: (site.body, None),
            is_all_of_it: false,
            pieces: Vec::new(),
            is_through: true,
            outline: Vec::new(),
            meshes: vec![Placed::Box { min, size }.preview()],
        }
    }

    fn answer(command: KernelCommand, sites: &[CutSite]) -> KernelResult {
        let KernelCommand::CheckCut(plan) = command else {
            panic!("{command:?}");
        };
        let bites = sites.iter().enumerate();
        KernelResult::CutChecked(Box::new(CutChecked {
            plan,
            bites: bites
                .map(|(index, site)| bite(*site, index as f64 * 10.0))
                .collect(),
            refused: None,
        }))
    }

    /// Asks as often as there is something new to ask.
    fn settle(carver: &mut Carver, sites: &[CutSite]) {
        while let Some(command) = carver.follow(Some(DRILL)) {
            carver.hear(&answer(command, sites));
        }
    }

    fn ready(sites: &[CutSite]) -> Carver {
        let mut carver = Carver::default();
        settle(&mut carver, sites);
        carver
    }

    fn asked(carver: &mut Carver) -> Option<KernelCommand> {
        carver.ask();
        carver.cut()
    }

    fn cut_of(command: Option<KernelCommand>) -> CutOut {
        match command {
            Some(KernelCommand::CutWith(cut)) => cut,
            other => panic!("{other:?}"),
        }
    }

    fn rebuilt(removed: &[BodyId]) -> KernelResult {
        KernelResult::Rebuilt {
            updated: Vec::new(),
            removed: removed.into(),
        }
    }

    #[test]
    fn everything_that_is_overlapped_is_cut_but_for_what_is_left_out() {
        let sites = [WHOLE, board(0), board(1)];
        let mut carver = ready(&sites);
        assert_eq!(carver.wanted().count(), 3);
        carver.toggle(board(0));
        carver.ask();
        assert!(
            carver.cut().is_none(),
            "it may not be possible without that one"
        );
        settle(&mut carver, &sites);
        let mut others = ready(&sites);
        assert_eq!(cut_of(asked(&mut carver)).from, [WHOLE, board(1)]);
        for _ in 0..2 {
            others.toggle(board(0));
        }
        settle(&mut others, &sites);
        assert_eq!(cut_of(asked(&mut others)).from, sites);

        let mut none = ready(&[WHOLE]);
        none.toggle(WHOLE);
        settle(&mut none, &[WHOLE]);
        assert!(asked(&mut none).is_none() && none.bites().len() == 1);
    }

    #[test]
    fn clearance_is_only_for_a_cutter_that_stays() {
        let mut carver = ready(&[WHOLE]);
        carver.set_clearance(0.2);
        assert_eq!(carver.clearance(), None);
        carver.set_keeps(true);
        settle(&mut carver, &[WHOLE]);
        assert_eq!(cut_of(asked(&mut carver)).clearance, Some(0.2));
    }

    #[test]
    fn one_question_at_a_time_and_only_the_last_answer_counts() {
        let mut carver = ready(&[WHOLE]);
        carver.set_keeps(true);
        let first = carver.follow(Some(DRILL)).expect("something new");
        for tenths in 1..5 {
            carver.set_clearance(f64::from(tenths) / 10.0);
            assert_eq!(carver.follow(Some(DRILL)), None);
        }
        carver.hear(&answer(first, &[WHOLE]));
        carver.ask();
        assert!(carver.cut().is_none(), "that was about no clearance");
        settle(&mut carver, &[WHOLE]);
        assert_eq!(cut_of(asked(&mut carver)).clearance, Some(0.4));

        // Something changed while the answer was on its way.
        let mut carver = Carver::default();
        let question = carver.follow(Some(DRILL)).expect("asked");
        carver.hear(&rebuilt(&[]));
        carver.hear(&answer(question, &[WHOLE]));
        assert!(carver.is_unsure());
        assert!(carver.follow(Some(DRILL)).is_some());
    }

    #[test]
    fn a_cut_that_is_asked_for_too_soon_is_made_once_it_can_be() {
        let mut carver = ready(&[WHOLE]);
        carver.set_keeps(true);
        carver.set_clearance(0.2);
        assert!(carver.may_cut(), "nothing speaks against it");
        carver.ask();
        let question = carver.follow(Some(DRILL)).expect("something new");
        assert!(carver.cut().is_none(), "that is not known yet");
        carver.hear(&answer(question, &[WHOLE]));
        assert_eq!(cut_of(carver.cut()).clearance, Some(0.2));

        // Whatever is changed after that has to be asked for again, and so has what was refused.
        let mut carver = ready(&[WHOLE, board(0)]);
        carver.toggle(WHOLE);
        carver.ask();
        carver.toggle(WHOLE);
        settle(&mut carver, &[WHOLE, board(0)]);
        assert!(carver.cut().is_none());
        carver.set_keeps(true);
        carver.ask();
        let question = carver.follow(Some(DRILL)).expect("something new");
        let KernelResult::CutChecked(mut refused) = answer(question, &[WHOLE]) else {
            panic!("an answer");
        };
        refused.refused = Some((BOX, "Why.".into()));
        carver.hear(&KernelResult::CutChecked(refused));
        assert!(carver.cut().is_none() && !carver.may_cut());
        carver.set_keeps(false);
        settle(&mut carver, &[WHOLE]);
        assert!(carver.cut().is_none(), "it was asked for before that");
    }

    #[test]
    fn another_cutter_starts_afresh() {
        let mut carver = ready(&[WHOLE]);
        carver.set_keeps(true);
        carver.toggle(WHOLE);
        assert_eq!(carver.follow(None), None);
        settle(&mut carver, &[WHOLE]);
        assert!(!carver.keeps() && carver.wanted().count() == 1);
        // Giving up must not leave a cut behind for the next one.
        let mut carver = Carver::default();
        let question = carver.follow(Some(DRILL)).expect("asked");
        carver.ask();
        carver.follow(None);
        carver.hear(&answer(question, &[WHOLE]));
        settle(&mut carver, &[WHOLE]);
        assert!(carver.cut().is_none());
    }

    #[test]
    fn a_cut_is_asked_for_once_and_the_only_body_cut_is_what_to_go_on_with() {
        let mut carver = ready(&[board(0), board(1)]);
        assert!(asked(&mut carver).is_some() && carver.cut().is_none());
        let done = Some(Outcome::Cut(SHELVES));
        assert_eq!(carver.hear(&rebuilt(&[DRILL])), done);
        assert_eq!(carver.hear(&rebuilt(&[DRILL])), None);

        let mut several = ready(&[WHOLE, board(0)]);
        asked(&mut several);
        assert_eq!(several.hear(&rebuilt(&[DRILL])), None);

        let mut refused = ready(&[WHOLE]);
        asked(&mut refused);
        let failed = KernelResult::KernelError {
            body: Some(DRILL),
            command: "CutWith",
            message: "Why.".into(),
        };
        let outcome = Some(Outcome::Refused(DRILL, "Why.".into()));
        assert_eq!(refused.hear(&failed), outcome);
    }

    #[test]
    fn the_board_that_is_pointed_at_is_the_one_that_is_meant() {
        // One above the other, from 0 to 10 mm and from 10 to 20 mm.
        let carver = ready(&[board(0), board(1)]);
        let from_above = Ray {
            origin: DVec3::new(5.0, 5.0, 100.0),
            direction: DVec3::NEG_Z,
        };
        let from_below = Ray {
            origin: DVec3::new(5.0, 5.0, -100.0),
            direction: DVec3::Z,
        };
        let under = |ray, distance| {
            let bite = carver.under(SHELVES, ray, distance);
            bite.map(|bite| bite.site)
        };
        assert_eq!(under(from_above, 80.0), Some(board(1)));
        assert_eq!(under(from_below, 100.0), Some(board(0)));
        // Another board that nothing happens to is in front.
        assert_eq!(under(from_above, 70.0), None);
        // Behind a hole in the upper one.
        assert_eq!(under(from_below, 90.0), None);
        assert!(carver.under(BOX, from_above, 80.0).is_none());
    }
}
