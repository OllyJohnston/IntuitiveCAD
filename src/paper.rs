//! Puts the cut list in a PDF file where the user wants it, and opens that.

use std::env;
use std::os::windows::process::CommandExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cut_list::pages::Handout;
use crate::export::{Format, Outcome, name_of};
use crate::files::{replace, trouble};
use crate::pdf::{self, Fonts};

/// Saves it in a file, if any is `chosen`, and has that opened with `open`. This takes a moment.
pub fn save(handout: &Handout, chosen: Option<PathBuf>, open: impl FnOnce(&Path)) -> Outcome {
    let Some(path) = chosen else {
        return Outcome::NotChosen;
    };
    let path = Format::CutList.with_ending(path);
    let name = name_of(&path);
    let failed = |why| Outcome::failed(&name, why);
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
    Outcome::Saved(name)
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
}
