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
