//! Which file the project is in, whether that has everything, and what happens to it next.

use std::mem;
use std::path::{Path, PathBuf};

use crate::kernel::protocol::{KernelCommand, KernelResult, Past, RowState, StepId};
use crate::workspace::Workspace;

const UNNAMED: &str = "Untitled";

/// What can be asked for with the buttons, the keys and the window itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    New,
    Open,
    Save,
    SaveAs,
    Close,
}

/// What leaves the project behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leaving {
    New,
    Open,
    Close,
}

/// What to do with changes that are not in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Save,
    Discard,
    Cancel,
}

/// Something that has to be done for the project to get any further.
#[derive(Clone, Debug, PartialEq)]
pub enum Errand {
    AskWhereToSave,
    AskWhatToOpen,
    Send(KernelCommand),
    CloseApp,
}

/// What the user has to be told or asked, or has to wait for, before going on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// Whether to keep the changes to the project of this name.
    Unsaved(String),
    /// What could not be done, and why.
    Failure {
        what: String,
        why: String,
    },
    Wait,
}

/// What a file would have to hold for nothing to be lost, but for what was undone.
#[derive(Clone, Debug, Default, PartialEq)]
struct Kept {
    steps: Vec<(StepId, bool)>,
    sheet: Workspace,
}

/// How the project stands at the moment.
#[derive(Clone, Copy, Debug)]
pub struct Now<'a> {
    pub past: &'a Past,
    pub sheet: Workspace,
    /// Whether the kernel still has something to do, of which nothing is known yet.
    pub is_busy: bool,
}

impl Now<'_> {
    fn kept(&self) -> Kept {
        let rows = self.past.rows.iter();
        let rows = rows.filter(|row| row.state != RowState::Undone);
        Kept {
            steps: rows
                .map(|row| (row.step, row.state != RowState::Off))
                .collect(),
            sheet: self.sheet,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Working,
    /// Whether to save the changes first.
    Asking(Leaving),
    /// Where to save it, and what for.
    Naming(Option<Leaving>),
    Saving(PathBuf, Option<Leaving>),
    Choosing,
    /// `None` for a new one.
    Opening(Option<PathBuf>),
    Telling {
        what: String,
        why: String,
    },
}

#[derive(Debug, Default)]
pub struct Project {
    path: Option<PathBuf>,
    saved: Kept,
    stage: Stage,
}

impl Project {
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn name(&self) -> String {
        name_of(self.path())
    }

    pub fn is_unsaved(&self, now: Now<'_>) -> bool {
        now.kept() != self.saved
    }

    /// What the window is called.
    pub fn title(&self, now: Now<'_>) -> String {
        let mark = if self.is_unsaved(now) { '•' } else { '-' };
        format!("{} {mark} IntuitiveCAD", self.name())
    }

    pub fn notice(&self) -> Option<Notice> {
        match &self.stage {
            Stage::Working | Stage::Saving(_, None) => None,
            Stage::Asking(_) => Some(Notice::Unsaved(self.name())),
            Stage::Telling { what, why } => Some(Notice::Failure {
                what: what.clone(),
                why: why.clone(),
            }),
            Stage::Naming(_) | Stage::Saving(_, Some(_)) | Stage::Choosing | Stage::Opening(_) => {
                Some(Notice::Wait)
            }
        }
    }

    pub fn wish(&mut self, wish: Wish, now: Now<'_>) -> Option<Errand> {
        let leaving = match wish {
            Wish::Save | Wish::SaveAs => None,
            Wish::New => Some(Leaving::New),
            Wish::Open => Some(Leaving::Open),
            Wish::Close => Some(Leaving::Close),
        };
        match (&mut self.stage, leaving) {
            (Stage::Working | Stage::Telling { .. }, None) => {
                let path = self.path.clone().filter(|_| wish == Wish::Save);
                Some(self.save(path, None, now))
            }
            (Stage::Working | Stage::Telling { .. }, Some(leaving)) => self.leave(leaving, now),
            (Stage::Asking(asked), Some(Leaving::Close)) => {
                *asked = Leaving::Close;
                None
            }
            (Stage::Saving(_, then), Some(leaving)) => {
                *then = Some(leaving);
                None
            }
            // There is nothing left of the project to lose.
            (Stage::Opening(_), Some(Leaving::Close)) => Some(Errand::CloseApp),
            _ => None,
        }
    }

    fn save(&mut self, path: Option<PathBuf>, then: Option<Leaving>, now: Now<'_>) -> Errand {
        let Some(path) = path else {
            self.stage = Stage::Naming(then);
            return Errand::AskWhereToSave;
        };
        self.stage = Stage::Saving(path.clone(), then);
        let sheet = now.sheet;
        Errand::Send(KernelCommand::SaveProject { path, sheet })
    }

    /// Goes on to something else, unless that would lose any changes.
    fn leave(&mut self, leaving: Leaving, now: Now<'_>) -> Option<Errand> {
        if now.is_busy || self.is_unsaved(now) {
            self.stage = Stage::Asking(leaving);
            return None;
        }
        Some(self.go(leaving))
    }

    fn go(&mut self, leaving: Leaving) -> Errand {
        let (stage, errand) = match leaving {
            Leaving::New => {
                let empty = Errand::Send(KernelCommand::NewProject);
                (Stage::Opening(None), empty)
            }
            Leaving::Open => (Stage::Choosing, Errand::AskWhatToOpen),
            Leaving::Close => (Stage::Working, Errand::CloseApp),
        };
        self.stage = stage;
        errand
    }

    /// Goes on from [`Notice::Unsaved`].
    pub fn reply(&mut self, reply: Reply, now: Now<'_>) -> Option<Errand> {
        let Stage::Asking(leaving) = self.stage else {
            return None;
        };
        match reply {
            Reply::Save => Some(self.save(self.path.clone(), Some(leaving), now)),
            Reply::Discard => Some(self.go(leaving)),
            Reply::Cancel => {
                self.stage = Stage::Working;
                None
            }
        }
    }

    /// Goes on from [`Notice::Failure`].
    pub fn dismiss(&mut self) {
        if matches!(self.stage, Stage::Telling { .. }) {
            self.stage = Stage::Working;
        }
    }

    /// Goes on once a file was chosen, or none was.
    pub fn chosen(&mut self, path: Option<PathBuf>, now: Now<'_>) -> Option<Errand> {
        match (mem::take(&mut self.stage), path) {
            (Stage::Naming(then), Some(path)) => Some(self.save(Some(path), then, now)),
            (Stage::Choosing, Some(path)) => {
                self.stage = Stage::Opening(Some(path.clone()));
                Some(Errand::Send(KernelCommand::OpenProject { path }))
            }
            _ => None,
        }
    }

    /// Takes note of what the kernel has done, after which the project stands as in `now`.
    pub fn hear(&mut self, result: &KernelResult, now: Now<'_>) -> Option<Errand> {
        match result {
            KernelResult::ProjectSaved { path, sheet } => {
                self.path = Some(path.clone());
                self.saved = Now {
                    sheet: *sheet,
                    ..now
                }
                .kept();
                let Stage::Saving(_, then) = mem::take(&mut self.stage) else {
                    return None;
                };
                self.leave(then?, now)
            }
            KernelResult::ProjectOpened { path, sheet, .. } => {
                *self = Self {
                    path: path.clone(),
                    saved: Now {
                        sheet: *sheet,
                        ..now
                    }
                    .kept(),
                    stage: Stage::Working,
                };
                None
            }
            KernelResult::KernelError {
                command, message, ..
            } => {
                self.hear_failure(command, message);
                None
            }
            _ => None,
        }
    }

    /// Whatever was to come after what failed no longer does.
    fn hear_failure(&mut self, command: &str, why: &str) {
        let what = match (&self.stage, command) {
            (Stage::Saving(path, _), "SaveProject") => {
                format!("{} could not be saved", name_of(Some(path)))
            }
            (Stage::Opening(path), "OpenProject" | "NewProject") => {
                format!("{} could not be opened", name_of(path.as_deref()))
            }
            _ => return,
        };
        let why = why.into();
        self.stage = Stage::Telling { what, why };
    }
}

fn name_of(path: Option<&Path>) -> String {
    let name = path.and_then(Path::file_stem);
    name.map_or(UNNAMED.into(), |name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::protocol::{BodyId, Row};

    const BENCH: &str = "C:/Work/Garden bench.icad";
    const CHAIR: &str = "C:/Work/Chair.icad";

    /// A project, and what the kernel has of it.
    #[derive(Default)]
    struct Rig {
        project: Project,
        past: Past,
        sheet: Workspace,
        is_busy: bool,
    }

    /// Has the project do something, given how it stands.
    macro_rules! with {
        ($rig:expr, $method:ident $(, $given:expr)*) => {{
            let now = Now {
                past: &$rig.past,
                sheet: $rig.sheet,
                is_busy: $rig.is_busy,
            };
            $rig.project.$method($($given,)* now)
        }};
    }

    impl Rig {
        /// One that has been saved.
        fn saved() -> Self {
            let mut rig = Self::default();
            rig.edit();
            rig.project.path = Some(BENCH.into());
            assert_eq!(rig.wish(Wish::Save), Some(save(BENCH)));
            assert_eq!(rig.is_saved(BENCH), None);
            rig
        }

        fn edit(&mut self) {
            let step = StepId(self.past.rows.len() as u32);
            self.past.rows.push(Row {
                step,
                command: KernelCommand::SnapToFloor { body: BodyId(0) },
                name: String::new(),
                others: Vec::new(),
                state: RowState::InEffect,
            });
        }

        fn wish(&mut self, wish: Wish) -> Option<Errand> {
            with!(self, wish, wish)
        }

        fn reply(&mut self, reply: Reply) -> Option<Errand> {
            with!(self, reply, reply)
        }

        fn chosen(&mut self, path: Option<&str>) -> Option<Errand> {
            with!(self, chosen, path.map(PathBuf::from))
        }

        fn hear(&mut self, result: &KernelResult) -> Option<Errand> {
            with!(self, hear, result)
        }

        /// The kernel has it in a file, as it is now.
        fn is_saved(&mut self, path: &str) -> Option<Errand> {
            let sheet = self.sheet;
            let path = path.into();
            self.hear(&KernelResult::ProjectSaved { path, sheet })
        }

        fn is_opened(&mut self, path: Option<&str>) {
            self.past = Past::default();
            self.sheet = Workspace::default().resized(0, 900.0);
            let result = KernelResult::ProjectOpened {
                path: path.map(PathBuf::from),
                sheet: self.sheet,
                bodies: Vec::new(),
                next: BodyId(0),
            };
            assert_eq!(self.hear(&result), None);
        }

        fn fails(&mut self, command: &'static str) -> Option<Errand> {
            self.hear(&KernelResult::KernelError {
                body: None,
                command,
                message: "The disk is full.".into(),
            })
        }

        fn title(&self) -> String {
            with!(self, title)
        }

        fn is_asking(&self) -> bool {
            self.project.notice() == Some(Notice::Unsaved(self.project.name()))
        }
    }

    fn save(path: &str) -> Errand {
        Errand::Send(KernelCommand::SaveProject {
            path: path.into(),
            sheet: Workspace::default(),
        })
    }

    fn open(path: &str) -> Errand {
        let path = path.into();
        Errand::Send(KernelCommand::OpenProject { path })
    }

    const NEW: Errand = Errand::Send(KernelCommand::NewProject);
    /// What each way of leaving the project does once nothing would be lost.
    const LEAVING: [(Wish, Errand); 3] = [
        (Wish::New, NEW),
        (Wish::Open, Errand::AskWhatToOpen),
        (Wish::Close, Errand::CloseApp),
    ];

    #[test]
    fn the_first_save_asks_where_and_later_ones_do_not() {
        let mut rig = Rig::default();
        assert_eq!(rig.title(), "Untitled - IntuitiveCAD");
        rig.edit();
        assert_eq!(rig.title(), "Untitled • IntuitiveCAD");
        assert_eq!(rig.wish(Wish::Save), Some(Errand::AskWhereToSave));
        assert_eq!(rig.project.notice(), Some(Notice::Wait));
        assert_eq!(rig.chosen(Some(BENCH)), Some(save(BENCH)));
        assert_eq!(rig.project.notice(), None, "work goes on meanwhile");
        assert_eq!(rig.title(), "Untitled • IntuitiveCAD", "not yet");
        assert_eq!(rig.is_saved(BENCH), None);
        assert_eq!(rig.title(), "Garden bench - IntuitiveCAD");
        assert_eq!(rig.wish(Wish::Save), Some(save(BENCH)));
        rig.is_saved(BENCH);
        // Under another name, it is that one that later changes go to.
        assert_eq!(rig.wish(Wish::SaveAs), Some(Errand::AskWhereToSave));
        assert_eq!(rig.chosen(Some(CHAIR)), Some(save(CHAIR)));
        rig.is_saved(CHAIR);
        assert_eq!(rig.title(), "Chair - IntuitiveCAD");
        assert_eq!(rig.wish(Wish::Save), Some(save(CHAIR)));
    }

    #[test]
    fn a_change_counts_until_it_is_saved_or_taken_back() {
        let mut rig = Rig::saved();
        let is_unsaved = |rig: &Rig| rig.title().contains('•');
        assert!(!is_unsaved(&rig));
        rig.edit();
        assert!(is_unsaved(&rig));
        rig.past.rows[1].state = RowState::Undone;
        assert!(!is_unsaved(&rig), "as it was");
        rig.past.rows[0].state = RowState::Off;
        assert!(is_unsaved(&rig));
        rig.past.rows[0].state = RowState::Failed("Too far.".into());
        assert!(!is_unsaved(&rig), "that is found out again on opening it");
        rig.past.rows[0].state = RowState::Undone;
        assert!(is_unsaved(&rig), "something saved is gone");
        rig.past.rows[0].state = RowState::InEffect;
        rig.sheet = rig.sheet.resized(1, 500.0);
        assert!(is_unsaved(&rig));
    }

    #[test]
    fn what_is_done_while_it_is_being_saved_is_not_in_the_file() {
        let mut rig = Rig::saved();
        rig.edit();
        let sheet = rig.sheet;
        assert!(rig.wish(Wish::Save).is_some());
        assert_eq!(rig.wish(Wish::Save), None, "it is already on its way");
        assert_eq!(rig.wish(Wish::Close), None);
        rig.sheet = sheet.resized(0, 700.0);
        let path = BENCH.into();
        assert_eq!(rig.hear(&KernelResult::ProjectSaved { path, sheet }), None);
        assert!(rig.is_asking(), "about the sheet");
    }

    #[test]
    fn leaving_a_project_that_is_all_in_its_file_asks_nothing() {
        for (wish, errand) in LEAVING {
            assert_eq!(Rig::default().wish(wish), Some(errand.clone()));
            assert_eq!(Rig::saved().wish(wish), Some(errand.clone()));
            // Something still to come from the kernel could be a change.
            let mut busy = Rig::saved();
            busy.is_busy = true;
            assert_eq!(busy.wish(wish), None);
            assert!(busy.is_asking());
        }
    }

    #[test]
    fn unsaved_changes_are_saved_or_dropped_first_or_the_project_stays() {
        for (wish, errand) in LEAVING {
            let mut rig = Rig::saved();
            rig.edit();
            assert_eq!(rig.wish(wish), None);
            assert!(rig.is_asking());
            assert_eq!(rig.reply(Reply::Cancel), None);
            assert_eq!(rig.project.notice(), None);
            assert_eq!(rig.is_saved(BENCH), None, "nothing is waiting for this");

            rig.edit();
            rig.wish(wish);
            assert_eq!(rig.reply(Reply::Discard), Some(errand.clone()));

            let mut rig = Rig::saved();
            rig.edit();
            rig.wish(wish);
            assert_eq!(rig.reply(Reply::Save), Some(save(BENCH)));
            assert_eq!(rig.project.notice(), Some(Notice::Wait));
            assert_eq!(rig.is_saved(BENCH), Some(errand.clone()));

            // One that has no name yet gets that on the way.
            let mut rig = Rig::default();
            rig.edit();
            rig.wish(wish);
            assert_eq!(rig.reply(Reply::Save), Some(Errand::AskWhereToSave));
            assert_eq!(rig.chosen(None), None);
            assert_eq!(rig.project.notice(), None, "it stays after all");
            rig.wish(wish);
            rig.reply(Reply::Save);
            assert_eq!(rig.chosen(Some(BENCH)), Some(save(BENCH)));
            assert_eq!(rig.is_saved(BENCH), Some(errand));
        }
    }

    #[test]
    fn closing_wins_over_whatever_else_was_being_asked() {
        let mut rig = Rig::saved();
        rig.edit();
        rig.wish(Wish::Open);
        assert_eq!(rig.wish(Wish::Close), None);
        assert_eq!(rig.reply(Reply::Discard), Some(Errand::CloseApp));
        // The project before was let go of already.
        let mut rig = Rig::saved();
        assert_eq!(rig.wish(Wish::New), Some(NEW));
        assert_eq!(rig.wish(Wish::Save), None);
        assert_eq!(rig.wish(Wish::Close), Some(Errand::CloseApp));
    }

    #[test]
    fn a_save_that_fails_says_why_and_leaves_nothing_behind() {
        let mut rig = Rig::saved();
        rig.edit();
        rig.wish(Wish::Close);
        rig.reply(Reply::Save);
        assert_eq!(rig.fails("SaveProject"), None, "the app stays open");
        let failure = |what: &str| {
            Some(Notice::Failure {
                what: what.into(),
                why: "The disk is full.".into(),
            })
        };
        assert_eq!(
            rig.project.notice(),
            failure("Garden bench could not be saved")
        );
        rig.project.dismiss();
        assert_eq!(rig.project.notice(), None);
        assert_eq!(rig.title(), "Garden bench • IntuitiveCAD");
        // Its own file is still the one to save to.
        rig.wish(Wish::SaveAs);
        rig.chosen(Some(CHAIR));
        rig.fails("SaveProject");
        assert_eq!(rig.project.notice(), failure("Chair could not be saved"));
        // Closing the window is as good as an answer to that.
        assert_eq!(rig.wish(Wish::Close), None);
        assert!(rig.is_asking());
        assert_eq!(rig.reply(Reply::Save), Some(save(BENCH)));
    }

    #[test]
    fn opening_takes_the_place_of_the_project_unless_it_fails() {
        let mut rig = Rig::saved();
        rig.wish(Wish::Open);
        assert_eq!(rig.chosen(Some(CHAIR)), Some(open(CHAIR)));
        assert_eq!(rig.project.notice(), Some(Notice::Wait));
        assert_eq!(rig.fails("ResizeBody"), None, "that was about a body");
        assert_eq!(rig.project.notice(), Some(Notice::Wait));
        rig.fails("OpenProject");
        assert!(matches!(
            rig.project.notice(),
            Some(Notice::Failure { what, .. }) if what == "Chair could not be opened"
        ));
        rig.project.dismiss();
        assert_eq!(rig.title(), "Garden bench - IntuitiveCAD");

        rig.wish(Wish::Open);
        assert_eq!(rig.chosen(None), None);
        assert_eq!(rig.project.notice(), None);
        rig.wish(Wish::Open);
        rig.chosen(Some(CHAIR));
        rig.is_opened(Some(CHAIR));
        assert_eq!(rig.project.notice(), None);
        assert_eq!(rig.title(), "Chair - IntuitiveCAD");
        rig.wish(Wish::New);
        rig.is_opened(None);
        assert_eq!(rig.title(), "Untitled - IntuitiveCAD");
        assert_eq!(rig.wish(Wish::Save), Some(Errand::AskWhereToSave));
    }
}
