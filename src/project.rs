//! Which file the project is in, whether that has everything, and what happens to it next.

use std::mem;
use std::path::{Path, PathBuf};

use crate::files::objection_to;
use crate::kernel::protocol::{
    Found, KernelCommand, KernelResult, Past, RowState, SpareCommand, SpareNews, StepId,
};
use crate::setup::Setup;

const UNNAMED: &str = "Untitled";
/// What the name of a project file ends with.
pub const ENDING: &str = "icad";
const NOT_THERE: &str =
    "It has been moved, renamed or deleted, so it is no longer in the list of recent projects.";
const NO_SPARE: &str = "No recovery copy could be made";

/// What can be asked for with the buttons, the keys and the window itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wish {
    New,
    /// To choose any file to open.
    Open,
    OpenFile(PathBuf),
    /// To start from a copy of the example of this name.
    OpenExample(String),
    Save,
    SaveAs,
    /// To call the project, and the file that it is in, something else.
    Rename(String),
    Close,
}

impl Wish {
    /// Whether it leaves the project behind.
    fn is_leaving(&self) -> bool {
        !matches!(self, Self::Save | Self::SaveAs | Self::Rename(_))
    }
}

/// What to do with changes that are not in the file, or with a copy that has some.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Save,
    Recover,
    Discard,
    Cancel,
}

/// Something that has to be done for the project to get any further.
#[derive(Clone, Debug, PartialEq)]
pub enum Errand {
    AskWhereToSave,
    AskWhatToOpen,
    Send(KernelCommand),
    /// Calls the file something else, which [`Project::renamed`] has to be told of.
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    CloseApp,
    /// Closes the app before it is known what there is to lose, so any spare copy stays.
    LeaveApp,
}

/// What the user has to be told or asked, or has to wait for, before going on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// Whether to keep the changes to the project of this name.
    Unsaved(String),
    /// Whether to go on from a copy that a crash left behind.
    Spare(Found),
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
    setup: Setup,
}

/// How the project stands at the moment.
#[derive(Clone, Copy, Debug)]
pub struct Now<'a> {
    pub past: &'a Past,
    pub setup: &'a Setup,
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
            setup: self.setup.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Working,
    /// Whether to save the changes first.
    Asking(Wish),
    /// Where to save it, and what is to come after that.
    Naming(Option<Wish>),
    Saving(PathBuf, Option<Wish>),
    Choosing,
    /// Something that will be called this.
    Opening(String),
    /// Whether to go on from this copy.
    Offering(Found),
    Recovering(Found),
    Telling {
        what: String,
        why: String,
    },
}

/// The copy of the project that is there in case the app crashes.
#[derive(Debug, Default)]
struct Spare {
    /// What it has, or is about to have, and the file that it is of.
    of: Option<(Option<PathBuf>, Kept)>,
    is_being_made: bool,
    /// Whether the user knows that there may not be one.
    has_failed: bool,
}

#[derive(Debug, Default)]
pub struct Project {
    path: Option<PathBuf>,
    /// What it is called for as long as it is in no file, if it was given a name.
    given: Option<String>,
    saved: Kept,
    /// Whether it came from a spare copy, and what its own file has is anyone's guess.
    is_recovered: bool,
    stage: Stage,
    spare: Spare,
}

impl Project {
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn name(&self) -> String {
        let given = self.given.clone().filter(|_| self.path.is_none());
        given.unwrap_or_else(|| name_of(self.path()))
    }

    pub fn is_unsaved(&self, now: Now<'_>) -> bool {
        self.is_recovered || now.kept() != self.saved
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
            Stage::Offering(found) => Some(Notice::Spare(found.clone())),
            Stage::Telling { what, why } => Some(Notice::Failure {
                what: what.clone(),
                why: why.clone(),
            }),
            Stage::Naming(_)
            | Stage::Saving(_, Some(_))
            | Stage::Choosing
            | Stage::Opening(_)
            | Stage::Recovering(_) => Some(Notice::Wait),
        }
    }

    /// Keeps the spare copy in step with the project: there is one just as long as there is
    /// anything to lose. To be called after everything that could have changed that.
    pub fn see_to_spare(&mut self, now: Now<'_>) -> Option<Errand> {
        if self.spare.is_being_made || self.is_changing_over() {
            return None;
        }
        if !self.is_unsaved(now) {
            self.spare.of.take()?;
            return Some(to_spare(SpareCommand::Discard));
        }
        let wanted = Some((self.path.clone(), now.kept()));
        if self.spare.of == wanted {
            return None;
        }
        self.spare.of = wanted;
        self.spare.is_being_made = true;
        Some(to_spare(SpareCommand::Keep {
            original: self.path.clone(),
            setup: now.setup.clone(),
        }))
    }

    /// Whether the kernel may have another project by now than is known here.
    fn is_changing_over(&self) -> bool {
        matches!(self.stage, Stage::Opening(_) | Stage::Recovering(_))
    }

    pub fn wish(&mut self, wish: Wish, now: Now<'_>) -> Option<Errand> {
        match (&mut self.stage, wish) {
            (Stage::Working | Stage::Telling { .. }, wish) => self.see_to(wish, now),
            (Stage::Asking(asked), Wish::Close) => {
                *asked = Wish::Close;
                None
            }
            // It is being saved already.
            (Stage::Saving(..), Wish::Save | Wish::SaveAs) => None,
            (Stage::Saving(_, then), wish) => {
                *then = Some(wish);
                None
            }
            // There is nothing left of the project to lose.
            (Stage::Opening(_), Wish::Close) => Some(Errand::CloseApp),
            (Stage::Offering(_) | Stage::Recovering(_), Wish::Close) => Some(Errand::LeaveApp),
            _ => None,
        }
    }

    /// Goes ahead with something, unless that would lose any changes.
    fn see_to(&mut self, wish: Wish, now: Now<'_>) -> Option<Errand> {
        if wish.is_leaving() && (now.is_busy || self.is_unsaved(now)) {
            self.stage = Stage::Asking(wish);
            return None;
        }
        self.go(wish, now)
    }

    fn go(&mut self, wish: Wish, now: Now<'_>) -> Option<Errand> {
        let (stage, errand) = match wish {
            Wish::Save => return Some(self.save(self.path.clone(), None, now)),
            Wish::SaveAs => return Some(self.save(None, None, now)),
            Wish::Rename(name) => return self.rename(&name),
            Wish::New => {
                let empty = Errand::Send(KernelCommand::NewProject);
                (Stage::Opening(UNNAMED.into()), empty)
            }
            Wish::OpenFile(path) => {
                let name = name_of(Some(&path));
                let open = Errand::Send(KernelCommand::OpenProject { path });
                (Stage::Opening(name), open)
            }
            Wish::OpenExample(name) => {
                let open = KernelCommand::OpenExample { name: name.clone() };
                (Stage::Opening(name), Errand::Send(open))
            }
            Wish::Open => (Stage::Choosing, Errand::AskWhatToOpen),
            Wish::Close => (Stage::Working, Errand::CloseApp),
        };
        self.stage = stage;
        Some(errand)
    }

    /// Gives the project another name, unless there is none or that cannot be.
    fn rename(&mut self, name: &str) -> Option<Errand> {
        let name = name.trim();
        // The ending is not part of it, but may well be typed.
        let name = match name.rsplit_once('.') {
            Some((name, ending)) if ending.eq_ignore_ascii_case(ENDING) => name.trim_end(),
            _ => name,
        };
        if name.is_empty() || name == self.name() {
            return None;
        }
        if let Some(why) = objection_to(name) {
            self.renamed(Err(why.into()));
            return None;
        }
        let Some(from) = self.path.clone() else {
            self.given = Some(name.into());
            return None;
        };
        let to = from.with_file_name(format!("{name}.{ENDING}"));
        Some(Errand::Rename { from, to })
    }

    /// Takes note of where the file of the project is now, or why it could not be renamed.
    pub fn renamed(&mut self, outcome: Result<PathBuf, String>) {
        match outcome {
            Ok(path) => self.path = Some(path),
            Err(why) => {
                let what = format!("{} could not be renamed", self.name());
                self.stage = Stage::Telling { what, why };
            }
        }
    }

    fn save(&mut self, path: Option<PathBuf>, then: Option<Wish>, now: Now<'_>) -> Errand {
        let Some(path) = path else {
            self.stage = Stage::Naming(then);
            return Errand::AskWhereToSave;
        };
        self.stage = Stage::Saving(path.clone(), then);
        let setup = now.setup.clone();
        Errand::Send(KernelCommand::SaveProject { path, setup })
    }

    /// Goes on from [`Notice::Unsaved`] or [`Notice::Spare`].
    pub fn reply(&mut self, reply: Reply, now: Now<'_>) -> Option<Errand> {
        let wish = match &self.stage {
            Stage::Asking(wish) => wish.clone(),
            Stage::Offering(found) => {
                let found = found.clone();
                return Some(self.answer_offer(reply, found));
            }
            _ => return None,
        };
        match reply {
            Reply::Save => Some(self.save(self.path.clone(), Some(wish), now)),
            Reply::Discard => self.go(wish, now),
            Reply::Cancel | Reply::Recover => {
                self.stage = Stage::Working;
                None
            }
        }
    }

    fn answer_offer(&mut self, reply: Reply, found: Found) -> Errand {
        let (stage, command) = match reply {
            Reply::Recover => (Stage::Recovering(found), SpareCommand::Recover),
            Reply::Discard => (Stage::Working, SpareCommand::Reject),
            Reply::Save | Reply::Cancel => (Stage::Working, SpareCommand::Leave),
        };
        self.stage = stage;
        to_spare(command)
    }

    /// Whether the user is being told that something went wrong.
    pub fn has_failed(&self) -> bool {
        matches!(self.stage, Stage::Telling { .. })
    }

    /// Goes on from [`Notice::Failure`].
    pub fn dismiss(&mut self) {
        if self.has_failed() {
            self.stage = Stage::Working;
        }
    }

    /// Goes on once a file was chosen, or none was.
    pub fn chosen(&mut self, path: Option<PathBuf>, now: Now<'_>) -> Option<Errand> {
        match (mem::take(&mut self.stage), path) {
            (Stage::Naming(then), Some(path)) => Some(self.save(Some(path), then, now)),
            (Stage::Choosing, Some(path)) => self.go(Wish::OpenFile(path), now),
            _ => None,
        }
    }

    /// Takes note of what the kernel has done, after which the project stands as in `now`.
    pub fn hear(&mut self, result: &KernelResult, now: Now<'_>) -> Option<Errand> {
        match result {
            KernelResult::ProjectSaved { path, setup } => {
                self.path = Some(path.clone());
                self.is_recovered = false;
                self.saved = Now { setup, ..now }.kept();
                let Stage::Saving(_, then) = mem::take(&mut self.stage) else {
                    return None;
                };
                self.see_to(then?, now)
            }
            KernelResult::ProjectOpened {
                path,
                is_saved,
                setup,
                ..
            } => {
                let kept = Now { setup, ..now }.kept();
                let given = match mem::take(&mut self.stage) {
                    Stage::Opening(name) => Some(name),
                    _ => None,
                };
                let mut spare = mem::take(&mut self.spare);
                if !is_saved {
                    spare.of = Some((path.clone(), kept.clone()));
                }
                *self = Self {
                    path: path.clone(),
                    given,
                    saved: kept,
                    is_recovered: !is_saved,
                    spare,
                    ..Self::default()
                };
                None
            }
            KernelResult::ProjectGone { .. } => {
                self.hear_failure("OpenProject", NOT_THERE);
                None
            }
            KernelResult::Spare(SpareNews::Kept) => {
                self.spare.is_being_made = false;
                None
            }
            KernelResult::Spare(SpareNews::Found(found)) => self.hear_of_find(found, now),
            KernelResult::KernelError {
                command, message, ..
            } => {
                self.hear_failure(command, message);
                None
            }
            _ => None,
        }
    }

    /// Offers what a crash left, unless something has been started on already.
    fn hear_of_find(&mut self, found: &Found, now: Now<'_>) -> Option<Errand> {
        let is_free = self.stage == Stage::Working && !now.is_busy && !self.is_unsaved(now);
        if !is_free {
            return Some(to_spare(SpareCommand::Leave));
        }
        self.stage = Stage::Offering(found.clone());
        None
    }

    /// Whatever was to come after what failed no longer does.
    fn hear_failure(&mut self, command: &str, why: &str) {
        let mut why = why.to_owned();
        let what = match (&self.stage, command) {
            (Stage::Saving(path, _), "SaveProject") => {
                format!("{} could not be saved", name_of(Some(path)))
            }
            (Stage::Opening(name), "OpenProject" | "OpenExample" | "NewProject") => {
                format!("{name} could not be opened")
            }
            (Stage::Recovering(found), "RecoverSpare") => {
                format!(
                    "{} could not be recovered",
                    name_of(found.original.as_deref())
                )
            }
            (Stage::Working, "RejectSpare") => "The recovery copy could not be deleted".into(),
            (stage, "KeepSpare") => {
                let is_free = *stage == Stage::Working;
                self.spare.is_being_made = false;
                if !is_free || mem::replace(&mut self.spare.has_failed, true) {
                    return;
                }
                why += " Save your project often, as a crash would lose your changes.";
                NO_SPARE.into()
            }
            _ => return,
        };
        self.stage = Stage::Telling { what, why };
    }
}

fn to_spare(command: SpareCommand) -> Errand {
    Errand::Send(KernelCommand::Spare(command))
}

/// What the project in a file is called.
pub fn name_of(path: Option<&Path>) -> String {
    let name = path.and_then(Path::file_stem);
    name.map_or(UNNAMED.into(), |name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;
    use crate::kernel::protocol::{BodyId, Row};
    use crate::workspace::Workspace;

    const BENCH: &str = "C:/Work/Garden bench.icad";
    const CHAIR: &str = "C:/Work/Chair.icad";

    /// A project, and what the kernel has of it.
    #[derive(Default)]
    struct Rig {
        project: Project,
        past: Past,
        setup: Setup,
        is_busy: bool,
    }

    /// Has the project do something, given how it stands.
    macro_rules! with {
        ($rig:expr, $method:ident $(, $given:expr)*) => {{
            let now = Now {
                past: &$rig.past,
                setup: &$rig.setup,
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
                is_raised: false,
                state: RowState::InEffect,
            });
        }

        fn wish(&mut self, wish: Wish) -> Option<Errand> {
            with!(self, wish, wish)
        }

        fn rename(&mut self, name: &str) -> Option<Errand> {
            self.wish(Wish::Rename(name.into()))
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
            let setup = self.setup.clone();
            let path = path.into();
            self.hear(&KernelResult::ProjectSaved { path, setup })
        }

        fn is_opened(&mut self, path: Option<&str>) {
            self.opens(path, true);
        }

        fn opens(&mut self, path: Option<&str>, is_saved: bool) {
            self.past = Past::default();
            self.setup.sheet = Workspace::default().resized(0, 900.0);
            let result = KernelResult::ProjectOpened {
                path: path.map(PathBuf::from),
                is_saved,
                setup: self.setup.clone(),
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

        fn spare(&mut self) -> Option<Errand> {
            with!(self, see_to_spare)
        }

        fn hears_of_spare(&mut self, news: SpareNews) -> Option<Errand> {
            self.hear(&KernelResult::Spare(news))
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
            setup: Setup::default(),
        })
    }

    fn open(path: &str) -> Errand {
        let path = path.into();
        Errand::Send(KernelCommand::OpenProject { path })
    }

    fn example(name: &str) -> Errand {
        let name = name.into();
        Errand::Send(KernelCommand::OpenExample { name })
    }

    fn spare(command: SpareCommand) -> Errand {
        Errand::Send(KernelCommand::Spare(command))
    }

    fn keep(path: Option<&str>, setup: &Setup) -> Errand {
        let original = path.map(PathBuf::from);
        let setup = setup.clone();
        spare(SpareCommand::Keep { original, setup })
    }

    fn found(path: Option<&str>) -> Found {
        Found {
            original: path.map(PathBuf::from),
            made: SystemTime::UNIX_EPOCH,
            is_outdated: false,
        }
    }

    const NEW: Errand = Errand::Send(KernelCommand::NewProject);
    /// What each way of leaving the project does once nothing would be lost.
    fn leaving() -> [(Wish, Errand); 5] {
        [
            (Wish::New, NEW),
            (Wish::Open, Errand::AskWhatToOpen),
            (Wish::OpenFile(CHAIR.into()), open(CHAIR)),
            (Wish::OpenExample("Bookcase".into()), example("Bookcase")),
            (Wish::Close, Errand::CloseApp),
        ]
    }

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
    fn a_name_given_before_the_first_save_is_kept_for_it() {
        let mut rig = Rig::default();
        assert_eq!(rig.rename("  Tool rack "), None);
        assert_eq!(rig.title(), "Tool rack - IntuitiveCAD", "nothing to lose");
        rig.edit();
        rig.wish(Wish::Save);
        assert_eq!(rig.project.name(), "Tool rack");
        rig.chosen(Some(BENCH));
        rig.is_saved(BENCH);
        assert_eq!(rig.project.name(), "Garden bench", "as the user saved it");
        rig.wish(Wish::New);
        rig.is_opened(None);
        assert_eq!(rig.project.name(), "Untitled");
    }

    #[test]
    fn renaming_a_saved_project_renames_its_file_and_saves_nothing() {
        let mut rig = Rig::saved();
        rig.edit();
        let (from, to) = (BENCH.into(), PathBuf::from("C:/Work/Bench v1.2.icad"));
        let errand = Errand::Rename {
            from,
            to: to.clone(),
        };
        assert_eq!(rig.rename("Bench v1.2.ICAD"), Some(errand));
        rig.project.renamed(Ok(to));
        assert_eq!(rig.title(), "Bench v1.2 • IntuitiveCAD");
        assert_eq!(rig.wish(Wish::Save), Some(save("C:/Work/Bench v1.2.icad")));
        // While that goes on, the next name waits for it.
        assert_eq!(rig.rename("Chair"), None);
        let from = "C:/Work/Bench v1.2.icad";
        let errand = Errand::Rename {
            from: from.into(),
            to: CHAIR.into(),
        };
        assert_eq!(rig.is_saved(from), Some(errand));
    }

    #[test]
    fn a_name_that_cannot_be_leaves_the_old_one() {
        let mut rig = Rig::saved();
        for same in ["", "  ", "Garden bench"] {
            assert_eq!(rig.rename(same), None);
            assert_eq!(rig.project.notice(), None);
        }
        for mut rig in [rig, Rig::default()] {
            let before = rig.project.name();
            assert_eq!(rig.rename("../Chair"), None);
            assert!(matches!(
                rig.project.notice(),
                Some(Notice::Failure { what, .. }) if what == format!("{before} could not be renamed")
            ));
            assert_eq!(rig.project.name(), before);
            assert!(rig.project.has_failed());
        }
        let mut rig = Rig::saved();
        rig.rename("Chair");
        rig.project.renamed(Err("There is one already.".into()));
        assert!(rig.project.notice().is_some());
        rig.project.dismiss();
        assert_eq!(rig.title(), "Garden bench - IntuitiveCAD");
    }

    #[test]
    fn an_example_is_opened_as_a_copy_that_has_its_name() {
        let mut rig = Rig::saved();
        let wish = Wish::OpenExample("Bookcase".into());
        assert_eq!(rig.wish(wish.clone()), Some(example("Bookcase")));
        rig.is_opened(None);
        assert_eq!(rig.title(), "Bookcase - IntuitiveCAD");
        assert_eq!(rig.project.path(), None);
        rig.edit();
        assert_eq!(rig.wish(Wish::Save), Some(Errand::AskWhereToSave));
        rig.chosen(None);
        rig.wish(wish);
        rig.reply(Reply::Discard);
        rig.fails("OpenExample");
        assert!(matches!(
            rig.project.notice(),
            Some(Notice::Failure { what, .. }) if what == "Bookcase could not be opened"
        ));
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
        let blade = std::mem::replace(&mut rig.setup.cuts.blade, 2.0);
        assert!(is_unsaved(&rig));
        rig.setup.cuts.blade = blade;
        assert!(!is_unsaved(&rig));
        rig.setup.sheet = rig.setup.sheet.resized(1, 500.0);
        assert!(is_unsaved(&rig));
    }

    #[test]
    fn what_is_done_while_it_is_being_saved_is_not_in_the_file() {
        let mut rig = Rig::saved();
        rig.edit();
        let setup = rig.setup.clone();
        assert!(rig.wish(Wish::Save).is_some());
        assert_eq!(rig.wish(Wish::Save), None, "it is already on its way");
        assert_eq!(rig.wish(Wish::Close), None);
        rig.setup.sheet = setup.sheet.resized(0, 700.0);
        let path = BENCH.into();
        assert_eq!(rig.hear(&KernelResult::ProjectSaved { path, setup }), None);
        assert!(rig.is_asking(), "about the sheet");
    }

    #[test]
    fn leaving_a_project_that_is_all_in_its_file_asks_nothing() {
        for (wish, errand) in leaving() {
            assert_eq!(Rig::default().wish(wish.clone()), Some(errand.clone()));
            assert_eq!(Rig::saved().wish(wish.clone()), Some(errand));
            // Something still to come from the kernel could be a change.
            let mut busy = Rig::saved();
            busy.is_busy = true;
            assert_eq!(busy.wish(wish), None);
            assert!(busy.is_asking());
        }
    }

    #[test]
    fn unsaved_changes_are_saved_or_dropped_first_or_the_project_stays() {
        for (wish, errand) in leaving() {
            let mut rig = Rig::saved();
            rig.edit();
            assert_eq!(rig.wish(wish.clone()), None);
            assert!(rig.is_asking());
            assert_eq!(rig.reply(Reply::Cancel), None);
            assert_eq!(rig.project.notice(), None);
            assert_eq!(rig.is_saved(BENCH), None, "nothing is waiting for this");

            rig.edit();
            rig.wish(wish.clone());
            assert_eq!(rig.reply(Reply::Discard), Some(errand.clone()));

            let mut rig = Rig::saved();
            rig.edit();
            rig.wish(wish.clone());
            assert_eq!(rig.reply(Reply::Save), Some(save(BENCH)));
            assert_eq!(rig.project.notice(), Some(Notice::Wait));
            assert_eq!(rig.is_saved(BENCH), Some(errand.clone()));

            // One that has no name yet gets that on the way.
            let mut rig = Rig::default();
            rig.edit();
            rig.wish(wish.clone());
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

    #[test]
    fn a_project_that_is_no_longer_there_says_so_and_the_one_before_stays() {
        let mut rig = Rig::saved();
        assert_eq!(rig.wish(Wish::OpenFile(CHAIR.into())), Some(open(CHAIR)));
        assert_eq!(rig.project.notice(), Some(Notice::Wait));
        let path = CHAIR.into();
        assert_eq!(rig.hear(&KernelResult::ProjectGone { path }), None);
        assert!(matches!(
            rig.project.notice(),
            Some(Notice::Failure { what, why })
                if what == "Chair could not be opened" && why == NOT_THERE
        ));
        assert_eq!(rig.title(), "Garden bench - IntuitiveCAD");
    }

    #[test]
    fn there_is_a_spare_copy_just_as_long_as_there_is_something_to_lose() {
        let mut rig = Rig::saved();
        assert_eq!(rig.spare(), None);
        rig.edit();
        let setup = rig.setup.clone();
        assert_eq!(rig.spare(), Some(keep(Some(BENCH), &setup)));
        assert_eq!(rig.spare(), None, "it is on its way");
        // Whatever comes meanwhile goes into the next, all at once.
        rig.edit();
        rig.setup.sheet = setup.sheet.resized(0, 700.0);
        rig.edit();
        assert_eq!(rig.spare(), None);
        assert_eq!(rig.hears_of_spare(SpareNews::Kept), None);
        assert_eq!(rig.spare(), Some(keep(Some(BENCH), &rig.setup)));
        rig.hears_of_spare(SpareNews::Kept);
        assert_eq!(rig.spare(), None);
        // It does for the one before as well, until that is no longer wanted.
        rig.wish(Wish::Save);
        assert_eq!(rig.spare(), None);
        rig.is_saved(BENCH);
        assert_eq!(rig.spare(), Some(spare(SpareCommand::Discard)));
        assert_eq!(rig.spare(), None);

        rig.edit();
        assert!(rig.spare().is_some());
        rig.past.rows.pop();
        rig.hears_of_spare(SpareNews::Kept);
        let discard = Some(spare(SpareCommand::Discard));
        assert_eq!(rig.spare(), discard, "that was taken back");
        rig.hears_of_spare(SpareNews::Discarded);
        assert_eq!(rig.spare(), None);
    }

    #[test]
    fn a_spare_copy_knows_what_the_project_was_last_saved_as() {
        let mut rig = Rig::default();
        rig.edit();
        assert_eq!(rig.spare(), Some(keep(None, &rig.setup)));
        rig.hears_of_spare(SpareNews::Kept);
        rig.wish(Wish::Save);
        rig.chosen(Some(CHAIR));
        let old = rig.setup.clone();
        // Something else is changed before that is done.
        rig.setup.sheet = old.sheet.resized(0, 700.0);
        assert_eq!(rig.spare(), Some(keep(None, &rig.setup)));
        rig.hears_of_spare(SpareNews::Kept);
        rig.hear(&KernelResult::ProjectSaved {
            path: CHAIR.into(),
            setup: old,
        });
        assert_eq!(rig.spare(), Some(keep(Some(CHAIR), &rig.setup)));
    }

    #[test]
    fn the_spare_copy_stays_until_another_project_has_taken_its_place() {
        let mut rig = Rig::saved();
        rig.edit();
        rig.spare();
        rig.hears_of_spare(SpareNews::Kept);
        rig.wish(Wish::Open);
        rig.reply(Reply::Discard);
        rig.chosen(Some(CHAIR));
        // Anything copied now would be of the wrong project by the time it is.
        rig.edit();
        assert_eq!(rig.spare(), None);
        rig.fails("OpenProject");
        assert!(rig.spare().is_some(), "it is still the same one");
        rig.hears_of_spare(SpareNews::Kept);
        rig.project.dismiss();
        rig.wish(Wish::New);
        rig.reply(Reply::Discard);
        rig.is_opened(None);
        assert_eq!(rig.spare(), Some(spare(SpareCommand::Discard)));
    }

    #[test]
    fn a_spare_copy_that_cannot_be_made_is_told_of_once() {
        let mut rig = Rig::saved();
        rig.edit();
        rig.spare();
        assert_eq!(rig.fails("KeepSpare"), None);
        assert!(matches!(
            rig.project.notice(),
            Some(Notice::Failure { what, why })
                if what == NO_SPARE && why.starts_with("The disk is full. ")
        ));
        rig.project.dismiss();
        assert_eq!(rig.spare(), None, "it would only go wrong again");
        rig.edit();
        assert!(rig.spare().is_some(), "but there may be room by now");
        rig.fails("KeepSpare");
        assert_eq!(rig.project.notice(), None);
        rig.edit();
        assert!(rig.spare().is_some());
    }

    #[test]
    fn what_a_crash_left_is_offered_and_opened_only_if_it_is_wanted() {
        for (reply, command) in [
            (Reply::Recover, SpareCommand::Recover),
            (Reply::Discard, SpareCommand::Reject),
            (Reply::Cancel, SpareCommand::Leave),
        ] {
            let mut rig = Rig::default();
            assert_eq!(rig.hears_of_spare(SpareNews::NoneFound), None);
            assert_eq!(rig.project.notice(), None);
            let found = found(Some(BENCH));
            assert_eq!(rig.hears_of_spare(SpareNews::Found(found.clone())), None);
            assert_eq!(rig.project.notice(), Some(Notice::Spare(found)));
            assert_eq!(rig.wish(Wish::Save), None);
            assert_eq!(rig.spare(), None);
            assert_eq!(rig.reply(reply), Some(spare(command)));
            let waits = (reply == Reply::Recover).then_some(Notice::Wait);
            assert_eq!(rig.project.notice(), waits);
        }
        // Closing the window is no answer.
        let mut rig = Rig::default();
        rig.hears_of_spare(SpareNews::Found(found(None)));
        assert_eq!(rig.wish(Wish::Close), Some(Errand::LeaveApp));
    }

    #[test]
    fn a_recovered_project_is_unsaved_until_it_is_saved() {
        let mut rig = Rig::default();
        rig.hears_of_spare(SpareNews::Found(found(Some(BENCH))));
        rig.reply(Reply::Recover);
        assert_eq!(rig.wish(Wish::New), None);
        assert_eq!(rig.wish(Wish::Close), Some(Errand::LeaveApp));
        rig.opens(Some(BENCH), false);
        assert_eq!(rig.project.notice(), None);
        assert_eq!(rig.title(), "Garden bench • IntuitiveCAD");
        assert_eq!(rig.spare(), None, "the copy is already there");
        assert_eq!(rig.wish(Wish::Close), None);
        assert!(rig.is_asking());
        assert_eq!(
            rig.reply(Reply::Save),
            Some(Errand::Send(KernelCommand::SaveProject {
                path: BENCH.into(),
                setup: rig.setup.clone(),
            }))
        );
        rig.is_saved(BENCH);
        assert_eq!(rig.title(), "Garden bench - IntuitiveCAD");
        assert_eq!(rig.spare(), Some(spare(SpareCommand::Discard)));
    }

    #[test]
    fn what_cannot_be_recovered_says_why() {
        let mut rig = Rig::default();
        rig.hears_of_spare(SpareNews::Found(found(Some(BENCH))));
        rig.reply(Reply::Recover);
        rig.fails("RecoverSpare");
        assert!(matches!(
            rig.project.notice(),
            Some(Notice::Failure { what, .. }) if what == "Garden bench could not be recovered"
        ));
        assert_eq!(rig.title(), "Untitled - IntuitiveCAD");

        let mut rig = Rig::default();
        rig.hears_of_spare(SpareNews::Found(found(None)));
        rig.reply(Reply::Discard);
        rig.fails("RejectSpare");
        assert!(matches!(
            rig.project.notice(),
            Some(Notice::Failure { what, .. }) if what == "The recovery copy could not be deleted"
        ));
    }

    /// The project before would be gone without a word.
    #[test]
    fn nothing_is_offered_once_there_is_work_to_lose() {
        let (mut edited, mut busy) = (Rig::default(), Rig::default());
        edited.edit();
        busy.is_busy = true;
        for mut rig in [edited, busy] {
            let offer = rig.hears_of_spare(SpareNews::Found(found(None)));
            assert_eq!(offer, Some(spare(SpareCommand::Leave)));
            assert_eq!(rig.project.notice(), None);
        }
    }
}
