//! Keeps a spare copy of a project with unsaved changes, for when the app never gets to ask about
//! them. A copy that is still there with no app running that it belongs to was left by a crash.

use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use super::project_file::{self, Copied, trouble};
use super::protocol::Found;
use super::shape::Outcome;
use super::timeline::Timeline;
use crate::workspace::Workspace;

const COPY: &str = "icad";
const CLAIM: &str = "lock";
const GONE: &str = "The copy is no longer there.";
const NOWHERE: &str = "Windows does not say where to put it.";

/// Where one copy goes. Windows gives up the claim however the app ends, so that another can tell.
#[derive(Debug)]
struct Place {
    copy: PathBuf,
    _claim: File,
}

impl Place {
    /// `None` if it belongs to an app that is still running.
    fn claim(copy: PathBuf) -> io::Result<Option<Self>> {
        // The copy itself is replaced each time, so it cannot be what is held on to.
        let file = copy.with_extension(CLAIM);
        let mut options = File::options();
        let claim = options
            .create(true)
            .truncate(false)
            .write(true)
            .open(file)?;
        match claim.try_lock() {
            Ok(()) => Ok(Some(Self {
                copy,
                _claim: claim,
            })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    fn clear(&self) -> Outcome<()> {
        match fs::remove_file(&self.copy) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                log::warn!(error:%; "Spare copy could not be deleted");
                Err(trouble(&error, GONE))
            }
            _ => Ok(()),
        }
    }

    fn found(&self) -> Outcome<Found> {
        let original = project_file::read_copy(&self.copy)?.original;
        let changed = |path: &Path| fs::metadata(path)?.modified();
        let made = changed(&self.copy).map_err(|error| trouble(&error, GONE))?;
        let saved = original.as_deref().map(changed);
        Ok(Found {
            is_outdated: saved.is_some_and(|saved| saved.is_ok_and(|saved| saved > made)),
            original,
            made,
        })
    }
}

/// The copy of this app, and those that others left behind.
#[derive(Debug, Default)]
pub struct Spares {
    /// `None` if Windows does not say where such files go.
    folder: Option<PathBuf>,
    own: Option<Place>,
    /// The newest comes last, and is the one being asked about.
    left: Vec<(Found, Place)>,
}

impl Spares {
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self {
            folder,
            ..Self::default()
        }
    }

    /// Looks for copies left by a crash, and tells of the newest.
    pub fn find(&mut self) -> Option<Found> {
        // There is no such folder until something is kept.
        let files = fs::read_dir(self.folder.as_ref()?).ok()?;
        let paths = files.flatten().map(|file| file.path());
        let copies = paths.filter(|path| path.extension().is_some_and(|ending| ending == COPY));
        for copy in copies {
            match Place::claim(copy) {
                Ok(Some(place)) => {
                    // One that cannot be read may still be of use to a newer version.
                    let found = place.found().ok();
                    self.left.extend(found.map(|found| (found, place)));
                }
                Ok(None) => {}
                Err(error) => log::warn!(error:%; "Spare copy could not be looked into"),
            }
        }
        self.left.sort_by_key(|(found, _)| found.made);
        self.next()
    }

    /// Puts the copy of this app in the place of the one before.
    pub fn keep(
        &mut self,
        original: Option<PathBuf>,
        sheet: &Workspace,
        history: &Timeline,
    ) -> Outcome<()> {
        if self.own.is_none() {
            let folder = self.folder.as_ref().ok_or(NOWHERE)?;
            let free = free_place(folder).map_err(|error| {
                log::warn!(error:%; "No place for a spare copy");
                trouble(&error, "The folder for it is no longer there.")
            })?;
            self.own = Some(free);
        }
        let own = self.own.as_ref().ok_or(NOWHERE)?;
        project_file::write_copy(&own.copy, original.as_deref(), sheet, history)
    }

    /// Deletes the copy of this app.
    pub fn discard(&self) -> Outcome<()> {
        self.own.as_ref().map_or(Ok(()), Place::clear)
    }

    /// Reads the copy that was found.
    pub fn open(&self) -> Outcome<Copied> {
        let (_, place) = self.left.last().ok_or(GONE)?;
        project_file::read_copy(&place.copy)
    }

    /// Makes the copy that was found that of this app, and leaves any others for another time.
    pub fn adopt(&mut self) {
        self.own = self.left.pop().map(|(_, place)| place);
        self.left.clear();
    }

    /// Deletes the copy that was found, and tells of the next.
    pub fn reject(&mut self) -> Outcome<Option<Found>> {
        if let Some((_, place)) = self.left.last() {
            place.clear()?;
        }
        Ok(self.leave())
    }

    /// Leaves the copy that was found for another time, and tells of the next.
    pub fn leave(&mut self) -> Option<Found> {
        self.left.pop();
        self.next()
    }

    fn next(&self) -> Option<Found> {
        self.left.last().map(|(found, _)| found.clone())
    }
}

/// The first place with no copy in it that no other app has.
fn free_place(folder: &Path) -> io::Result<Place> {
    fs::create_dir_all(folder)?;
    let mut number = 0_u32;
    loop {
        let copy = folder.join(format!("{number}.{COPY}"));
        if let Some(place) = Place::claim(copy)?
            && !place.copy.try_exists()?
        {
            return Ok(place);
        }
        number += 1;
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use tempfile::TempDir;

    use super::super::protocol::{BodyId, KernelCommand};
    use super::*;

    /// An app that keeps its copies in a folder. Dropping it is as good as a crash.
    fn app(folder: &TempDir) -> Spares {
        // Nothing makes the folder beforehand.
        Spares::new(Some(folder.path().join("Recovery")))
    }

    fn folder() -> TempDir {
        tempfile::tempdir().expect("a folder")
    }

    /// Some history, of which the length tells one from another.
    fn history(length: usize) -> Timeline {
        let mut history = Timeline::default();
        for _ in 0..length {
            history.add(KernelCommand::SnapToFloor { body: BodyId(0) });
        }
        history
    }

    fn keep(app: &mut Spares, original: Option<&Path>, length: usize) {
        let original = original.map(Path::to_owned);
        app.keep(original, &Workspace::default(), &history(length))
            .expect("kept");
    }

    /// What a copy is of, and how long its history is.
    fn opened(app: &Spares) -> (Option<PathBuf>, usize) {
        let copied = app.open().expect("a copy");
        (copied.original, copied.history.past().rows.len())
    }

    /// Makes a copy look as if it was made this much earlier.
    fn age(app: &Spares, by: Duration) {
        let copy = &app.own.as_ref().expect("a copy").copy;
        let file = File::options().write(true).open(copy).expect("there");
        file.set_modified(SystemTime::now() - by).expect("allowed");
    }

    #[test]
    fn a_crash_leaves_the_last_copy_to_be_found() {
        let folder = folder();
        let bench = folder.path().join("Garden bench.icad");
        let mut first = app(&folder);
        assert_eq!(first.find(), None, "nothing was ever kept");
        keep(&mut first, Some(&bench), 1);
        keep(&mut first, Some(&bench), 2);
        drop(first);

        let mut second = app(&folder);
        let found = second.find().expect("a copy");
        assert_eq!(found.original.as_deref(), Some(bench.as_path()));
        assert!(found.made.elapsed().expect("past") < Duration::from_secs(60));
        assert!(!found.is_outdated);
        assert_eq!(opened(&second), (Some(bench.clone()), 2));
        assert!(!bench.exists(), "the project's own file is left alone");
        // It stays where it is until it is no longer needed.
        second.adopt();
        drop(second);
        let mut third = app(&folder);
        assert!(third.find().is_some());
        third.adopt();
        keep(&mut third, None, 3);
        drop(third);
        let mut fourth = app(&folder);
        assert_eq!(fourth.find().expect("just the one").original, None);
        assert_eq!(opened(&fourth), (None, 3));
        fourth.adopt();
        fourth.discard().expect("deleted");
        drop(fourth);
        assert_eq!(app(&folder).find(), None);
    }

    #[test]
    fn a_copy_of_an_app_that_is_running_is_not_found_nor_written_over() {
        let folder = folder();
        let mut first = app(&folder);
        keep(&mut first, None, 1);
        let mut second = app(&folder);
        assert_eq!(second.find(), None);
        keep(&mut second, None, 2);
        drop(first);
        let mut third = app(&folder);
        assert!(third.find().is_some());
        assert_eq!(opened(&third), (None, 1));
        // While it is being asked about, no other app asks as well or takes its place.
        let mut fourth = app(&folder);
        assert_eq!(fourth.find(), None);
        keep(&mut fourth, None, 3);
        assert_eq!(opened(&third), (None, 1));
    }

    #[test]
    fn several_copies_are_told_of_one_at_a_time_from_the_newest() {
        let folder = folder();
        let mut apps = [app(&folder), app(&folder), app(&folder)];
        for (index, app) in apps.iter_mut().enumerate() {
            keep(app, None, index + 1);
            age(app, Duration::from_hours(index as u64));
        }
        drop(apps);
        let mut next = app(&folder);
        assert!(next.find().is_some());
        assert_eq!(opened(&next), (None, 1));
        assert!(next.leave().is_some());
        assert_eq!(opened(&next), (None, 2));
        assert!(next.reject().expect("deleted").is_some());
        assert_eq!(opened(&next), (None, 3));
        // Work that follows leaves the one that was put off alone.
        assert_eq!(next.leave(), None);
        keep(&mut next, None, 4);
        next.discard().expect("deleted");
        drop(next);
        let mut last = app(&folder);
        assert!(last.find().is_some());
        assert_eq!(opened(&last), (None, 1));
        last.adopt();
        assert!(app(&folder).find().is_some(), "the other is still there");
    }

    #[test]
    fn a_copy_older_than_the_file_it_is_of_says_so() {
        let folder = folder();
        let bench = folder.path().join("Garden bench.icad");
        let mut first = app(&folder);
        keep(&mut first, Some(&bench), 1);
        age(&first, Duration::from_hours(1));
        drop(first);
        fs::write(&bench, "saved since").expect("written");
        assert!(app(&folder).find().expect("a copy").is_outdated);
    }

    #[test]
    fn a_damaged_copy_is_neither_offered_nor_written_over() {
        let folder = folder();
        let mut first = app(&folder);
        keep(&mut first, None, 1);
        let copy = first.own.as_ref().expect("a copy").copy.clone();
        drop(first);
        fs::write(&copy, "half").expect("written");
        let mut second = app(&folder);
        assert_eq!(second.find(), None);
        keep(&mut second, None, 1);
        assert_eq!(fs::read(&copy).expect("there"), b"half");
    }

    #[test]
    fn a_copy_that_cannot_be_made_says_why() {
        let mut nowhere = Spares::default();
        assert_eq!(nowhere.find(), None);
        assert!(
            nowhere
                .keep(None, &Workspace::default(), &history(1))
                .is_err()
        );
        nowhere.discard().expect("nothing to delete");
        // A file where the folder should be.
        let folder = folder();
        fs::write(folder.path().join("Recovery"), "").expect("written");
        let mut blocked = app(&folder);
        assert!(
            blocked
                .keep(None, &Workspace::default(), &history(1))
                .is_err()
        );
    }
}
