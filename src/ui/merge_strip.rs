//! The strip above the toolbar for bodies that are selected together, to make one of them.

use egui::{Id, Rect, RichText, Sense, Ui, Vec2, vec2};

use super::join_marks::{describe_apart, green, yellow};
use super::strip;
use crate::kernel::protocol::Fit;
use crate::merger::Verdict;
use crate::units::LengthUnit;
use crate::viewport::joins::{self, Alignment, Join};

const DOT: f32 = 8.0;
const BUTTON: Vec2 = vec2(72.0, 26.0);
/// Between how many there are, how they fit and the button.
const PART_GAP: f32 = 14.0;

fn strip_id() -> Id {
    Id::unique("merge strip")
}

/// Draws the strip above `toolbar`, and returns the space it takes up and whether to merge the
/// bodies, of which there are `count`. `joins` are the places where any of them meet.
pub fn show(
    ctx: &egui::Context,
    toolbar: Rect,
    count: usize,
    verdict: &Verdict,
    joins: &[Join],
    unit: LengthUnit,
) -> (Rect, bool) {
    let failure = match verdict {
        Verdict::Failed(reason) => Some(reason.as_str()),
        _ => None,
    };
    strip::show(ctx, strip_id(), toolbar, failure, |ui, _| {
        ui.horizontal(|ui| {
            ui.label(format!("{count} objects"));
            ui.add_space(PART_GAP);
            if let Verdict::Fits(fit) = verdict {
                for (text, is_exact) in findings(*fit, joins, unit) {
                    tell(ui, text, is_exact);
                    ui.add_space(PART_GAP);
                }
            }
            let button = egui::Button::new("Merge").min_size(BUTTON);
            let button = ui.add_enabled(verdict.can_merge(), button);
            let button = button
                .on_disabled_hover_text("Only objects that touch face to face can be merged.");
            button.clicked()
        })
        .inner
    })
}

/// What there is to say of how the bodies meet, and whether each part of it is exact.
fn findings(fit: Fit, joins: &[Join], unit: LengthUnit) -> Vec<(String, bool)> {
    if fit != Fit::Touching {
        return vec![(describe(fit, unit), false)];
    }
    let overlap = joins::overlap_between(joins);
    let overlap = overlap.map(|overlap| (describe_apart(-overlap, unit), false));
    // The kernel does not tell bodies that overlap from those that only touch.
    let is_touching = overlap.is_none() || joins.iter().any(Join::is_touching);
    let touching = is_touching.then(|| (describe(fit, unit), true));
    let sides = joins::alignment(joins).map(|alignment| match alignment {
        Alignment::Full => ("Lined up".to_owned(), true),
        Alignment::Partial => ("Some sides lined up".to_owned(), true),
        Alignment::Out(out) => {
            let out = unit.describe(out).to_lowercase();
            (format!("Sides {out} out"), false)
        }
    });
    [touching, overlap, sides].into_iter().flatten().collect()
}

fn tell(ui: &mut Ui, text: String, is_exact: bool) {
    let color = if is_exact { green() } else { yellow() };
    let (dot, _) = ui.allocate_exact_size(Vec2::splat(DOT), Sense::hover());
    ui.painter().circle_filled(dot.center(), DOT / 2.0, color);
    ui.label(RichText::new(text).color(color));
}

/// How bodies stand to one another, in a few words.
pub fn describe(fit: Fit, unit: LengthUnit) -> String {
    match fit {
        Fit::Touching => "Touching".to_owned(),
        Fit::Grazing => "Touching only along a line or point".to_owned(),
        Fit::Apart(gap) => describe_apart(gap, unit),
    }
}

#[cfg(test)]
mod tests {
    use glam::DVec3;

    use super::*;
    use crate::kernel::protocol::Past;
    use crate::shape_maker::Placed;
    use crate::ui::SMALLEST_WINDOW;
    use crate::ui::test_support::Screen;
    use crate::ui::toolbar::{self, Tools};
    use crate::viewport::axes::WorkPlane;
    use crate::viewport::floor_contact::FloorContact;

    struct Rig {
        screen: Screen,
        verdict: Verdict,
        joins: Vec<Join>,
        unit: LengthUnit,
        merges: usize,
        places: [Rect; 2],
    }

    impl Rig {
        fn new(verdict: Verdict) -> Self {
            Self::in_window(verdict, vec2(1280.0, 800.0))
        }

        fn in_window(verdict: Verdict, size: Vec2) -> Self {
            let mut rig = Self {
                screen: Screen::new(size),
                verdict,
                joins: Vec::new(),
                unit: LengthUnit::Millimetre,
                merges: 0,
                places: [Rect::ZERO; 2],
            };
            rig.with(|screen, ui| screen.settle(ui));
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            act(&mut self.screen, &mut |ctx| {
                let (mut tools, past) = (Tools::default(), Past::default());
                let bar = toolbar::show(ctx, &mut tools, &past, &[], WorkPlane::XY, self.unit).rect;
                let (strip, merge) = show(ctx, bar, 2, &self.verdict, &self.joins, self.unit);
                self.merges += usize::from(merge);
                self.places = [bar, strip];
            });
        }
    }

    #[test]
    fn touching_bodies_are_merged_at_a_click() {
        let mut rig = Rig::new(Verdict::Fits(Fit::Touching));
        assert!(rig.screen.shows("2 objects") && rig.screen.shows("Touching"));
        rig.with(|screen, ui| screen.click("Merge", 0, ui));
        assert_eq!(rig.merges, 1);
    }

    #[test]
    fn bodies_that_cannot_be_merged_say_why() {
        let failed = "The shape could not be worked out.";
        for (verdict, reason) in [
            (Verdict::Fits(Fit::Apart(2.0)), "Gap 2 mm"),
            (Verdict::Fits(Fit::Apart(1e-5)), "Gap under 0.001 mm"),
            (
                Verdict::Fits(Fit::Grazing),
                "Touching only along a line or point",
            ),
            (Verdict::Failed(failed.into()), failed),
            (Verdict::Waiting, "Merge"),
        ] {
            let mut rig = Rig::new(verdict);
            assert!(rig.screen.shows(reason), "{:?}", rig.screen.words);
            rig.with(|screen, ui| screen.click("Merge", 0, ui));
            assert_eq!(rig.merges, 0, "{reason}");
        }
    }

    /// Two blocks, one starting where the other one ends but for this much.
    fn blocks(by: [f64; 3]) -> Vec<Join> {
        let size = DVec3::new(30.0, 30.0, 20.0);
        let [one, other] = [DVec3::ZERO, DVec3::Y * 30.0 + DVec3::from_array(by)].map(|min| {
            let mesh = Placed::Box { min, size }.preview();
            let contact = FloorContact::of(&mesh).expect("not empty");
            (mesh, contact)
        });
        joins::between((&one.0, &one.1), (&other.0, &other.1))
    }

    #[test]
    fn what_is_not_in_line_is_told_before_merging() {
        let all = [
            "Touching",
            "Lined up",
            "Some sides lined up",
            "Overlap 1 mm",
            "Sides 1 mm out",
        ];
        for (by, expected) in [
            ([0.0; 3], &["Touching", "Lined up"][..]),
            ([1.0, 0.0, 0.0], &["Touching", "Sides 1 mm out"]),
            ([12.0, 0.0, 0.0], &["Touching", "Some sides lined up"]),
            ([12.0, 0.0, 9.0], &["Touching"]),
            ([0.0, -1.0, 0.0], &["Overlap 1 mm"]),
        ] {
            let mut rig = Rig::new(Verdict::Fits(Fit::Touching));
            rig.joins = blocks(by);
            rig.with(|screen, ui| screen.settle(ui));
            let shown = all.iter().filter(|words| rig.screen.shows(words));
            assert!(shown.eq(expected), "{:?}", rig.screen.words);
            rig.with(|screen, ui| screen.click("Merge", 0, ui));
            assert_eq!(rig.merges, 1, "it may be meant");
        }
        // A gap between the bodies says it all.
        let mut rig = Rig::new(Verdict::Fits(Fit::Apart(1.0)));
        rig.joins = blocks([0.0, 1.0, 0.0]);
        rig.with(|screen, ui| screen.settle(ui));
        assert!(rig.screen.shows("Gap 1 mm") && !rig.screen.shows("Touching"));
    }

    #[test]
    fn a_gap_is_told_in_the_unit_in_use() {
        let mut rig = Rig::new(Verdict::Fits(Fit::Apart(25.4)));
        rig.unit = LengthUnit::Inch;
        rig.with(|screen, ui| screen.settle(ui));
        assert!(rig.screen.shows("Gap 1 in"), "{:?}", rig.screen.words);
    }

    #[test]
    fn the_strip_stays_above_the_toolbar_and_on_the_screen() {
        for size in [vec2(1280.0, 800.0), SMALLEST_WINDOW] {
            for fit in [Fit::Touching, Fit::Grazing, Fit::Apart(1234.567)] {
                let mut rig = Rig::in_window(Verdict::Fits(fit), size);
                rig.unit = LengthUnit::Inch;
                rig.joins = [blocks([0.0, -1.234, 0.0]), blocks([1.234, 0.0, 0.0])].concat();
                rig.with(|screen, ui| screen.settle(ui));
                let [bar, strip] = rig.places;
                assert!(strip.bottom() < bar.top());
                assert!(Rect::from_min_size(Default::default(), size).contains_rect(strip));
                assert!(strip.height() < 50.0, "{strip}");
            }
        }
    }
}
