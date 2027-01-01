//! Finds out whether the bodies selected together can be merged, and merges them.

use crate::kernel::protocol::{BodyId, Boolean, Fit, KernelCommand, KernelResult};

/// What is known about merging the bodies selected.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Verdict {
    /// The kernel is still working on it.
    #[default]
    Waiting,
    Fits(Fit),
    /// Why they could not be merged after all, in words for the user.
    Failed(String),
}

impl Verdict {
    pub fn can_merge(&self) -> bool {
        *self == Self::Fits(Fit::Touching)
    }
}

#[derive(Debug, Default)]
pub struct Merger {
    /// The bodies last asked about, unless one of them may have changed since.
    asked: Option<Vec<BodyId>>,
    verdict: Verdict,
}

impl Merger {
    pub fn verdict(&self) -> &Verdict {
        &self.verdict
    }

    /// Follows what is selected, and works out what to ask of the kernel about it, if anything.
    pub fn follow(&mut self, several: Option<&[BodyId]>) -> Option<KernelCommand> {
        if self.asked.as_deref() == several {
            return None;
        }
        self.verdict = Verdict::Waiting;
        self.asked = several.map(Into::into);
        let bodies = self.asked.clone()?;
        Some(KernelCommand::CheckFit { bodies })
    }

    /// Works out what to ask of the kernel to make one body of those selected, if that is possible.
    pub fn merge(&mut self) -> Option<KernelCommand> {
        let (&body, tools) = self.asked.as_ref()?.split_first()?;
        if !self.verdict.can_merge() {
            return None;
        }
        // Asking twice would be to merge bodies that are no longer there.
        self.verdict = Verdict::Waiting;
        Some(KernelCommand::BooleanOp {
            body,
            tools: tools.into(),
            operation: Boolean::Union,
        })
    }

    /// Takes note of what the kernel has done.
    pub fn hear(&mut self, result: &KernelResult) {
        match result {
            KernelResult::FitChecked { bodies, fit } if self.asked.as_ref() == Some(bodies) => {
                self.verdict = Verdict::Fits(*fit);
            }
            // Answers come in the order of the questions, so one that is still on its way may be
            // about how things were before this.
            KernelResult::MeshUpdate { .. }
            | KernelResult::BodyDeleted { .. }
            | KernelResult::Rebuilt { .. } => self.asked = None,
            KernelResult::KernelError {
                command: "BooleanOp" | "CheckFit",
                message,
                ..
            } => self.verdict = Verdict::Failed(message.clone()),
            KernelResult::KernelError { .. }
            | KernelResult::FitChecked { .. }
            | KernelResult::CutChecked(_)
            | KernelResult::BoardsFound(..)
            | KernelResult::HoleFound(..)
            | KernelResult::HollowChecked { .. }
            | KernelResult::Tried(_)
            | KernelResult::ExportComplete { .. }
            | KernelResult::ProjectOpened { .. }
            | KernelResult::ProjectGone { .. }
            | KernelResult::ProjectSaved { .. }
            | KernelResult::PartRefused { .. }
            | KernelResult::Spare(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::{DVec3, Vec3};

    use super::*;
    use crate::kernel::modeler::Modeler;

    const FIRST: BodyId = BodyId(1);
    const SECOND: BodyId = BodyId(2);
    const BOTH: Option<&[BodyId]> = Some(&[FIRST, SECOND]);

    struct Rig {
        modeler: Modeler,
        merger: Merger,
        several: Option<&'static [BodyId]>,
        /// How many times the kernel was asked how the bodies fit.
        checks: usize,
    }

    impl Rig {
        /// Two blocks with a gap between them, both selected.
        fn new(gap: f64) -> Self {
            let mut rig = Self {
                modeler: Modeler::default(),
                merger: Merger::default(),
                several: None,
                checks: 0,
            };
            for (body, x) in [(FIRST, 0.0), (SECOND, 20.0 + gap)] {
                rig.send(KernelCommand::CreateBox {
                    body,
                    min: DVec3::X * x,
                    size: DVec3::splat(20.0),
                    color: Vec3::ONE,
                });
            }
            rig.select(BOTH);
            rig
        }

        fn send(&mut self, command: KernelCommand) {
            let result = self.modeler.execute(command);
            self.merger.hear(&result);
            self.draw();
        }

        /// A few frames.
        fn draw(&mut self) {
            for _ in 0..3 {
                if let Some(check) = self.merger.follow(self.several) {
                    self.checks += 1;
                    assert_eq!(*self.merger.verdict(), Verdict::Waiting);
                    let result = self.modeler.execute(check);
                    self.merger.hear(&result);
                }
            }
        }

        fn select(&mut self, several: Option<&'static [BodyId]>) {
            self.several = several;
            self.draw();
        }

        fn slide(&mut self, by: f64) {
            let by = DVec3::X * by;
            self.send(KernelCommand::MoveBody { body: SECOND, by });
        }
    }

    #[test]
    fn bodies_are_checked_once_and_again_only_after_a_change() {
        let mut rig = Rig::new(2.0);
        assert_eq!(*rig.merger.verdict(), Verdict::Fits(Fit::Apart(2.0)));
        assert_eq!(rig.merger.merge(), None);
        assert_eq!(rig.checks, 1);
        rig.slide(-2.0);
        assert_eq!(*rig.merger.verdict(), Verdict::Fits(Fit::Touching));
        rig.send(KernelCommand::Undo);
        assert_eq!(*rig.merger.verdict(), Verdict::Fits(Fit::Apart(2.0)));
        assert_eq!(rig.checks, 3);
        rig.select(None);
        assert_eq!(rig.merger.merge(), None);
        assert_eq!(rig.checks, 3);
    }

    #[test]
    fn an_answer_from_before_a_change_does_not_last() {
        let mut rig = Rig::new(2.0);
        rig.several = Some(&[SECOND, FIRST]);
        let check = rig.merger.follow(rig.several).expect("a new choice");
        let late = rig.modeler.execute(check);
        let by = DVec3::X * -2.0;
        let moved = KernelCommand::MoveBody { body: SECOND, by };
        let moved = rig.modeler.execute(moved);
        for result in [late, moved] {
            rig.merger.hear(&result);
        }
        rig.draw();
        assert_eq!(*rig.merger.verdict(), Verdict::Fits(Fit::Touching));
    }

    #[test]
    fn an_answer_about_other_bodies_is_ignored() {
        let mut rig = Rig::new(2.0);
        rig.merger.follow(Some(&[SECOND, FIRST]));
        rig.merger.hear(&KernelResult::FitChecked {
            bodies: vec![FIRST, SECOND],
            fit: Fit::Touching,
        });
        assert_eq!(*rig.merger.verdict(), Verdict::Waiting);
    }

    #[test]
    fn touching_bodies_merge_into_the_first_and_only_once() {
        let mut rig = Rig::new(0.0);
        let merge = rig.merger.merge().expect("they touch");
        assert_eq!((merge.body(), merge.tools()), (Some(FIRST), &[SECOND][..]));
        assert_eq!(rig.merger.merge(), None, "pressed twice");
        assert!(matches!(
            rig.modeler.execute(merge),
            KernelResult::MeshUpdate { .. }
        ));
    }

    #[test]
    fn a_reason_not_to_merge_stays_until_something_changes() {
        let mut rig = Rig::new(0.0);
        rig.merger.merge();
        let gone = KernelCommand::BooleanOp {
            body: FIRST,
            tools: vec![BodyId(77)],
            operation: Boolean::Union,
        };
        rig.send(gone);
        assert!(matches!(rig.merger.verdict(), Verdict::Failed(_)));
        rig.slide(5.0);
        assert_eq!(*rig.merger.verdict(), Verdict::Fits(Fit::Apart(5.0)));
        rig.select(Some(&[FIRST, BodyId(77)]));
        assert!(matches!(rig.merger.verdict(), Verdict::Failed(_)));
    }
}
