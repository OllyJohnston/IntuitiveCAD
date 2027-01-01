//! Writes files so that nothing is lost if that goes wrong, and says why it did.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::Path;

/// What the name of a file ends with until all of it is there.
const UNFINISHED: &str = "saving";

/// Swaps a file for another once all of that is safely on the disk.
pub fn replace(path: &Path, file: &[u8]) -> io::Result<()> {
    if fs::metadata(path).is_ok_and(|there| there.permissions().readonly()) {
        return Err(ErrorKind::ReadOnlyFilesystem.into());
    }
    let unfinished = path.with_added_extension(UNFINISHED);
    let write = || {
        let mut new = File::create(&unfinished)?;
        new.write_all(file)?;
        new.sync_all()?;
        drop(new);
        fs::rename(&unfinished, path)
    };
    let written = write().inspect_err(|_| {
        // It may not be there at all, and is of no use if it is.
        let _ = fs::remove_file(&unfinished);
    });
    // Windows only says that another program has the file to itself when asked to write in it.
    written.map_err(|error| {
        let to_write = File::options().write(true).open(path);
        to_write.err().filter(is_in_use).unwrap_or(error)
    })
}

/// Calls a file something else in the same folder, or says in words for the user why it cannot be.
pub fn rename(from: &Path, to: &Path) -> Result<(), String> {
    // Windows would put it in the place of the other one without a word.
    let is_taken = fs::symlink_metadata(to).is_ok();
    // Another way to write the same name in capitals is free, as it is its own.
    let [own, new] = [from, to].map(|path| path.to_string_lossy().to_lowercase());
    if is_taken && own != new {
        return Err("There is a file of that name in the same folder already.".into());
    }
    fs::rename(from, to).map_err(|error| {
        log::warn!(error:%; "File could not be renamed");
        trouble(&error, "The file is no longer there.")
    })
}

/// Why no file can have this name, in words for the user, if it cannot.
pub fn objection_to(name: &str) -> Option<&'static str> {
    const NEVER: [char; 9] = ['\\', '/', ':', '*', '?', '"', '<', '>', '|'];
    const DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];
    const PORTS: [&str; 2] = ["com", "lpt"];
    if name.contains(|part: char| NEVER.contains(&part) || part.is_control()) {
        return Some("A name cannot have any of these in it: \\ / : * ? \" < > |");
    }
    if name.ends_with('.') {
        return Some("A name cannot end with a full stop.");
    }
    let start = name.split('.').next().unwrap_or_default();
    let start = start.trim_end().to_lowercase();
    let is_port = PORTS.iter().any(|port| {
        let number = start.strip_prefix(port);
        number.is_some_and(|number| {
            number.chars().count() == 1 && !number.starts_with(char::is_alphabetic)
        })
    });
    let is_kept = DEVICES.contains(&start.as_str()) || is_port;
    is_kept.then_some("Windows keeps that name for itself.")
}

/// Whether another program has the file to itself.
fn is_in_use(error: &io::Error) -> bool {
    const SHARING_VIOLATION: i32 = 32;
    error.raw_os_error() == Some(SHARING_VIOLATION)
}

/// Why a file could not be used, in words for the user.
pub fn trouble(error: &io::Error, gone: &str) -> String {
    if is_in_use(error) {
        return "Another program is using the file.".into();
    }
    match error.kind() {
        ErrorKind::NotFound => gone.into(),
        ErrorKind::PermissionDenied => "Windows does not allow it there.".into(),
        ErrorKind::ReadOnlyFilesystem => "The file is read-only.".into(),
        ErrorKind::StorageFull => "The disk is full.".into(),
        _ => format!("Windows says: {error}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_renamed_without_replacing_another() {
        let folder = tempfile::tempdir().expect("a folder");
        let [bench, chair, other] =
            ["Bench.icad", "chair.icad", "Chair.icad"].map(|name| folder.path().join(name));
        fs::write(&bench, "bench").expect("a file");
        rename(&bench, &chair).expect("a free name");
        rename(&chair, &other).expect("only the capitals");
        let names = fs::read_dir(folder.path()).expect("a folder");
        let names = names.map(|entry| entry.expect("a file").file_name());
        assert_eq!(Vec::from_iter(names), ["Chair.icad"]);

        fs::write(&bench, "another").expect("a file");
        let why = rename(&other, &bench).expect_err("it is taken");
        assert!(why.contains("already"), "{why}");
        assert_eq!(fs::read(&bench).expect("a file"), b"another");
        fs::remove_file(&other).expect("a file");
        let why = rename(&other, &chair).expect_err("it is gone");
        assert_eq!(why, "The file is no longer there.");
    }

    #[test]
    fn only_names_that_windows_allows_are_taken() {
        for name in [
            "Bench",
            "Shelf v1.2",
            "Contents",
            "Com",
            "Com 12",
            "Größe",
            "2 × 4",
        ] {
            assert_eq!(objection_to(name), None, "{name}");
        }
        for name in [
            "a/b", "..", "a\\b", "a:b", "What?", "a\tb", "Bench.", "con", "Nul.old", "COM1",
            "lpt9.x",
        ] {
            assert!(objection_to(name).is_some(), "{name}");
        }
    }
}
