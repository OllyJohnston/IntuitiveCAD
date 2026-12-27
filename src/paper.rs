//! Puts the cut list in a PDF file where the user wants it, and opens that.

use std::env;
use std::os::windows::process::CommandExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::cut_list::pages::Handout;
use crate::files::{replace, trouble};
use crate::pdf::{self, Fonts};
use crate::project::Notice;

pub const PDF_FILES: (&str, &[&str]) = ("PDF document", &["pdf"]);
const ENDING: &str = "pdf";
/// How long to say that it is saved.
const SAID_FOR: Duration = Duration::from_secs(8);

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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Idle,
    /// Until the cut list is worked out.
    Wanted,
    Working,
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
pub struct Paper {
    stage: Stage,
}

impl Paper {
    pub fn ask(&mut self) {
        if self.stage != Stage::Working {
            self.stage = Stage::Wanted;
        }
    }

    /// Whether it is time to start, which it then is no more.
    pub fn starts(&mut self, is_worked_out: bool) -> bool {
        let starts = is_worked_out && self.stage == Stage::Wanted;
        if starts {
            self.stage = Stage::Working;
        }
        starts
    }

    /// Forgets what was asked for if nothing has come of it yet.
    pub fn never_mind(&mut self) {
        if self.stage == Stage::Wanted {
            self.stage = Stage::Idle;
        }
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

    pub fn notice(&self) -> Option<Notice> {
        match &self.stage {
            Stage::Working => Some(Notice::Wait),
            Stage::Failed { what, why } => Some(Notice::Failure {
                what: what.clone(),
                why: why.clone(),
            }),
            Stage::Idle | Stage::Wanted | Stage::Saved { .. } => None,
        }
    }

    /// Goes on from [`Notice::Failure`].
    pub fn dismiss(&mut self) {
        if matches!(self.stage, Stage::Failed { .. }) {
            self.stage = Stage::Idle;
        }
    }

    /// What to say next to the button, and for how much longer if that is not for good.
    pub fn message(&self, now: Instant) -> Option<(String, Option<Duration>)> {
        match &self.stage {
            Stage::Wanted => Some(("Working it out…".into(), None)),
            Stage::Saved { name, until } => {
                let left = until.checked_duration_since(now);
                let left = left.filter(|left| !left.is_zero())?;
                Some((format!("Saved as {name}"), Some(left)))
            }
            _ => None,
        }
    }
}

/// Saves it in a file, if any is `chosen`, and has that opened with `open`. This takes a moment.
pub fn save(handout: &Handout, chosen: Option<PathBuf>, open: impl FnOnce(&Path)) -> Outcome {
    let Some(mut path) = chosen else {
        return Outcome::NotChosen;
    };
    let has_ending = path
        .extension()
        .is_some_and(|own| own.eq_ignore_ascii_case(ENDING));
    if !has_ending {
        path.add_extension(ENDING);
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let failed = |why| Outcome::Failed {
        what: format!("{name} could not be saved"),
        why,
    };
    // Nobody could go on if this never gave an answer.
    let file = panic::catch_unwind(AssertUnwindSafe(|| {
        let fonts = Fonts::new();
        let title = format!("{} cut list", handout.name);
        pdf::document(&title, &handout.pages(&fonts), &fonts)
    }));
    let Ok(file) = file else {
        return failed("The pages could not be drawn.".into());
    };
    if let Err(error) = replace(&path, &file) {
        log::warn!(error:%; "Cut list could not be saved");
        return failed(trouble(&error, "The folder is no longer there."));
    }
    open(&path);
    Outcome::Saved(name.into_owned())
}

/// Opens a file with whatever the user has for those.
pub fn open(path: &Path) {
    let windows = env::var_os("SystemRoot").map(PathBuf::from);
    let explorer = windows.unwrap_or_default().join("explorer.exe");
    let mut command = Command::new(explorer);
    // It takes a comma for the end of the name unless that is in quotes, which no name can have.
    command.raw_arg(format!("\"{}\"", path.display()));
    if let Err(error) = command.spawn() {
        log::warn!(error:%; "Cut list could not be opened");
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs::{self, File};
    use std::os::windows::fs::OpenOptionsExt;

    use super::*;
    use crate::cut_list::planner::Scope;
    use crate::cut_list::stock::Cuts;
    use crate::units::LengthUnit;

    fn handout() -> Handout {
        Handout {
            name: "Bookcase".into(),
            date: "27 December 2026".into(),
            unit: LengthUnit::Millimetre,
            plans: Vec::new(),
            cuts: Cuts::default(),
            scope: Scope::All,
        }
    }

    fn saved(path: &Path) -> (Outcome, Option<PathBuf>) {
        let opened = RefCell::new(None);
        let outcome = save(&handout(), Some(path.into()), |path| {
            opened.replace(Some(path.to_owned()));
        });
        (outcome, opened.into_inner())
    }

    #[test]
    fn it_is_saved_where_the_user_says_and_opened() {
        let folder = tempfile::tempdir().expect("a folder");
        let [plain, whole] = ["Shelf v1.2", "Shelf v1.2.pdf"].map(|name| folder.path().join(name));
        let expected = (Outcome::Saved("Shelf v1.2.pdf".into()), Some(whole.clone()));
        assert_eq!(saved(&plain), expected);
        let file = fs::read(&whole).expect("a file");
        assert!(file.starts_with(b"%PDF-") && file.ends_with(b"%%EOF\n"));
        assert_eq!(saved(&whole), expected, "over the one before");
        assert_eq!(fs::read_dir(folder.path()).expect("a folder").count(), 1);

        let outcome = save(&handout(), None, |_| panic!("there is nothing to open"));
        assert_eq!(outcome, Outcome::NotChosen);
    }

    #[test]
    fn a_file_that_is_still_open_elsewhere_is_left_alone() {
        const SHARED_FOR_READING: u32 = 1;
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("Bookcase.pdf");
        fs::write(&path, "before").expect("a file");
        let viewer = File::options()
            .read(true)
            .share_mode(SHARED_FOR_READING)
            .open(&path);
        let failed = Outcome::Failed {
            what: "Bookcase.pdf could not be saved".into(),
            why: "Another program is using the file.".into(),
        };
        assert_eq!(saved(&path), (failed, None));
        drop(viewer);
        assert_eq!(fs::read(&path).expect("a file"), b"before");
        assert_eq!(fs::read_dir(folder.path()).expect("a folder").count(), 1);
    }

    #[test]
    fn a_new_file_that_cannot_be_made_says_what_is_really_wrong() {
        let folder = tempfile::tempdir().expect("a folder");
        // It is in the way of what the file is called until it is finished.
        fs::create_dir(folder.path().join("Bookcase.pdf.saving")).expect("a folder");
        let failed = Outcome::Failed {
            what: "Bookcase.pdf could not be saved".into(),
            why: "Windows does not allow it there.".into(),
        };
        assert_eq!(saved(&folder.path().join("Bookcase.pdf")), (failed, None));
    }

    #[test]
    fn it_waits_for_the_cut_list_and_then_says_how_it_went() {
        let now = Instant::now();
        let mut paper = Paper::default();
        assert!(!paper.starts(true));
        paper.ask();
        assert!(!paper.starts(false));
        assert!(paper.message(now).is_some() && paper.notice().is_none());
        assert!(paper.starts(true) && !paper.starts(true));
        assert_eq!(paper.notice(), Some(Notice::Wait));

        paper.hear(Outcome::Saved("Bookcase.pdf".into()), now);
        assert_eq!(paper.notice(), None);
        let (said, left) = paper.message(now).expect("a message");
        assert_eq!(
            (said.as_str(), left),
            ("Saved as Bookcase.pdf", Some(SAID_FOR))
        );
        assert_eq!(paper.message(now + SAID_FOR), None);

        let (what, why) = (
            "It could not be saved".to_owned(),
            "The disk is full.".to_owned(),
        );
        let failure = Notice::Failure {
            what: what.clone(),
            why: why.clone(),
        };
        paper.hear(Outcome::Failed { what, why }, now);
        assert_eq!(paper.notice(), Some(failure));
        paper.dismiss();
        assert_eq!(paper.notice(), None);

        paper.ask();
        paper.never_mind();
        assert!(!paper.starts(true));
    }
}
