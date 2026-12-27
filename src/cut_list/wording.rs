//! What to call everything in a cut list, on the screen as well as on paper.

use super::kind::{Across, Kind};
use super::layout::{Reason, Size};
use super::planner::{Cut, Plan};
use crate::units::LengthUnit;
use crate::viewport::finish::Material;

pub fn describe(kind: &Kind, unit: LengthUnit) -> String {
    let material = kind.material.map_or("Mixed", Material::name);
    format!("{material}, {}", describe_section(kind, unit))
}

pub fn describe_section(kind: &Kind, unit: LengthUnit) -> String {
    let thickness = unit.describe(kind.thickness);
    match kind.across {
        None => format!("{thickness} thick"),
        Some(Across::Round) => format!("{thickness} round"),
        Some(Across::Flat(width)) => {
            let [thickness, width] = [kind.thickness, width].map(|own| unit.figure(own));
            format!("{thickness} × {width} {}", unit.symbol())
        }
    }
}

/// What to call one of those that parts are cut from.
pub fn noun(kind: &Kind) -> &'static str {
    if kind.is_length() { "length" } else { "sheet" }
}

/// The size of something that is laid out, without the unit. Of a length, that is only how long it is.
pub fn figures(kind: &Kind, size: Size, unit: LengthUnit) -> String {
    let [length, width] = [size.length, size.width].map(|own| unit.figure(own as f64 / 1000.0));
    if kind.is_length() {
        length
    } else {
        format!("{length} × {width}")
    }
}

/// One size of what there is to cut from, with its unit.
pub fn describe_size(kind: &Kind, size: Size, unit: LengthUnit) -> String {
    let long = if kind.is_length() { " long" } else { "" };
    let (what, size) = (describe(kind, unit), figures(kind, size, unit));
    format!("{what}, {size} {}{long}", unit.symbol())
}

/// Which ones a drawing is of, given how many there were before it.
pub fn numbered(kind: &Kind, before: usize, count: usize) -> String {
    let noun = if kind.is_length() { "Length" } else { "Sheet" };
    let (first, last) = (before + 1, before + count);
    match count {
        1 => format!("{noun} {first}"),
        2 => format!("{noun}s {first} and {last}"),
        _ => format!("{noun}s {first} to {last}"),
    }
}

/// How much of a sheet ends up in parts, from 0 to 1.
pub fn describe_use(used: f64) -> String {
    let used = 100.0 * used;
    if used < 1.0 {
        "Under 1% used".into()
    } else {
        format!("{used:.0}% used")
    }
}

pub fn names_of(cut: &Cut<'_>) -> String {
    let mut names: Vec<_> = cut.parts.iter().map(|(_, name)| *name).collect();
    names.dedup();
    names.join(", ")
}

/// Why some of the parts in a row are left out.
pub fn trouble(plan: &Plan, index: usize) -> Option<String> {
    let (kind, row) = (&plan.group.kind, &plan.group.rows[index]);
    if row.is_against_grain {
        let way = if kind.is_length() {
            "across its length"
        } else {
            "through its thickness"
        };
        return Some(format!("The grain runs {way}"));
    }
    let noun = noun(kind);
    // With nothing to cut from yet, there is nothing wrong with any of them.
    let (count, reason) = plan.left_out(index).filter(|_| plan.has_stock())?;
    Some(match reason {
        Reason::TooLong => format!("Longer than any of these {noun}s"),
        Reason::TooWide => format!("Wider than any of these {noun}s"),
        Reason::AgainstGrain => "Only fits across the grain".into(),
        Reason::NoRoom if count < row.parts.len() => format!("No room for {count} of them"),
        Reason::NoRoom => format!("No room on the {noun}s you have"),
    })
}
