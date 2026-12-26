//! Keeps a project in a file: every edit in its history, and whatever else is kept with it.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::shape::Outcome;
use super::timeline::Timeline;
use crate::cut_list::stock::Cuts;
use crate::setup::Setup;
use crate::workspace::Workspace;

const FORMAT: &str = "IntuitiveCAD project";
/// Goes up whenever files from before could no longer be read as they are.
const VERSION: u32 = 7;
const UNREADABLE: &str = "It is not an IntuitiveCAD project, or it is damaged.";
const NEWER: &str = "It was made with a newer version of IntuitiveCAD.";
const UNWRITABLE: &str = "Something in the project cannot be put in a file.";
/// What the name of a file ends with until all of it is there.
const UNFINISHED: &str = "saving";

/// What every version of the file starts with.
#[derive(Deserialize)]
struct Heading {
    format: String,
    version: u32,
}

#[derive(Serialize)]
struct Contents<'a> {
    format: &'a str,
    version: u32,
    /// Only in a spare copy: where the project itself is, if it was ever saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    original: Option<&'a Path>,
    sheet: &'a Workspace,
    cuts: &'a Cuts,
    history: &'a Timeline,
}

/// What is in a file, or in a spare copy of one.
#[derive(Debug, Deserialize)]
pub struct Copied {
    /// Where the project itself is, for a copy of one that was ever saved.
    pub original: Option<PathBuf>,
    sheet: Workspace,
    /// Which files from before the seventh version do not have.
    #[serde(default)]
    cuts: Cuts,
    pub history: Timeline,
}

impl Copied {
    pub fn setup(&self) -> Setup {
        Setup {
            sheet: self.sheet,
            cuts: self.cuts.clone(),
        }
    }
}

/// Puts a project in a file. Whatever was there before stays as it was unless all goes well.
pub fn write(path: &Path, setup: &Setup, history: &Timeline) -> Outcome<()> {
    write_copy(path, None, setup, history)
}

/// Does the same for a copy, which knows where the `original` is.
pub fn write_copy(
    path: &Path,
    original: Option<&Path>,
    setup: &Setup,
    history: &Timeline,
) -> Outcome<()> {
    let contents = Contents {
        format: FORMAT,
        version: VERSION,
        // A name that is no proper text cannot go in. Better a copy without it than none.
        original: original.filter(|path| path.to_str().is_some()),
        sheet: &setup.sheet,
        cuts: &setup.cuts,
        history,
    };
    let file = serde_json::to_vec(&contents).map_err(|error| {
        log::warn!(error:%; "Project could not be written out");
        UNWRITABLE
    })?;
    // Better to hear of it now than once it is all that is left.
    parse(&file).map_err(|_| UNWRITABLE)?;
    replace(path, &file).map_err(|error| {
        log::warn!(error:%; "Project file could not be saved");
        trouble(&error, "The folder is no longer there.")
    })
}

/// Swaps a file for another once all of that is safely on the disk.
fn replace(path: &Path, file: &[u8]) -> io::Result<()> {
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
    write().inspect_err(|_| {
        // It may not be there at all, and is of no use if it is.
        let _ = fs::remove_file(&unfinished);
    })
}

/// Why a file could not be used, in words for the user.
pub fn trouble(error: &io::Error, gone: &str) -> String {
    /// What Windows says of a file that another program has to itself.
    const IN_USE: i32 = 32;
    if error.raw_os_error() == Some(IN_USE) {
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

/// Reads a project back, or says in words for the user why it cannot be.
pub fn read(path: &Path) -> Outcome<(Setup, Timeline)> {
    let copied = read_copy(path)?;
    Ok((copied.setup(), copied.history))
}

/// Whether there is no such file, although the drive that it would be on is there.
pub fn is_gone(path: &Path) -> bool {
    let is_missing = fs::metadata(path).is_err_and(|error| error.kind() == ErrorKind::NotFound);
    is_missing && is_drive_there(path)
}

fn is_drive_there(path: &Path) -> bool {
    path.ancestors().last().is_some_and(Path::exists)
}

pub fn read_copy(path: &Path) -> Outcome<Copied> {
    let file = fs::read(path).map_err(|error| {
        log::warn!(error:%; "Project file could not be opened");
        let gone = if is_drive_there(path) {
            "The file is no longer there."
        } else {
            "The drive that it is on is not connected."
        };
        trouble(&error, gone)
    })?;
    parse(&file)
}

fn parse(file: &[u8]) -> Outcome<Copied> {
    let damaged = |error: serde_json::Error| {
        log::warn!(error:%; "Project file could not be read");
        UNREADABLE
    };
    let heading: Heading = serde_json::from_slice(file).map_err(damaged)?;
    if heading.format != FORMAT {
        return Err(UNREADABLE.into());
    }
    if heading.version > VERSION {
        return Err(NEWER.into());
    }
    let copied: Copied = serde_json::from_slice(file).map_err(damaged)?;
    let history = copied.history.revived();
    let history = history.filter(|_| copied.sheet.is_usable() && copied.cuts.is_usable());
    let history = history.ok_or(UNREADABLE)?;
    Ok(Copied { history, ..copied })
}

#[cfg(test)]
mod tests {
    use glam::{DVec2, DVec3, Vec3};
    use tempfile::TempDir;

    use super::*;
    use crate::cut_list::stock::Pile;
    use crate::grid::Grid;
    use crate::kernel::protocol::{BodyId, Boolean, KernelCommand};
    use crate::units::LengthUnit;
    use crate::viewport::axes::Axis;
    use crate::viewport::blends::{Blend, BlendRef, Blending};
    use crate::viewport::changes::{End, Size};
    use crate::viewport::finish::{Coat, Material};
    use crate::viewport::rotation::Rotation;
    use crate::viewport::timber::Mitre;
    use crate::viewport::wedge::Slope;

    const BODY: BodyId = BodyId(3);
    const SHEET: Workspace = Workspace {
        size: DVec2::new(1219.2, 100.0 / 3.0),
        unit: LengthUnit::Inch,
        grid: Grid::Own(12.7),
        keep_proportions: true,
    };

    /// With a blade and sheets that nobody has by default.
    fn cuts() -> Cuts {
        let mut cuts = Cuts::default();
        cuts.blade = 3.2;
        for (material, count) in [(Some(Material::Oak), 3), (None, 1)] {
            let mut sheets = cuts.sheets_for(material, 0.1 + 0.2);
            sheets.own.push(Pile {
                size: DVec2::new(1250.5, 100.0 / 3.0),
                count,
                to_buy: material.is_none(),
            });
            sheets.keep_grain = material.is_some();
            cuts.change(sheets);
        }
        cuts
    }

    fn setup() -> Setup {
        Setup {
            sheet: SHEET,
            cuts: cuts(),
        }
    }

    /// One of every kind there is.
    fn every_edit() -> Vec<KernelCommand> {
        let rename = |name: &str| KernelCommand::RenameBody {
            body: BODY,
            name: name.into(),
        };
        let renames = [rename("Regal \"Süd\" 🪵"), rename("")];
        renames.into_iter().chain(fifth_edits()).collect()
    }

    /// Those of the fifth version, in which nothing could be renamed.
    fn fifth_edits() -> Vec<KernelCommand> {
        let which = r#"{"edges":[{"between":[0,7],"nth":1}],"nth":2}"#;
        let which: BlendRef = serde_json::from_str(which).expect("a name");
        let reblend = KernelCommand::ReblendEdges {
            body: BODY,
            which: which.clone(),
            blend: Blend::Bevel,
            size: 0.7,
        };
        let sharpen = KernelCommand::SharpenEdges { body: BODY, which };
        [reblend, sharpen]
            .into_iter()
            .chain(fourth_edits())
            .collect()
    }

    /// Those of the fourth version, in which edges could not be made sharp again.
    fn fourth_edits() -> Vec<KernelCommand> {
        let names = [
            r#"{"between":[2,5],"nth":0}"#,
            r#"{"between":[0,7],"nth":1}"#,
        ];
        let names = names.map(|name| serde_json::from_str(name).expect("a name"));
        let blends = Blend::ALL.map(|blend| KernelCommand::BlendEdges {
            body: BODY,
            blending: Blending {
                edges: names.to_vec(),
                blend,
                size: 0.1 + 0.2,
            },
        });
        blends.into_iter().chain(third_edits()).collect()
    }

    /// Those of the third version, in which no edge could be bevelled.
    fn third_edits() -> Vec<KernelCommand> {
        edits_with(Material::all())
    }

    /// Those of the second version, which had no materials but woods.
    fn second_edits() -> Vec<KernelCommand> {
        use Material::{Beech, Oak, Pine, Plain, Walnut};
        edits_with([Plain, Pine, Oak, Beech, Walnut])
    }

    fn edits_with(materials: impl IntoIterator<Item = Material>) -> Vec<KernelCommand> {
        let coats = materials
            .into_iter()
            .map(|material| KernelCommand::SetMaterial {
                body: BODY,
                coat: Coat {
                    material,
                    along: Axis::Y,
                    called: Axis::Z,
                },
            });
        first_edits().into_iter().chain(coats).collect()
    }

    /// One of every kind that there was in the first version, with numbers that are easily bent a
    /// little on the way.
    fn first_edits() -> Vec<KernelCommand> {
        let body = BODY;
        let color = Vec3::new(0.38, 0.1, 1.0 / 3.0);
        let odd = DVec3::new(0.1 + 0.2, -1.0 / 3.0, 1e-7);
        let size = |size| KernelCommand::ResizeBody {
            body,
            size,
            called: Axis::Z,
            length: 5e-324,
        };
        let turn = |pivot| KernelCommand::RotateBody {
            body,
            rotation: Rotation {
                axis: Axis::Y,
                degrees: 36.869_897_645_844_02,
                pivot,
            },
        };
        let merge = |operation| KernelCommand::BooleanOp {
            body,
            tools: vec![BodyId(0), BodyId(7)],
            operation,
        };
        vec![
            KernelCommand::CreateBox {
                body,
                min: odd,
                size: DVec3::splat(20.0),
                color,
            },
            KernelCommand::CreateCylinder {
                body,
                base: odd,
                height: DVec3::Z,
                radius: 1e5,
                color,
            },
            KernelCommand::CreatePrism {
                body,
                outline: vec![DVec3::ZERO, odd, DVec3::Y],
                sweep: DVec3::X,
                color,
            },
            size(Size::Along(Axis::X, End::Max)),
            size(Size::Stretched(Axis::Y, End::Min)),
            size(Size::Diameter(Axis::Z)),
            KernelCommand::ScaleBody { body, factor: 1.1 },
            turn(None),
            turn(Some(odd)),
            KernelCommand::MitreEnd {
                body,
                mitre: Mitre {
                    along: Axis::X,
                    end: End::Max,
                    short: (Axis::Y, End::Min),
                    degrees: 22.5,
                },
            },
            KernelCommand::SlopeBody {
                body,
                slope: Slope {
                    along: Axis::X,
                    side: (Axis::Z, End::Max),
                    degrees: 53.1,
                },
            },
            KernelCommand::DuplicateBody {
                body: BodyId(8),
                of: body,
                by: odd,
            },
            KernelCommand::MoveBody { body, by: odd },
            KernelCommand::SnapToFloor { body },
            KernelCommand::FilletEdges {
                body,
                edges: vec![0, 11],
                radius: 0.3,
            },
            merge(Boolean::Union),
            merge(Boolean::Subtract),
            merge(Boolean::Intersect),
            KernelCommand::DeleteBody { body },
        ]
    }

    fn history() -> Timeline {
        history_of(every_edit())
    }

    /// All of those, of which one is switched off and the last two are undone.
    fn history_of(edits: Vec<KernelCommand>) -> Timeline {
        let mut history = Timeline::default();
        let steps: Vec<_> = edits.into_iter().map(|edit| history.add(edit)).collect();
        history.switch(steps[4], false);
        history.undo();
        history.redo();
        history.switch(steps[5], false);
        history.switch(steps[5], true);
        history.undo();
        history.undo();
        history
    }

    fn folder() -> (TempDir, PathBuf) {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("Garden bench.icad");
        (folder, path)
    }

    fn files_in(folder: &TempDir) -> usize {
        fs::read_dir(folder.path()).expect("still there").count()
    }

    #[test]
    fn a_project_comes_back_exactly_as_it_was() {
        let (folder, path) = folder();
        let mut history = history();
        write(&path, &setup(), &history).expect("written");
        let (sheet, mut read) = read(&path).expect("read");
        assert_eq!(sheet, setup());
        assert_eq!(read.past(), history.past());
        assert_eq!(files_in(&folder), 1, "nothing is left beside it");
        // Everything done since the start can still be undone, and redone.
        for turn in [Timeline::redo, Timeline::undo] {
            // Switching one of them counts as well.
            for _ in 0..2 * every_edit().len() {
                turn(&mut read);
                turn(&mut history);
                assert_eq!(read.past(), history.past());
            }
        }
        assert_eq!(read.past().undo, None);
        // What is done next is told apart from all that was there.
        history.redo();
        read.redo();
        let edit = || KernelCommand::SnapToFloor { body: BODY };
        assert_eq!(read.add(edit()), history.add(edit()));
    }

    #[test]
    fn a_copy_knows_what_it_is_of_and_a_project_does_not() {
        let (_folder, path) = folder();
        let original = Path::new("C:/Work/Chair.icad");
        write_copy(&path, Some(original), &setup(), &history()).expect("written");
        let copied = read_copy(&path).expect("read");
        assert_eq!(copied.original.as_deref(), Some(original));
        assert_eq!(copied.history.past(), history().past());
        // It can stand in for the project itself.
        assert_eq!(read(&path).expect("read").0, setup());
        write(&path, &setup(), &history()).expect("written");
        assert_eq!(read_copy(&path).expect("read").original, None);
        let text = fs::read_to_string(&path).expect("text");
        assert!(!text.contains("original"), "nothing says where it was");
    }

    /// Files from each version, which must be readable for good. Do not write them anew to make
    /// this pass: whatever changed would lose the projects that people have.
    #[test]
    fn a_file_from_any_version_can_still_be_read() {
        let versions: [(&[u8], _); 7] = [
            (include_bytes!("testdata/version_1.icad"), first_edits()),
            (include_bytes!("testdata/version_2.icad"), second_edits()),
            (include_bytes!("testdata/version_3.icad"), third_edits()),
            (include_bytes!("testdata/version_4.icad"), fourth_edits()),
            (include_bytes!("testdata/version_5.icad"), fifth_edits()),
            (include_bytes!("testdata/version_6.icad"), every_edit()),
            (include_bytes!("testdata/version_7.icad"), every_edit()),
        ];
        for (index, (file, edits)) in versions.into_iter().enumerate() {
            let (_folder, path) = folder();
            fs::write(&path, file).expect("written");
            let (setup, read) = read(&path).expect("read");
            assert_eq!(setup.sheet, SHEET);
            let has_cuts = index + 1 >= 7;
            let cuts = if has_cuts { cuts() } else { Cuts::default() };
            assert_eq!(setup.cuts, cuts);
            assert_eq!(read.past(), history_of(edits).past());
        }
    }

    #[test]
    fn saving_again_replaces_the_file_and_failing_to_leaves_it_alone() {
        let (folder, path) = folder();
        write(&path, &setup(), &history()).expect("written");
        write(&path, &setup(), &Timeline::default()).expect("written over");
        let (_, empty) = read(&path).expect("read");
        assert_eq!(empty.past(), Timeline::default().past());

        let before = fs::read(&path).expect("there");
        // A number that no file can hold.
        let mut history = Timeline::default();
        history.add(KernelCommand::ScaleBody {
            body: BODY,
            factor: f64::NAN,
        });
        assert!(write(&path, &setup(), &history).is_err());
        // A file that may not be changed.
        let set_read_only = |is_read_only| {
            let mut permissions = fs::metadata(&path).expect("there").permissions();
            permissions.set_readonly(is_read_only);
            fs::set_permissions(&path, permissions).expect("allowed");
        };
        set_read_only(true);
        let refused = write(&path, &setup(), &self::history()).expect_err("refused");
        set_read_only(false);
        assert!(refused.contains("read-only"), "{refused}");
        assert_eq!(fs::read(&path).expect("there"), before);
        assert_eq!(files_in(&folder), 1, "nothing is left beside it");

        let gone = folder.path().join("nowhere").join("Bench.icad");
        let reason = write(&gone, &setup(), &self::history()).expect_err("no such folder");
        assert_eq!(reason, "The folder is no longer there.");
        let reason = self::read(&gone).expect_err("no such file");
        assert_eq!(reason, "The file is no longer there.");
    }

    #[test]
    fn a_file_that_is_damaged_or_too_new_says_so() {
        let (_folder, path) = folder();
        write(&path, &setup(), &history()).expect("written");
        let whole = fs::read_to_string(&path).expect("text");
        let refusal = |text: &str| {
            fs::write(&path, text).expect("written");
            read(&path).err()
        };
        assert_eq!(refusal(&whole), None);
        let changed = |from: &str, to: &str| {
            let text = whole.replacen(from, to, 1);
            assert_ne!(text, whole, "{from}");
            refusal(&text)
        };
        let half = &whole[..whole.len() / 2];
        for damaged in [
            refusal(""),
            refusal("solid bench"),
            refusal(half),
            changed("IntuitiveCAD project", "Something else"),
            changed("CreateBox", "CreateBoat"),
            // Not an edit at all.
            changed(r#"{"SnapToFloor":{"body":3}}"#, r#""Undo""#),
            // Two steps with one number, and a number with none after it.
            changed(r#""id":2"#, r#""id":1"#),
            changed(r#""id":2"#, r#""id":4294967295"#),
            changed(r#""body":3"#, r#""body":4294967295"#),
            changed(r#""Edit":2"#, r#""Edit":99"#),
            changed(r#""here":"#, r#""here":9"#),
            // Sheets that could not be drawn.
            changed("1219.2", "0.0"),
            changed("1219.2", "1e9"),
            changed("1250.5", "-1.0"),
            changed(r#""blade":3.2"#, r#""blade":-1.0"#),
            changed(r#"{"Own":12.7}"#, r#"{"Own":0.0}"#),
            changed(r#"{"Own":12.7}"#, r#"{"Preset":8}"#),
        ] {
            assert_eq!(damaged.as_deref(), Some(UNREADABLE));
        }
        let newer = changed(r#""version":7"#, r#""extra":[],"version":8"#);
        assert_eq!(newer.as_deref(), Some(NEWER));
    }
}
