//! Projects that come with the app, to look around in and to start from.

/// What the folder has them as, by name.
macro_rules! examples {
    ($($name:literal,)*) => {
        &[$(($name, include_bytes!(concat!("../examples/", $name, ".icad")))),*]
    };
}

/// By name, in the order of those.
const ALL: &[(&str, &[u8])] = examples![
    "Board with pegs",
    "Board with rounded holes",
    "Board with two outlines",
    "Bolt through two boards",
    "Bookcase",
    "Bookcase with shelf pins",
    "Case to mirror",
    "Case with a mirrored side",
    "Case with a slotted shelf",
    "Clamping jig with nut recesses",
    "Cupboard with battens and pegs",
    "Desk with a pen tray",
    "Drilled boards",
    "Hollow boxes",
    "Merged rail with a tenon",
    "Rail with tenons",
    "Router fence with slots",
    "Shelf in slots",
    "Shelves round a pipe",
    "Slatted bench",
    "Table with tenons",
    "Wall shelf on brackets",
    "Workbench",
];

pub fn names() -> impl ExactSizeIterator<Item = &'static str> {
    ALL.iter().map(|(name, _)| *name)
}

/// The project file of one of them.
pub fn file(name: &str) -> Result<&'static [u8], String> {
    let found = ALL.iter().find(|(own, _)| *own == name);
    let found = found.map(|(_, file)| *file);
    found.ok_or_else(|| "There is no such example.".into())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::kernel::project_file;
    use crate::project::name_of;

    #[test]
    fn all_of_the_folder_is_there_in_order_and_can_be_read() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
        let files = fs::read_dir(folder).expect("a folder");
        let names_there = files.map(|file| name_of(Some(&file.expect("a file").path())));
        let mut names_there: Vec<_> = names_there.collect();
        names_there.sort_by_key(|name| name.to_lowercase());
        assert_eq!(Vec::from_iter(names()), names_there);
        for name in names() {
            let file = file(name).expect("an example");
            assert!(project_file::parse(file).is_ok(), "{name}");
        }
    }
}
