//! Small files that the app keeps for itself, apart from any project.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Where one of them is, if there is anywhere to put it.
#[derive(Clone, Debug, Default)]
pub struct OwnFile(Option<PathBuf>);

impl OwnFile {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self(path)
    }

    /// What is in it, or `None` if that cannot be told. A damaged one is of no use, so it is as good
    /// as empty and the next change starts another.
    pub fn read<T: DeserializeOwned + Default>(&self) -> Option<T> {
        let path = self.0.as_deref()?;
        match fs::read(path) {
            Ok(content) => Some(serde_json::from_slice(&content).unwrap_or_else(|error| {
                log::warn!(path:?, error:%; "Own file was damaged");
                T::default()
            })),
            Err(error) => {
                if error.kind() != ErrorKind::NotFound {
                    log::warn!(path:?, error:%; "Own file could not be read");
                }
                None
            }
        }
    }

    /// Returns whether it will still be there the next time.
    pub fn write(&self, content: &impl Serialize) -> bool {
        let Some(path) = &self.0 else {
            return false;
        };
        let written = swap(path, content);
        if let Err(error) = &written {
            log::warn!(path:?, error:%; "Own file could not be written");
        }
        written.is_ok()
    }
}

/// Puts a whole new file in the place of the old one, so that no other window ever finds half of one.
fn swap(path: &Path, content: &impl Serialize) -> io::Result<()> {
    let content = serde_json::to_vec(content)?;
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let unfinished = path.with_added_extension("saving");
    fs::write(&unfinished, content)?;
    fs::rename(&unfinished, path)
}
