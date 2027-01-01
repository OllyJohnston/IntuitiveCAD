//! Having the kernel work out what an edit would come to while it is still being made up. It is only
//! ever given one at a time, so that what is shown keeps up with the pointer.

use std::mem;

use crate::kernel::protocol::{BodyId, KernelCommand};
use crate::viewport::blends::{BlendRef, Blending};
use crate::viewport::changes::Change;
use crate::viewport::hollowing::Hollowing;

/// An edit that only the kernel can tell the outcome of.
#[derive(Clone, Debug, PartialEq)]
pub enum Trial {
    Change(BodyId, Change),
    /// Along with what was rounded or bevelled before, if that is to be changed.
    Blend(BodyId, Option<BlendRef>, Blending),
    Hollow(BodyId, Hollowing),
    /// Along with what to ask for to have a hole in the body like that.
    Hole(BodyId, Box<KernelCommand>),
}

impl Trial {
    pub fn body(&self) -> BodyId {
        match self {
            Self::Change(body, _)
            | Self::Blend(body, ..)
            | Self::Hollow(body, _)
            | Self::Hole(body, _) => *body,
        }
    }

    pub fn command(&self) -> KernelCommand {
        match self {
            Self::Change(body, change) => change.command(*body),
            Self::Blend(body, None, blending) => KernelCommand::BlendEdges {
                body: *body,
                blending: blending.clone(),
            },
            Self::Blend(body, Some(which), blending) => KernelCommand::ReblendEdges {
                body: *body,
                which: which.clone(),
                blend: blending.blend,
                size: blending.size,
            },
            Self::Hollow(body, hollowing) => KernelCommand::HollowBody {
                body: *body,
                hollowing: hollowing.clone(),
            },
            Self::Hole(_, command) => (**command).clone(),
        }
    }

    /// What it comes to in the words that changes are told in, if it does.
    pub fn changes(&self) -> Vec<Change> {
        match self {
            Self::Change(_, change) => vec![*change],
            Self::Blend(..) | Self::Hollow(..) | Self::Hole(..) => Vec::new(),
        }
    }

    /// Whether the other one is of the same thing being done, perhaps not as far.
    fn is_akin(&self, other: &Self) -> bool {
        self.body() == other.body() && mem::discriminant(self) == mem::discriminant(other)
    }
}

#[derive(Debug, Default)]
pub struct Trials {
    /// What is to be shown.
    wanted: Option<Trial>,
    /// What the kernel is working out.
    asked: Option<Trial>,
    /// The last one that it did, and whether that was possible.
    answered: Option<(Trial, bool)>,
    /// The last one that was possible.
    shown: Option<Trial>,
}

impl Trials {
    /// Takes note of what is to be shown now, and returns what to ask of the kernel for that.
    pub fn follow(&mut self, wanted: Option<Trial>) -> Option<KernelCommand> {
        let was = mem::replace(&mut self.wanted, wanted);
        let is_akin = was
            .zip(self.wanted.as_ref())
            .is_some_and(|(was, now)| was.is_akin(now));
        if !is_akin {
            self.forget();
        }
        let wanted = self.wanted.as_ref()?;
        let is_answered = self.answered.as_ref().is_some_and(|(it, _)| it == wanted);
        if self.asked.is_some() || is_answered {
            return None;
        }
        self.asked = Some(wanted.clone());
        Some(KernelCommand::Try(wanted.command().into()))
    }

    /// Takes note of an answer, and returns what it is about if that is still of any use.
    pub fn hear(&mut self, is_possible: bool) -> Option<Trial> {
        let trial = self.asked.take()?;
        let wanted = self.wanted.as_ref();
        wanted.filter(|wanted| wanted.is_akin(&trial))?;
        self.answered = Some((trial.clone(), is_possible));
        if is_possible {
            self.shown = Some(trial.clone());
        }
        Some(trial)
    }

    /// Whether this is what is shown.
    pub fn is_shown(&self, trial: &Trial) -> bool {
        self.shown.as_ref() == Some(trial)
    }

    /// Whether the last answer was that it is not possible.
    pub fn is_refused(&self) -> bool {
        matches!(self.answered, Some((_, false)))
    }

    /// Whether it is known that this is not possible, rather than something before it.
    pub fn has_refused(&self, trial: &Trial) -> bool {
        matches!(&self.answered, Some((answered, false)) if answered == trial)
    }

    /// The last change to a body that was possible, if there was any, once one after it was not.
    pub fn fallback(&self, body: BodyId) -> Option<Option<Change>> {
        let is_refused = match &self.answered {
            Some((Trial::Change(of, _), is_possible)) => *of == body && !is_possible,
            _ => false,
        };
        let shown = match &self.shown {
            Some(Trial::Change(_, change)) => Some(*change),
            _ => None,
        };
        is_refused.then_some(shown)
    }

    /// Starts afresh, as the body is not what it was.
    pub fn forget(&mut self) {
        self.answered = None;
        self.shown = None;
    }
}

#[cfg(test)]
mod tests {
    use glam::DVec3;

    use super::*;

    const BODY: BodyId = BodyId(4);

    fn trial(by: f64) -> Trial {
        Trial::Change(BODY, Change::Move(DVec3::X * by))
    }

    fn asks(trial: &Trial) -> Option<KernelCommand> {
        Some(KernelCommand::Try(trial.command().into()))
    }

    #[test]
    fn only_the_latest_is_asked_for_once_the_one_before_is_answered() {
        let mut trials = Trials::default();
        assert_eq!(trials.follow(Some(trial(1.0))), asks(&trial(1.0)));
        assert_eq!(trials.follow(Some(trial(2.0))), None);
        assert_eq!(trials.follow(Some(trial(3.0))), None);
        // It is on the way there, so it shows.
        assert_eq!(trials.hear(true), Some(trial(1.0)));
        assert!(trials.is_shown(&trial(1.0)));
        assert_eq!(trials.follow(Some(trial(3.0))), asks(&trial(3.0)));
        assert_eq!(trials.hear(true), Some(trial(3.0)));
        assert_eq!(trials.follow(Some(trial(3.0))), None, "that is known");
    }

    #[test]
    fn an_answer_that_comes_too_late_is_left_out() {
        let mut trials = Trials::default();
        let other = Trial::Change(BodyId(5), Change::Scale(2.0));
        for wanted in [None, Some(other)] {
            trials.follow(Some(trial(1.0)));
            trials.follow(wanted.clone());
            assert_eq!(trials.hear(true), None);
            assert!(!trials.is_shown(&trial(1.0)));
            let asked = trials.follow(wanted.clone());
            assert_eq!(asked, wanted.as_ref().and_then(asks));
            trials.hear(true);
        }
    }

    #[test]
    fn one_that_is_not_possible_leaves_the_last_that_was() {
        let mut trials = Trials::default();
        trials.follow(Some(trial(1.0)));
        trials.hear(true);
        assert_eq!(trials.fallback(BODY), None);
        trials.follow(Some(trial(2.0)));
        trials.hear(false);
        assert_eq!(trials.fallback(BODY), Some(Some(Change::Move(DVec3::X))));
        assert!(trials.is_refused() && trials.has_refused(&trial(2.0)));
        assert!(
            !trials.has_refused(&trial(3.0)),
            "nobody has tried that yet"
        );
        trials.follow(None);
        assert!(!trials.is_refused(), "nobody is waiting for that any more");
        trials.follow(Some(trial(2.0)));
        trials.hear(false);
        assert_eq!(trials.fallback(BODY), Some(None));
        assert_eq!(trials.fallback(BodyId(5)), None);
        // The same again, once the body is another.
        trials.forget();
        assert_eq!(trials.follow(Some(trial(2.0))), asks(&trial(2.0)));
    }
}
