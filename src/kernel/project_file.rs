//! Keeps a project in a file: every edit in its history, and whatever else is kept with it.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::shape::Outcome;
use super::timeline::Timeline;
use crate::cut_list::stock::Cuts;
use crate::files::{replace, trouble};
use crate::setup::Setup;
use crate::workspace::Workspace;

const FORMAT: &str = "IntuitiveCAD project";
/// Goes up whenever there is something new in files, as older versions would lose it without a word.
const VERSION: u32 = 27;
/// The first with how many there are of each size in stock, even if that is none.
const COUNTED: u32 = 9;
const UNREADABLE: &str = "It is not an IntuitiveCAD project, or it is damaged.";
const NEWER: &str = "It was made with a newer version of IntuitiveCAD.";
const UNWRITABLE: &str = "Something in the project cannot be put in a file.";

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
    show_heights: bool,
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
    /// Nor those from before the eighteenth.
    show_heights: Option<bool>,
    pub history: Timeline,
}

impl Copied {
    pub fn setup(&self) -> Setup {
        Setup {
            sheet: self.sheet,
            cuts: self.cuts.clone(),
            show_heights: self.show_heights.unwrap_or(Setup::default().show_heights),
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
        show_heights: setup.show_heights,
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

pub fn parse(file: &[u8]) -> Outcome<Copied> {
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
    let copied: Copied = if heading.version < COUNTED {
        parse_uncounted(file)
    } else {
        serde_json::from_slice(file)
    }
    .map_err(damaged)?;
    let history = copied.history.revived();
    let history = history.filter(|_| copied.sheet.is_usable() && copied.cuts.is_usable());
    let history = history.ok_or(UNREADABLE)?;
    Ok(Copied { history, ..copied })
}

/// Reads a file from when each size was either in stock or to be bought. Its count meant nothing if it
/// was to be bought, and it may have been listed twice.
fn parse_uncounted(file: &[u8]) -> serde_json::Result<Copied> {
    let mut file: Value = serde_json::from_slice(file)?;
    let supplies = file.pointer_mut("/cuts/sheets");
    let supplies = supplies.and_then(Value::as_array_mut).into_iter().flatten();
    let own = supplies.filter_map(|supply| supply.get_mut("own")?.as_array_mut());
    for pile in own.flatten() {
        if pile.get("to_buy") == Some(&Value::Bool(true)) {
            pile["count"] = 0.into();
        }
    }
    let mut copied: Copied = serde_json::from_value(file)?;
    copied.cuts.join_alike();
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use glam::{DVec2, DVec3, Vec3};
    use tempfile::TempDir;

    use super::*;
    use crate::cut_list::by_hand::{Arrangement, Filled, Put};
    use crate::cut_list::kind::{Across, Kind};
    use crate::cut_list::layout::{self, Place};
    use crate::cut_list::parts::Whereabouts;
    use crate::cut_list::stock::Pile;
    use crate::grid::Grid;
    use crate::kernel::protocol::{
        BoardRef, BodyId, Boolean, CutOut, CutSite, HoleChange, HoleEdit, HoleRow, KernelCommand,
        PartId, Reshape, Retraced, StepId,
    };
    use crate::units::LengthUnit;
    use crate::viewport::axes::Axis;
    use crate::viewport::blends::{Blend, BlendRef, Blending};
    use crate::viewport::changes::{End, Size};
    use crate::viewport::drawing::{Drawing, Figure, Pull};
    use crate::viewport::finish::{Coat, Material};
    use crate::viewport::hollowing::Hollowing;
    use crate::viewport::mirror::Mirror;
    use crate::viewport::polygon::Polygon;
    use crate::viewport::rotation::Rotation;
    use crate::viewport::timber::Mitre;
    use crate::viewport::traced::Traced;
    use crate::viewport::wedge::Slope;

    const BODY: BodyId = BodyId(3);
    const SHEET: Workspace = Workspace {
        size: DVec2::new(1219.2, 100.0 / 3.0),
        unit: LengthUnit::Inch,
        grid: Grid::Own(12.7),
        keep_proportions: true,
    };

    const SHEETS: Kind = Kind {
        material: Some(Material::Oak),
        thickness: 0.1 + 0.2,
        across: None,
    };

    /// With a blade and sheets that nobody has by default.
    fn cuts() -> Cuts {
        let mut cuts = eighth_cuts();
        let mut sheets = cuts.supply_of(SHEETS);
        sheets.own[0].number = 5;
        sheets.own[0].trim = 12.7;
        let put = |board, is_moved| Put {
            part: Whereabouts {
                body: BodyId(3),
                board,
            },
            place: Place {
                at: layout::Size::new(0, 12_345),
                size: layout::Size::new(700_000, 20_000),
            },
            is_moved,
        };
        sheets.by_hand = Some(Arrangement {
            sheets: vec![Filled {
                size: layout::Size::new(1_250_500, 33_333),
                parts: vec![put(None, false), put(Some(2), true)],
            }],
        });
        cuts.change(sheets);
        cuts
    }

    /// Those of the ninth version, in which nothing was trimmed.
    fn ninth_cuts() -> Cuts {
        let mut cuts = cuts();
        let mut sheets = cuts.supply_of(SHEETS);
        sheets.own[0].trim = 0.0;
        cuts.change(sheets);
        cuts
    }

    /// Those of the eighth version, in which nobody could move a part.
    fn eighth_cuts() -> Cuts {
        let mut cuts = seventh_cuts();
        let batten = Kind {
            material: Some(Material::Pine),
            thickness: 45.0,
            across: Some(Across::Flat(100.0 / 3.0)),
        };
        let mut lengths = cuts.supply_of(batten);
        lengths.add_own();
        lengths.own[0].size.x = 2400.5;
        cuts.change(lengths);
        cuts.cut_from_lengths(batten, true);
        let across = Some(Across::Round);
        cuts.cut_from_lengths(Kind { across, ..batten }, false);
        cuts
    }

    /// Those of the seventh version, in which everything came from sheets.
    fn seventh_cuts() -> Cuts {
        let mut cuts = Cuts::default();
        cuts.blade = 3.2;
        for (material, count) in [(SHEETS.material, 3), (None, 0)] {
            let mut sheets = cuts.supply_of(Kind { material, ..SHEETS });
            sheets.own.push(Pile {
                size: DVec2::new(1250.5, 100.0 / 3.0),
                in_stock: count,
                number: 1,
                trim: 0.0,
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
            // The other way than without a choice.
            show_heights: false,
        }
    }

    /// One of every kind there is.
    fn every_edit() -> Vec<KernelCommand> {
        let hollow = KernelCommand::HollowBody {
            body: BODY,
            hollowing: Hollowing {
                open: vec![5, 0],
                walls: 0.1 + 0.2,
                bottom: 1.0 / 3.0,
            },
        };
        twenty_sixth_edits().into_iter().chain([hollow]).collect()
    }

    /// Those of the twenty-sixth version, in which nothing could be hollowed out.
    fn twenty_sixth_edits() -> Vec<KernelCommand> {
        let piece = HoleChange {
            lifts: vec![(StepId(4), 0.1 + 0.2), (StepId(17), -1.0 / 3.0)],
            ..HoleChange::new(StepId(0), BODY, HoleEdit::Reshape(Reshape::default()))
        };
        let piece = KernelCommand::ChangeHole(piece);
        twenty_fifth_edits().into_iter().chain([piece]).collect()
    }

    /// Those of the twenty-fifth version, in which a piece of its own kept its corners.
    fn twenty_fifth_edits() -> Vec<KernelCommand> {
        let corners = [[0.1 + 0.2, -1.0 / 3.0], [40.0, 1e-7], [7.0, 30.1]];
        let outline = Traced::new(corners.map(DVec2::from));
        let changes = [false, true].map(|has_other_sides| {
            let reshape = HoleEdit::Reshape(Reshape {
                traced: Some(Box::new(Retraced {
                    outline: outline.clone(),
                    has_other_sides,
                })),
                ..Reshape::default()
            });
            KernelCommand::ChangeHole(HoleChange::new(StepId(0), BODY, reshape))
        });
        twenty_fourth_edits().into_iter().chain(changes).collect()
    }

    /// Those of the twenty-fourth version, in which an outline kept its corners.
    fn twenty_fourth_edits() -> Vec<KernelCommand> {
        let row = HoleRow {
            more: 2,
            by: DVec3::Y,
            only: Some(DVec3::new(-1.0 / 7.0, 0.0, 1e-9)),
        };
        let repeat = HoleChange::new(StepId(0), BODY, HoleEdit::Repeat(row));
        let repeat = KernelCommand::ChangeHole(repeat);
        twenty_third_edits().into_iter().chain([repeat]).collect()
    }

    /// Those of the twenty-third version, in which a hole was only repeated along with its whole row.
    fn twenty_third_edits() -> Vec<KernelCommand> {
        let corners = [[0.1 + 0.2, -1.0 / 3.0], [40.0, 1e-7], [7.0, 30.1]];
        let outline = Traced::new(corners.map(DVec2::from));
        let shapes = [
            (Figure::Outline(outline.clone()), Pull::Through, false),
            (Figure::Outline(outline), Pull::By(0.1 + 0.2), true),
        ];
        let outlines = drawn_edits(BodyId(16), &shapes);
        twenty_second_edits().into_iter().chain(outlines).collect()
    }

    /// Those of the twenty-second version, in which nothing could be drawn corner by corner.
    fn twenty_second_edits() -> Vec<KernelCommand> {
        let polygon = |sides, has_point_down| Polygon {
            sides,
            across: 0.1 + 0.2,
            has_point_down,
        };
        let shapes = [
            (Figure::Polygon(polygon(6, false)), Pull::Through, false),
            (Figure::Polygon(polygon(3, true)), Pull::By(1.0 / 3.0), true),
        ];
        let drawn = drawn_edits(BodyId(15), &shapes);
        let reshape = HoleEdit::Reshape(Reshape {
            polygon: Some(polygon(5, true)),
            ..Reshape::default()
        });
        let change = HoleChange::new(StepId(0), BODY, reshape);
        let resize = KernelCommand::ResizeBody {
            body: BODY,
            size: Size::Across(Axis::Y),
            called: Axis::X,
            length: 0.1 + 0.2,
            keeps_raised: true,
        };
        let since = drawn
            .into_iter()
            .chain([KernelCommand::ChangeHole(change), resize]);
        twenty_first_edits().into_iter().chain(since).collect()
    }

    /// Those of the twenty-first version, in which nothing had equal sides on purpose.
    fn twenty_first_edits() -> Vec<KernelCommand> {
        let slot = [(Figure::Slot([0.1 + 0.2, 40.0]), Pull::By(-1.0 / 3.0), false)];
        let slot = drawn_edits(BodyId(14), &slot);
        twentieth_edits().into_iter().chain(slot).collect()
    }

    /// Those of the twentieth version, in which nothing could be drawn that is round at its ends.
    fn twentieth_edits() -> Vec<KernelCommand> {
        let odd = DVec3::new(0.1 + 0.2, -1.0 / 3.0, 1e-7);
        let raised = HoleChange {
            points: vec![(StepId(17), odd)],
            lengths: vec![(StepId(3), 0.1 + 0.2)],
            ..HoleChange::new(StepId(0), BODY, HoleEdit::Reshape(Reshape::default()))
        };
        let raised = KernelCommand::ChangeHole(raised);
        nineteenth_edits().into_iter().chain([raised]).collect()
    }

    /// Those of the nineteenth version, in which nothing that stands out could be changed.
    fn nineteenth_edits() -> Vec<KernelCommand> {
        let resize = KernelCommand::ResizeBody {
            body: BODY,
            size: Size::Along(Axis::X, End::Max),
            called: Axis::X,
            length: 0.1 + 0.2,
            keeps_raised: true,
        };
        eighteenth_edits().into_iter().chain([resize]).collect()
    }

    /// Those of the eighteenth version, in which what stood out was stretched along with the rest.
    fn eighteenth_edits() -> Vec<KernelCommand> {
        let square = Figure::Rectangle([0.1 + 0.2, 40.0]);
        let round = Figure::Circle { radius: 1.1 };
        let shapes = [
            (square, Pull::By(1.0 / 3.0), false),
            (round, Pull::By(0.1 + 0.2), true),
        ];
        let raised = drawn_edits(BodyId(13), &shapes);
        sixteenth_edits().into_iter().chain(raised).collect()
    }

    /// Those of the sixteenth version, in which nothing that was drawn could stand out.
    fn sixteenth_edits() -> Vec<KernelCommand> {
        let square = Figure::Rectangle([0.1 + 0.2, 40.0]);
        let round = Figure::Circle { radius: 1.1 };
        let shapes = [
            (square, Pull::By(-1.0 / 3.0), false),
            (round, Pull::Through, false),
        ];
        let drawn = drawn_edits(BodyId(12), &shapes);
        fifteenth_edits().into_iter().chain(drawn).collect()
    }

    fn drawn_edits(cutter: BodyId, shapes: &[(Figure, Pull, bool)]) -> Vec<KernelCommand> {
        let odd = DVec3::new(0.1 + 0.2, -1.0 / 3.0, 1e-7);
        let drawn = shapes.iter().map(|(figure, pull, is_separate)| {
            KernelCommand::CutWith(CutOut {
                cutter,
                from: vec![CutSite {
                    body: BodyId(5),
                    board: None,
                }],
                clearance: None,
                drawn: Some(
                    Drawing {
                        ways: [DVec3::Y, DVec3::X, DVec3::NEG_Z],
                        middle: odd,
                        figure: figure.clone(),
                        pull: *pull,
                    }
                    .into(),
                ),
                is_separate: *is_separate,
                reshaped: Vec::new(),
                rows: Vec::new(),
            })
        });
        drawn.collect()
    }

    /// Those of the fifteenth version, in which nothing could be drawn on a side.
    fn fifteenth_edits() -> Vec<KernelCommand> {
        let row = HoleRow {
            more: 4,
            by: DVec3::new(0.1 + 0.2, -1.0 / 3.0, 1e-7),
            only: None,
        };
        let repeat = HoleChange::new(StepId(0), BODY, HoleEdit::Repeat(row));
        let repeat = KernelCommand::ChangeHole(repeat);
        fourteenth_edits().into_iter().chain([repeat]).collect()
    }

    /// Those of the fourteenth version, in which no hole could be repeated.
    fn fourteenth_edits() -> Vec<KernelCommand> {
        let mirrored = [None, Some(BodyId(11))].map(|copy| KernelCommand::MirrorBody {
            body: BODY,
            copy,
            mirror: Mirror {
                axis: Axis::Y,
                by: 0.1 + 0.2,
            },
        });
        thirteenth_edits().into_iter().chain(mirrored).collect()
    }

    /// Those of the thirteenth version, in which nothing could be mirrored.
    fn thirteenth_edits() -> Vec<KernelCommand> {
        let repeat = KernelCommand::RepeatBody {
            body: BODY,
            copies: vec![BodyId(9), BodyId(10)],
            by: DVec3::new(0.1 + 0.2, -1.0 / 3.0, 1e-7),
        };
        twelfth_edits().into_iter().chain([repeat]).collect()
    }

    /// Those of the twelfth version, in which nothing could be repeated.
    fn twelfth_edits() -> Vec<KernelCommand> {
        let sizes = vec![
            (Size::Diameter(Axis::X), 0.1 + 0.2),
            (Size::Along(Axis::Y, End::Min), 12.0),
        ];
        let site = CutSite {
            body: BodyId(5),
            board: None,
        };
        let edits = [
            HoleEdit::Reshape(Reshape {
                by: DVec3::new(0.1 + 0.2, -1.0 / 3.0, 1e-7),
                sizes,
                clearance: Some(0.1 + 0.2),
                ..Reshape::default()
            }),
            HoleEdit::Reshape(Reshape::default()),
            HoleEdit::Remove(vec![site]),
        ];
        let changes = edits.map(|edit| {
            KernelCommand::ChangeHole(HoleChange {
                turns: vec![(StepId(17), DVec3::new(0.1 + 0.2, -1.0 / 3.0, 1e-7))],
                ..HoleChange::new(StepId(0), BODY, edit)
            })
        });
        // The cut comes first in this history, so that the changes are to something in it.
        eleventh_edits().into_iter().chain(changes).collect()
    }

    /// Those of the eleventh version, in which a cut could not be changed.
    fn eleventh_edits() -> Vec<KernelCommand> {
        let site = |body, board| CutSite {
            body: BodyId(body),
            board,
        };
        let board = BoardRef {
            id: PartId {
                merge: StepId(4),
                body: BodyId(7),
            },
            nth: 1,
        };
        let cut = |clearance| {
            KernelCommand::CutWith(CutOut {
                cutter: BODY,
                from: vec![site(5, None), site(6, Some(board))],
                clearance,
                drawn: None,
                is_separate: false,
                reshaped: Vec::new(),
                rows: Vec::new(),
            })
        };
        let cuts = [cut(None), cut(Some(0.1 + 0.2))];
        cuts.into_iter().chain(tenth_edits()).collect()
    }

    /// Those of the tenth version, in which nothing could cut several others.
    fn tenth_edits() -> Vec<KernelCommand> {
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
            keeps_raised: false,
        };
        let turn = |pivot| KernelCommand::RotateBody {
            body,
            rotation: Rotation {
                axis: Axis::Y,
                degrees: 36.869_897_645_844_02,
                pivot,
                held: None,
                lifted: None,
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
        let versions: [(&[u8], _); 27] = [
            (include_bytes!("testdata/version_1.icad"), first_edits()),
            (include_bytes!("testdata/version_2.icad"), second_edits()),
            (include_bytes!("testdata/version_3.icad"), third_edits()),
            (include_bytes!("testdata/version_4.icad"), fourth_edits()),
            (include_bytes!("testdata/version_5.icad"), fifth_edits()),
            (include_bytes!("testdata/version_6.icad"), tenth_edits()),
            (include_bytes!("testdata/version_7.icad"), tenth_edits()),
            (include_bytes!("testdata/version_8.icad"), tenth_edits()),
            (include_bytes!("testdata/version_9.icad"), tenth_edits()),
            (include_bytes!("testdata/version_10.icad"), tenth_edits()),
            (include_bytes!("testdata/version_11.icad"), eleventh_edits()),
            (include_bytes!("testdata/version_12.icad"), twelfth_edits()),
            (
                include_bytes!("testdata/version_13.icad"),
                thirteenth_edits(),
            ),
            (
                include_bytes!("testdata/version_14.icad"),
                fourteenth_edits(),
            ),
            (
                include_bytes!("testdata/version_15.icad"),
                fifteenth_edits(),
            ),
            (
                include_bytes!("testdata/version_16.icad"),
                sixteenth_edits(),
            ),
            (
                include_bytes!("testdata/version_17.icad"),
                eighteenth_edits(),
            ),
            (
                include_bytes!("testdata/version_18.icad"),
                eighteenth_edits(),
            ),
            (
                include_bytes!("testdata/version_19.icad"),
                nineteenth_edits(),
            ),
            (
                include_bytes!("testdata/version_20.icad"),
                twentieth_edits(),
            ),
            (
                include_bytes!("testdata/version_21.icad"),
                twenty_first_edits(),
            ),
            (
                include_bytes!("testdata/version_22.icad"),
                twenty_second_edits(),
            ),
            (
                include_bytes!("testdata/version_23.icad"),
                twenty_third_edits(),
            ),
            (
                include_bytes!("testdata/version_24.icad"),
                twenty_fourth_edits(),
            ),
            (
                include_bytes!("testdata/version_25.icad"),
                twenty_fifth_edits(),
            ),
            (
                include_bytes!("testdata/version_26.icad"),
                twenty_sixth_edits(),
            ),
            (include_bytes!("testdata/version_27.icad"), every_edit()),
        ];
        for (index, (file, edits)) in versions.into_iter().enumerate() {
            let (_folder, path) = folder();
            fs::write(&path, file).expect("written");
            let (setup, read) = read(&path).expect("read");
            assert_eq!(setup.sheet, SHEET);
            let cuts = match index + 1 {
                ..7 => Cuts::default(),
                7 => seventh_cuts(),
                8 => eighth_cuts(),
                9 => ninth_cuts(),
                _ => cuts(),
            };
            assert_eq!(setup.cuts, cuts);
            assert_eq!(setup.show_heights, index + 1 < 18);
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
            changed(r#""body":3,"name""#, r#""body":4294967295,"name""#),
            changed(r#""Edit":2"#, r#""Edit":99"#),
            changed(r#""here":"#, r#""here":9"#),
            // Sheets that could not be drawn.
            changed("1219.2", "0.0"),
            changed("1219.2", "1e9"),
            changed("1250.5", "-1.0"),
            changed(r#""blade":3.2"#, r#""blade":-1.0"#),
            changed(r#""trim":12.7"#, r#""trim":-1.0"#),
            changed(r#"{"Own":12.7}"#, r#"{"Own":0.0}"#),
            changed(r#"{"Own":12.7}"#, r#"{"Preset":8}"#),
        ] {
            assert_eq!(damaged.as_deref(), Some(UNREADABLE));
        }
        let version = |version: u32| format!(r#""version":{version}"#);
        let newer = format!(r#""extra":[],{}"#, version(VERSION + 1));
        let newer = changed(&version(VERSION), &newer);
        assert_eq!(newer.as_deref(), Some(NEWER));
    }
}
