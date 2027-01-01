//! What the user would rather have, in every project on this computer.

use std::mem;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::own_file::OwnFile;

#[derive(Debug, Default)]
pub struct Preferences {
    file: OwnFile,
    kept: Kept,
    /// The folder that is being looked for, which can take a while on a network.
    sought: Option<PathBuf>,
    remark: Option<Remark>,
    /// Whether they are not in the file as they are here.
    is_only_here: bool,
    /// Whether the window for choosing the folder is open, or about to be.
    is_choosing: bool,
}

/// What goes in the file.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    projects_folder: Option<PathBuf>,
}

/// Something that the user should know about the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Remark {
    /// It was there when it was chosen, but is not any more, or not at the moment.
    Missing,
    /// There is none like the one that was typed.
    NoFolder(String),
    /// It is only known until the app is closed.
    NotKept,
}

/// What a window for choosing a file is there for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Open,
    Save,
}

impl Preferences {
    pub fn new(file: Option<PathBuf>) -> Self {
        let mut preferences = Self {
            file: OwnFile::new(file),
            ..Self::default()
        };
        preferences.refresh();
        preferences
    }

    /// Takes in what was changed in other windows.
    pub fn refresh(&mut self) {
        if !self.is_only_here
            && let Some(kept) = self.file.read()
        {
            self.kept = kept;
        }
    }

    /// The folder to show, which is the new one while that is still being looked for.
    pub fn projects_folder(&self) -> Option<&Path> {
        let folder = self.sought.as_ref().or(self.kept.projects_folder.as_ref());
        folder.map(PathBuf::as_path)
    }

    pub fn remark(&self) -> Option<&Remark> {
        self.remark.as_ref()
    }

    /// Returns whether the window for choosing the folder is to open, which it is not twice.
    pub fn start_choosing(&mut self) -> bool {
        !mem::replace(&mut self.is_choosing, true)
    }

    /// Goes on once that window is closed again.
    pub fn chosen(&mut self, folder: Option<PathBuf>) {
        self.is_choosing = false;
        if folder.is_some() {
            self.set_projects_folder(folder);
        }
    }

    /// Takes a folder that is known to be there, or none to go without.
    pub fn set_projects_folder(&mut self, folder: Option<PathBuf>) {
        self.refresh();
        self.kept.projects_folder = folder;
        self.sought = None;
        self.is_only_here = !self.file.write(&self.kept);
        self.remark = self.is_only_here.then_some(Remark::NotKept);
    }

    /// Takes in what was typed. Returns the folder to look for, before [`Self::looked`] sets it.
    pub fn typed(&mut self, typed: &str) -> Option<PathBuf> {
        // Windows puts these round a path that is copied from a folder.
        let typed = typed.trim().trim_matches('"').trim();
        if typed.is_empty() {
            self.set_projects_folder(None);
            return None;
        }
        // The windows for choosing a file only know the kind of slash that this makes of each.
        let folder: PathBuf = Path::new(typed).components().collect();
        let is_whole = folder.is_absolute();
        self.sought = is_whole.then_some(folder);
        self.remark = (!is_whole).then(|| Remark::NoFolder(typed.to_owned()));
        self.sought.clone()
    }

    /// Returns the folder to look for, to tell with [`Self::looked`] whether it is still there.
    pub fn look_again(&mut self) -> Option<PathBuf> {
        self.remark = None;
        self.sought = self.kept.projects_folder.clone();
        self.sought.clone()
    }

    /// Goes on from looking for a folder, unless something else has been chosen since.
    pub fn looked(&mut self, folder: PathBuf, is_there: bool) {
        if self.sought.as_ref() != Some(&folder) {
            return;
        }
        self.sought = None;
        let is_kept = self.kept.projects_folder.as_ref() == Some(&folder);
        match (is_there, is_kept) {
            (true, true) => self.remark = None,
            (true, false) => self.set_projects_folder(Some(folder)),
            (false, true) => self.remark = Some(Remark::Missing),
            (false, false) => {
                let folder = folder.to_string_lossy().into_owned();
                self.remark = Some(Remark::NoFolder(folder));
            }
        }
    }

    /// Where a window for choosing a file is to start: in the first of these that is there. What is
    /// saved goes with the project once that is in the file `project`.
    pub fn places(&self, project: Option<&Path>, purpose: Purpose) -> Vec<PathBuf> {
        let preferred = self.kept.projects_folder.clone();
        let beside = project.and_then(Path::parent).map(Path::to_owned);
        let places = match purpose {
            Purpose::Open => [preferred, beside],
            Purpose::Save => [beside, preferred],
        };
        places.into_iter().flatten().collect()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;

    const FOLDER: &str = r"D:\Workshop\Projects";

    fn folder() -> TempDir {
        tempfile::tempdir().expect("a folder")
    }

    /// A window that keeps them in a folder, which nothing makes beforehand.
    fn window(folder: &TempDir) -> Preferences {
        let file = folder.path().join("IntuitiveCAD").join("Preferences.json");
        Preferences::new(Some(file))
    }

    /// Types a folder that is there, or not.
    fn type_in(preferences: &mut Preferences, typed: &str, is_there: bool) {
        let sought = preferences.typed(typed).expect("a folder to look for");
        preferences.looked(sought, is_there);
    }

    #[test]
    fn a_folder_that_is_there_is_kept_for_every_window() {
        for typed in [
            FOLDER,
            r" D:\Workshop\Projects\ ",
            r#""D:\Workshop\Projects""#,
            "D:/Workshop/Projects",
        ] {
            let folder = folder();
            let (mut first, mut second) = (window(&folder), window(&folder));
            assert_eq!(first.projects_folder(), None);
            type_in(&mut first, typed, true);
            assert_eq!(first.remark(), None);
            second.refresh();
            for window in [&first, &second, &window(&folder)] {
                let kept = window.projects_folder().and_then(Path::to_str);
                assert_eq!(kept, Some(FOLDER), "{typed}");
            }
            assert_eq!(first.typed("  "), None, "nothing typed is no folder");
            assert_eq!(window(&folder).projects_folder(), None);
        }
    }

    #[test]
    fn a_folder_that_is_not_there_leaves_the_one_before() {
        let folder = folder();
        let mut preferences = window(&folder);
        preferences.set_projects_folder(Some(FOLDER.into()));
        type_in(&mut preferences, r"D:\Wrokshop", false);
        let objection = Remark::NoFolder(r"D:\Wrokshop".into());
        assert_eq!(preferences.remark(), Some(&objection));
        assert_eq!(preferences.projects_folder(), Some(Path::new(FOLDER)));
        // Where that would be depends on where the app was started from.
        assert_eq!(preferences.typed("Workshop"), None);
        let objection = Remark::NoFolder("Workshop".into());
        assert_eq!(preferences.remark(), Some(&objection));
        assert_eq!(
            window(&folder).projects_folder(),
            Some(Path::new(FOLDER)),
            "nor is it kept"
        );
    }

    #[test]
    fn a_folder_that_has_gone_is_kept_for_when_it_is_back() {
        let mut preferences = window(&folder());
        assert_eq!(preferences.look_again(), None, "there is none to miss");
        preferences.set_projects_folder(Some(FOLDER.into()));
        for (is_there, remark) in [(false, Some(Remark::Missing)), (true, None)] {
            let sought = preferences.look_again().expect("one to look for");
            preferences.looked(sought, is_there);
            assert_eq!(preferences.remark(), remark.as_ref());
            assert_eq!(preferences.projects_folder(), Some(Path::new(FOLDER)));
        }
    }

    #[test]
    fn what_is_chosen_last_counts_however_long_the_looking_takes() {
        let mut preferences = window(&folder());
        let slow = preferences.typed(r"\\server\Shared").expect("looked for");
        assert_eq!(preferences.projects_folder(), Some(&*slow), "shown already");
        preferences.set_projects_folder(Some(FOLDER.into()));
        preferences.looked(slow, true);
        assert_eq!(preferences.projects_folder(), Some(Path::new(FOLDER)));
    }

    #[test]
    fn it_is_said_when_they_cannot_be_kept() {
        let mut preferences = Preferences::new(None);
        preferences.set_projects_folder(Some(FOLDER.into()));
        assert_eq!(preferences.projects_folder(), Some(Path::new(FOLDER)));
        assert_eq!(preferences.remark(), Some(&Remark::NotKept));
    }

    #[test]
    fn what_cannot_be_kept_lasts_until_the_app_is_closed() {
        let folder = folder();
        let mut preferences = window(&folder);
        preferences.set_projects_folder(Some(FOLDER.into()));
        // In the way of the next file.
        let obstacle = folder.path().join("IntuitiveCAD/Preferences.json.saving");
        fs::create_dir(&obstacle).expect("made");
        preferences.set_projects_folder(Some(r"E:\Jobs".into()));
        assert_eq!(preferences.remark(), Some(&Remark::NotKept));
        preferences.refresh();
        assert_eq!(preferences.projects_folder(), Some(Path::new(r"E:\Jobs")));
        fs::remove_dir(&obstacle).expect("removed");
        preferences.set_projects_folder(None);
        window(&folder).set_projects_folder(Some(FOLDER.into()));
        preferences.refresh();
        assert_eq!(preferences.projects_folder(), Some(Path::new(FOLDER)));
    }

    #[test]
    fn one_window_for_choosing_it_is_open_at_a_time() {
        let mut preferences = window(&folder());
        assert!(preferences.start_choosing());
        assert!(!preferences.start_choosing(), "one is on its way");
        preferences.chosen(Some(FOLDER.into()));
        assert!(preferences.start_choosing());
        preferences.chosen(None);
        assert!(preferences.start_choosing());
        assert_eq!(preferences.projects_folder(), Some(Path::new(FOLDER)));
    }

    #[test]
    fn damaged_ones_are_as_good_as_none() {
        let folder = folder();
        let mut preferences = window(&folder);
        preferences.set_projects_folder(Some(FOLDER.into()));
        let file = folder.path().join("IntuitiveCAD").join("Preferences.json");
        fs::write(file, r#"{"projects_fol"#).expect("written");
        let mut next = window(&folder);
        assert_eq!(next.projects_folder(), None);
        next.set_projects_folder(Some(FOLDER.into()));
        assert_eq!(window(&folder).projects_folder(), Some(Path::new(FOLDER)));
    }

    #[test]
    fn windows_for_files_start_in_the_folder_or_beside_the_project() {
        const BESIDE: &str = r"E:\Jobs";
        let project = Path::new(BESIDE).join("Bench.icad");
        let mut preferences = window(&folder());
        let check = |preferences: &Preferences, project, [to_open, to_save]: [&[&str]; 2]| {
            let places = |purpose| preferences.places(project, purpose);
            let expected = |places: &[&str]| places.iter().map(PathBuf::from).collect::<Vec<_>>();
            assert_eq!(places(Purpose::Open), expected(to_open));
            assert_eq!(places(Purpose::Save), expected(to_save));
        };
        check(&preferences, None, [&[], &[]]);
        check(&preferences, Some(&project), [&[BESIDE], &[BESIDE]]);
        preferences.set_projects_folder(Some(FOLDER.into()));
        check(&preferences, None, [&[FOLDER], &[FOLDER]]);
        let both: [&[&str]; 2] = [&[FOLDER, BESIDE], &[BESIDE, FOLDER]];
        check(&preferences, Some(&project), both);
    }
}
