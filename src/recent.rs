//! Remembers where the last few projects are, so that they can be opened again without looking.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use crate::project::name_of;

const SHOWN: usize = 8;
/// One more than are shown, as the project that is open already is left out.
const KEPT: usize = SHOWN + 1;

/// A project to choose from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// The folder that it is in, from the user's own folder if it is somewhere in there.
    pub folder: String,
    pub path: PathBuf,
}

#[derive(Debug, Default)]
pub struct Recent {
    /// Where the list is kept, if there is anywhere to put it.
    file: Option<PathBuf>,
    /// The user's own folder.
    home: Option<PathBuf>,
    /// The latest first.
    paths: Vec<PathBuf>,
}

impl Recent {
    pub fn new(file: Option<PathBuf>, home: Option<PathBuf>) -> Self {
        let mut recent = Self {
            file,
            home,
            paths: Vec::new(),
        };
        recent.refresh();
        recent
    }

    /// Takes in what other windows have done to the list.
    pub fn refresh(&mut self) {
        let Some(file) = &self.file else {
            return;
        };
        match fs::read(file) {
            Ok(list) => {
                // A damaged list is of no use, and the next project starts another.
                self.paths = serde_json::from_slice(&list).unwrap_or_else(|error| {
                    log::warn!(error:%; "Recent projects could not be read");
                    Vec::new()
                });
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => log::warn!(error:%; "Recent projects could not be read"),
        }
    }

    /// Puts a project first, wherever it was before.
    pub fn add(&mut self, path: &Path) {
        // A name that is no proper text cannot be kept.
        if path.to_str().is_none() {
            return;
        }
        self.change(|paths| {
            paths.retain(|own| !is_same(own, path));
            paths.insert(0, path.to_owned());
            paths.truncate(KEPT);
        });
    }

    pub fn forget(&mut self, path: &Path) {
        self.change(|paths| paths.retain(|own| !is_same(own, path)));
    }

    pub fn clear(&mut self) {
        self.change(Vec::clear);
    }

    /// What there is to choose from while the project in the file `current` is open.
    pub fn others(&self, current: Option<&Path>) -> Vec<Entry> {
        let is_open = |path: &Path| current.is_some_and(|current| is_same(path, current));
        let others = self.paths.iter().filter(|path| !is_open(path));
        others.take(SHOWN).map(|path| self.entry(path)).collect()
    }

    fn entry(&self, path: &Path) -> Entry {
        let folder = path.parent().unwrap_or(path);
        let home = self.home.as_deref();
        let own = home.and_then(|home| rest_after(home, folder));
        let own = own.filter(|rest| !rest.as_os_str().is_empty());
        Entry {
            name: name_of(Some(path)),
            folder: own.unwrap_or(folder).to_string_lossy().into_owned(),
            path: path.to_owned(),
        }
    }

    /// Changes the list as it is now, whichever window did that last, and keeps it.
    fn change(&mut self, change: impl FnOnce(&mut Vec<PathBuf>)) {
        self.refresh();
        change(&mut self.paths);
        if let Some(file) = &self.file
            && let Err(error) = write(file, &self.paths)
        {
            log::warn!(error:%; "Recent projects could not be kept");
        }
    }
}

/// Swaps the list for another, so that no other window ever finds half of one.
fn write(file: &Path, paths: &[PathBuf]) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let unfinished = file.with_added_extension("saving");
    fs::write(&unfinished, serde_json::to_vec(paths)?)?;
    fs::rename(&unfinished, file)
}

fn is_same(path: &Path, other: &Path) -> bool {
    rest_after(path, other).is_some_and(|rest| rest.as_os_str().is_empty())
}

/// What is left of a path past the start of it, if it does start like that. Windows does not mind
/// capitals.
fn rest_after<'a>(start: &Path, path: &'a Path) -> Option<&'a Path> {
    let mut parts = path.components();
    for wanted in start.components() {
        let [part, wanted] =
            [parts.next()?, wanted].map(|part| part.as_os_str().to_string_lossy().to_lowercase());
        if part != wanted {
            return None;
        }
    }
    Some(parts.as_path())
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn folder() -> TempDir {
        tempfile::tempdir().expect("a folder")
    }

    /// A window that keeps its list in a folder, which nothing makes beforehand.
    fn window(folder: &TempDir) -> Recent {
        let file = folder.path().join("IntuitiveCAD").join("Recent.json");
        Recent::new(Some(file), Some("C:/Users/Sam".into()))
    }

    fn names(recent: &Recent) -> Vec<String> {
        let entries = recent.others(None).into_iter();
        entries.map(|entry| entry.name).collect()
    }

    #[test]
    fn the_last_projects_are_remembered_with_the_latest_first() {
        let folder = folder();
        let mut recent = window(&folder);
        assert_eq!(names(&recent), [""; 0]);
        for path in ["C:/Work/Chair.icad", "C:/Work/Bench.icad", "D:/Shelf.icad"] {
            recent.add(Path::new(path));
        }
        assert_eq!(names(&window(&folder)), ["Shelf", "Bench", "Chair"]);
        // The same file, however its name is written.
        recent.add(Path::new("c:/work/CHAIR.icad"));
        assert_eq!(names(&window(&folder)), ["CHAIR", "Shelf", "Bench"]);
        recent.forget(Path::new("D:/shelf.icad"));
        assert_eq!(names(&window(&folder)), ["CHAIR", "Bench"]);
        recent.clear();
        assert_eq!(names(&recent), [""; 0]);
        assert_eq!(names(&window(&folder)), [""; 0]);
    }

    #[test]
    fn eight_are_shown_and_never_the_one_that_is_open() {
        let mut recent = window(&folder());
        for number in 1..=12 {
            recent.add(&PathBuf::from(format!("C:/Work/{number}.icad")));
        }
        let latest = ["12", "11", "10", "9", "8", "7", "6", "5"];
        assert_eq!(names(&recent), latest);
        let others = recent.others(Some(Path::new("C:/Work/12.icad")));
        assert_eq!(others.len(), 8);
        assert_eq!((&*others[0].name, &*others[7].name), ("11", "4"));
    }

    #[test]
    fn each_is_shown_with_the_folder_it_is_in() {
        let mut recent = window(&folder());
        for (path, expected) in [
            (
                r"C:\Users\Sam\Documents\Projects\Bench.icad",
                r"Documents\Projects",
            ),
            (r"c:\users\sam\Desktop\Bench.icad", "Desktop"),
            (r"C:\Users\Sam\Bench.icad", r"C:\Users\Sam"),
            (r"C:\Users\Samuel\Bench.icad", r"C:\Users\Samuel"),
            (r"D:\Bench.icad", r"D:\"),
            (
                r"\\server\shared\Timber\Bench.icad",
                r"\\server\shared\Timber",
            ),
        ] {
            recent.add(Path::new(path));
            let entry = &recent.others(None)[0];
            assert_eq!((&*entry.name, &*entry.folder), ("Bench", expected));
            assert_eq!(entry.path, Path::new(path));
        }
    }

    #[test]
    fn windows_that_are_open_at_once_share_the_list() {
        let folder = folder();
        let (mut first, mut second) = (window(&folder), window(&folder));
        first.add(Path::new("C:/Work/Chair.icad"));
        second.add(Path::new("C:/Work/Bench.icad"));
        assert_eq!(names(&second), ["Bench", "Chair"]);
        first.refresh();
        assert_eq!(names(&first), ["Bench", "Chair"]);
    }

    #[test]
    fn a_list_that_cannot_be_kept_or_read_is_no_trouble() {
        let mut nowhere = Recent::default();
        nowhere.add(Path::new("C:/Work/Chair.icad"));
        nowhere.refresh();
        assert_eq!(names(&nowhere), ["Chair"], "until the app is closed");

        let folder = folder();
        let mut recent = window(&folder);
        recent.add(Path::new("C:/Work/Chair.icad"));
        let file = recent.file.clone().expect("a file");
        fs::write(&file, "half a li").expect("written");
        let mut next = window(&folder);
        assert_eq!(names(&next), [""; 0]);
        next.add(Path::new("C:/Work/Bench.icad"));
        assert_eq!(names(&window(&folder)), ["Bench"]);
    }
}
