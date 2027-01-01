//! Saves the objects, or the cut list for them, in a file for something other than this app.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::kernel::protocol::{BodyId, KernelCommand, KernelResult};
use crate::project::Notice;

/// How long to say that it is saved.
const SAID_FOR: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    Step,
    Stl,
    #[default]
    CutList,
}

impl Format {
    /// What such files are, and what their names end with.
    pub fn files(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::Step => ("STEP file", &["step", "stp"]),
            Self::Stl => ("STL file", &["stl"]),
            Self::CutList => ("PDF document", &["pdf"]),
        }
    }

    /// The file that was chosen, with an ending if it was given none.
    pub fn with_ending(self, mut path: PathBuf) -> PathBuf {
        let (_, endings) = self.files();
        let own = path.extension();
        let has_ending =
            own.is_some_and(|own| endings.iter().any(|it| own.eq_ignore_ascii_case(it)));
        if !has_ending {
            path.add_extension(endings[0]);
        }
        path
    }

    /// Has the kernel put these in a file, unless it has no part in this.
    pub fn command(self, bodies: Vec<BodyId>, path: PathBuf) -> Option<KernelCommand> {
        match self {
            Self::Step => Some(KernelCommand::ExportStep { bodies, path }),
            Self::Stl => Some(KernelCommand::ExportStl { bodies, path }),
            Self::CutList => None,
        }
    }
}

/// What came of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The user would rather not after all.
    NotChosen,
    /// Under this name.
    Saved(String),
    Failed {
        what: String,
        why: String,
    },
}

impl Outcome {
    /// The file of this name could not be saved.
    pub fn failed(name: &str, why: String) -> Self {
        let what = format!("{name} could not be saved");
        Self::Failed { what, why }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Idle,
    /// Until the cut list is worked out.
    Wanted,
    /// Nothing else can be done until this is over.
    Choosing,
    /// The kernel is at work on the file of this name.
    Writing(String),
    Saved {
        name: String,
        until: Instant,
    },
    Failed {
        what: String,
        why: String,
    },
}

/// How far that has got.
#[derive(Debug, Default)]
pub struct Export {
    format: Format,
    stage: Stage,
}

impl Export {
    pub fn format(&self) -> Format {
        self.format
    }

    /// Whether one is still on its way, before which there cannot be another.
    pub fn is_busy(&self) -> bool {
        matches!(
            self.stage,
            Stage::Wanted | Stage::Choosing | Stage::Writing(_)
        )
    }

    /// Asks for one, and returns whether the file can be chosen at once. The cut list first has to be
    /// worked out.
    pub fn ask(&mut self, format: Format) -> bool {
        if self.is_busy() {
            return false;
        }
        self.format = format;
        let waits = format == Format::CutList;
        self.stage = if waits {
            Stage::Wanted
        } else {
            Stage::Choosing
        };
        !waits
    }

    /// Whether it waits for the cut list to be worked out.
    pub fn is_waiting(&self) -> bool {
        self.stage == Stage::Wanted
    }

    /// Forgets about a cut list that is not there yet, as it would be of another project.
    pub fn never_mind(&mut self) {
        if self.is_waiting() {
            self.stage = Stage::Idle;
        }
    }

    /// Goes on to choosing the file now that the cut list is there.
    pub fn go_on(&mut self) {
        self.stage = Stage::Choosing;
    }

    /// The kernel is about to put it in this file.
    pub fn write(&mut self, path: &Path) {
        self.stage = Stage::Writing(name_of(path));
    }

    pub fn hear(&mut self, outcome: Outcome, now: Instant) {
        self.stage = match outcome {
            Outcome::NotChosen => Stage::Idle,
            Outcome::Saved(name) => Stage::Saved {
                name,
                until: now + SAID_FOR,
            },
            Outcome::Failed { what, why } => Stage::Failed { what, why },
        };
    }

    pub fn hear_kernel(&mut self, result: &KernelResult, now: Instant) {
        let Stage::Writing(name) = &self.stage else {
            return;
        };
        let outcome = match result {
            KernelResult::ExportComplete { path } => Outcome::Saved(name_of(path)),
            KernelResult::KernelError {
                command: "ExportStep" | "ExportStl",
                message,
                ..
            } => Outcome::failed(name, message.clone()),
            _ => return,
        };
        self.hear(outcome, now);
    }

    pub fn notice(&self) -> Option<Notice> {
        match &self.stage {
            Stage::Choosing => Some(Notice::Wait),
            Stage::Failed { what, why } => Some(Notice::Failure {
                what: what.clone(),
                why: why.clone(),
            }),
            _ => None,
        }
    }

    /// Goes on from [`Notice::Failure`].
    pub fn dismiss(&mut self) {
        if matches!(self.stage, Stage::Failed { .. }) {
            self.stage = Stage::Idle;
        }
    }

    /// What to say about it, and for how much longer if that is not for good.
    pub fn message(&self, now: Instant) -> Option<(String, Option<Duration>)> {
        match &self.stage {
            Stage::Wanted => Some(("Working it out…".into(), None)),
            Stage::Writing(name) => Some((format!("Saving {name}…"), None)),
            Stage::Saved { name, until } => {
                let left = until.checked_duration_since(now);
                let left = left.filter(|left| !left.is_zero())?;
                Some((format!("Saved as {name}"), Some(left)))
            }
            _ => None,
        }
    }
}

/// All of the name of a file, with its ending.
pub fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODIES: [BodyId; 2] = [BodyId(1), BodyId(4)];

    fn full() -> String {
        "The disk is full.".into()
    }

    #[test]
    fn it_waits_for_the_cut_list_and_then_says_how_it_went() {
        let now = Instant::now();
        let mut export = Export::default();
        assert!(!export.is_waiting());
        assert!(!export.ask(Format::CutList), "there is no list yet");
        assert!(export.is_waiting() && export.is_busy());
        assert!(export.message(now).is_some() && export.notice().is_none());
        export.never_mind();
        assert!(!export.is_busy());
        export.ask(Format::CutList);
        export.go_on();
        export.never_mind();
        assert!(!export.is_waiting());
        assert_eq!(export.notice(), Some(Notice::Wait));

        export.hear(Outcome::Saved("Bookcase.pdf".into()), now);
        assert_eq!(export.notice(), None);
        let said = Some(("Saved as Bookcase.pdf".into(), Some(SAID_FOR)));
        assert_eq!(export.message(now), said);
        assert_eq!(export.message(now + SAID_FOR), None);

        export.hear(Outcome::failed("Bookcase.pdf", full()), now);
        let failure = Notice::Failure {
            what: "Bookcase.pdf could not be saved".into(),
            why: full(),
        };
        assert_eq!(export.notice(), Some(failure));
        export.dismiss();
        assert_eq!(export.notice(), None);
    }

    #[test]
    fn the_kernel_saves_the_objects_while_work_goes_on() {
        let now = Instant::now();
        let path = PathBuf::from("C:/Work/Bookcase.step");
        let done = KernelResult::ExportComplete { path: path.clone() };
        let failed = KernelResult::KernelError {
            body: None,
            command: "ExportStep",
            message: full(),
        };
        let mut export = Export::default();
        assert!(export.ask(Format::Step));
        assert_eq!(export.notice(), Some(Notice::Wait), "for the file");
        assert!(!export.ask(Format::Stl), "one at a time");
        export.write(&path);
        assert!(export.is_busy() && export.notice().is_none());
        assert_eq!(
            export.message(now),
            Some(("Saving Bookcase.step…".into(), None))
        );
        export.hear_kernel(&KernelResult::BodyDeleted { body: BODIES[0] }, now);
        assert!(export.is_busy());
        export.hear_kernel(&done, now);
        assert!(!export.is_busy());
        assert!(
            export
                .message(now)
                .is_some_and(|(said, _)| said == "Saved as Bookcase.step")
        );

        export.ask(Format::Step);
        export.write(&path);
        export.hear_kernel(&failed, now);
        assert!(matches!(
            export.notice(),
            Some(Notice::Failure { what, why })
                if what == "Bookcase.step could not be saved" && why == full()
        ));
        export.ask(Format::Stl);
        export.hear(Outcome::NotChosen, now);
        assert!(!export.is_busy() && export.message(now).is_none());
    }

    #[test]
    fn each_kind_of_file_has_an_ending_of_its_own() {
        for (format, chosen, expected) in [
            (Format::Step, "Shelf v1.2", "Shelf v1.2.step"),
            (Format::Step, "Shelf.STP", "Shelf.STP"),
            (Format::Stl, "Shelf.step", "Shelf.step.stl"),
            (Format::CutList, "Shelf", "Shelf.pdf"),
        ] {
            assert_eq!(format.with_ending(chosen.into()), Path::new(expected));
        }
        let path = PathBuf::from("Shelf.stl");
        let command = Format::Stl.command(BODIES.into(), path.clone());
        let bodies = BODIES.into();
        assert_eq!(command, Some(KernelCommand::ExportStl { bodies, path }));
    }
}
