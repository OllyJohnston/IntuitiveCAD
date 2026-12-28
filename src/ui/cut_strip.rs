//! The strip above the toolbar while a body is about to cut others.

use egui::{Button, FontId, Id, Rect, RichText, Sense, TextStyle, Ui, Vec2};

use super::join_marks::green;
use super::length_box;
use super::object_list::describe;
use super::strip::{self, BUTTON, PART_GAP};
use super::{blue_tick, listed};
use crate::shape_maker::SIZE_LIMITS;
use crate::units::LengthUnit;
use crate::viewport::sizes::Listed;

const DOT: f32 = 8.0;
/// How many letters of a name there is room for, and how many names.
const LETTERS: usize = 24;
const NAMES: usize = 3;
/// How many different sizes there is room for.
const SIZES: usize = 2;
/// How much of the width the buttons, the gaps and the edges take up, and what goes with clearance.
const REST: f32 = 300.0;
const CLEARANCE: f32 = 250.0;

fn strip_id() -> Id {
    Id::unique("cut strip")
}

/// What is about to be cut, and how.
#[derive(Clone, Debug, PartialEq)]
pub struct Cutting {
    /// What the cutter is called.
    pub cutter: String,
    /// All that is to be cut.
    pub cuts: Vec<Cut>,
    /// What to say when that is nothing.
    pub none: &'static str,
    pub refused: Option<String>,
    pub keeps: bool,
    /// In millimetres.
    pub clearance: f64,
    pub can_cut: bool,
}

/// A body to cut, or a board of one.
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    pub name: String,
    /// The sizes of each piece that goes.
    pub pieces: Vec<[Option<Listed>; 3]>,
    pub is_through: bool,
}

/// What was clicked or typed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Entered {
    pub keeps: Option<bool>,
    pub clearance: Option<f64>,
    pub is_done: bool,
    pub is_cancelled: bool,
}

/// Draws the strip above `toolbar`, and returns the space it takes up and what was entered.
pub fn show(
    ctx: &egui::Context,
    toolbar: Rect,
    cutting: &Cutting,
    unit: LengthUnit,
) -> (Rect, Entered) {
    let width = ctx.content_rect().width();
    let failure = cutting.refused.as_deref();
    strip::show(ctx, strip_id(), toolbar, failure, |ui, numbers| {
        let words = [
            named(&cutting.cuts, cutting.none),
            sizes_of(&cutting.cuts, unit),
            through(&cutting.cuts),
        ];
        let keep = format!("Keep {}", shortened(&cutting.cutter));
        let said = words.iter().map(|said| said.short.as_str());
        let said: f32 = said.chain([&*keep]).map(|said| width_of(ui, said)).sum();
        let clearance = if cutting.keeps { CLEARANCE } else { 0.0 };
        let fits = said + clearance + REST < width;
        let mut entered = Entered::default();
        let mut enter = |ui: &mut Ui| {
            let mut keeps = cutting.keeps;
            let keep = blue_tick(ui, &mut keeps, &keep).on_hover_text(
                "Leave the object that does the cutting where it is, such as a shelf in its slot.",
            );
            entered.keeps = keep.changed().then_some(keeps);
            // It comes and goes, and must not turn what comes after it into something else.
            let number = cutting.keeps.then(|| {
                ui.add_space(PART_GAP);
                let clearance = ui.scope(|ui| {
                    let name = ui.label("Clearance");
                    let limits = (0.0, SIZE_LIMITS.1);
                    let (number, typed) = length_box::live(ui, cutting.clearance, limits, unit);
                    entered.clearance = typed;
                    ui.label("on each side");
                    let number = number.labelled_by(name.id);
                    number.on_hover_text(
                        "How much room to leave round it. With any at all the objects do not touch, \
                         and cannot be merged.",
                    )
                });
                numbers.push(&clearance.inner);
                clearance.inner
            });
            ui.add_space(PART_GAP);
            let numbers: Vec<_> = number.iter().collect();
            let cut = Button::new("Cut")
                .min_size(BUTTON)
                .selected(cutting.can_cut);
            entered.is_done = strip::finish(ui, cut, "Enter does too.", cutting.can_cut, &numbers);
            let cancel = ui.add(Button::new("Cancel").min_size(BUTTON));
            entered.is_cancelled = cancel.on_hover_text("Escape does too.").clicked();
        };
        if fits {
            ui.horizontal(|ui| {
                tell(ui, words);
                ui.add_space(PART_GAP);
                enter(ui);
            });
        } else {
            ui.vertical(|ui| {
                ui.horizontal(|ui| tell(ui, words));
                ui.horizontal(enter);
            });
        }
        entered
    })
}

/// Something to say, and all of it if that is too long for the strip.
struct Said {
    short: String,
    full: Option<String>,
}

impl Said {
    fn new(short: String, full: String) -> Self {
        let full = (full != short).then_some(full);
        Self { short, full }
    }
}

fn tell(ui: &mut Ui, [named, sizes, through]: [Said; 3]) {
    let say = |ui: &mut Ui, words: RichText, full: Option<String>| {
        let label = ui.label(words);
        if let Some(full) = full {
            label.on_hover_text(full);
        }
    };
    say(ui, RichText::new(named.short).strong(), named.full);
    if !sizes.short.is_empty() {
        ui.add_space(PART_GAP);
        say(ui, sizes.short.into(), sizes.full);
    }
    if !through.short.is_empty() {
        ui.add_space(PART_GAP);
        let (dot, _) = ui.allocate_exact_size(Vec2::splat(DOT), Sense::hover());
        ui.painter().circle_filled(dot.center(), DOT / 2.0, green());
        let words = RichText::new(through.short).color(green());
        say(ui, words, through.full);
    }
}

fn width_of(ui: &Ui, words: &str) -> f32 {
    let font: FontId = TextStyle::Body.resolve(ui.style());
    let color = ui.visuals().text_color();
    let galley = ui.painter().layout_no_wrap(words.to_owned(), font, color);
    galley.size().x
}

fn named(cuts: &[Cut], none: &str) -> Said {
    if cuts.is_empty() {
        return Said::new(none.to_owned(), none.to_owned());
    }
    let names = || cuts.iter().map(|cut| cut.name.clone());
    let mut short: Vec<_> = names().map(|name| shortened(&name)).collect();
    if short.len() > NAMES {
        // It takes no more room to name the last one than to say that there is one more.
        let more = short.split_off(NAMES - 1).len();
        short.push(format!("{more} more"));
    }
    let full: Vec<_> = names().collect();
    let [short, full] = [short, full].map(|names| format!("Cuts {}", listed(&names)));
    Said::new(short, full)
}

fn sizes_of(cuts: &[Cut], unit: LengthUnit) -> Said {
    let mut sizes: Vec<(String, usize)> = Vec::new();
    for piece in cuts.iter().flat_map(|cut| &cut.pieces) {
        let size = describe(*piece, unit);
        match sizes.iter_mut().find(|(other, _)| *other == size) {
            Some((_, count)) => *count += 1,
            None => sizes.push((size, 1)),
        }
    }
    let count: usize = sizes.iter().map(|(_, count)| count).sum();
    if count == 0 {
        return Said::new(String::new(), String::new());
    }
    let is_too_long = sizes.len() > SIZES;
    let sizes = sizes.into_iter().map(|(size, count)| match count {
        1 => size,
        _ => format!("{count} pieces of {size}"),
    });
    let sizes: Vec<_> = sizes.collect();
    let full = format!("Takes out {}", listed(&sizes));
    let short = if is_too_long {
        format!("Takes out {count} pieces")
    } else {
        full.clone()
    };
    Said::new(short, full)
}

/// Which of them the cutter comes out of at the other side.
fn through(cuts: &[Cut]) -> Said {
    let through = cuts.iter().filter(|cut| cut.is_through);
    let names: Vec<_> = through.map(|cut| cut.name.clone()).collect();
    if names.is_empty() {
        return Said::new(String::new(), String::new());
    }
    let short = "Right through".to_owned();
    if names.len() == cuts.len() {
        return Said::new(short.clone(), short);
    }
    let full = format!("{short} {}", listed(&names));
    let short = match &*names {
        [name] => format!("{short} {}", shortened(name)),
        _ => format!("{short} {} of {}", names.len(), cuts.len()),
    };
    Said::new(short, full)
}

/// A name that is cut short if it is too long.
fn shortened(name: &str) -> String {
    if name.chars().count() <= LETTERS {
        return name.to_owned();
    }
    let short: String = name.chars().take(LETTERS - 1).collect();
    format!("{}…", short.trim_end())
}

#[cfg(test)]
mod tests {
    use egui::{Key, vec2};

    use super::*;
    use crate::kernel::protocol::Past;
    use crate::ui::SMALLEST_WINDOW;
    use crate::ui::test_support::Screen;
    use crate::ui::toolbar::{self, Tools};
    use crate::viewport::axes::{Axis, WorkPlane};
    use crate::viewport::changes::{End, Kept, Size};

    struct Rig {
        screen: Screen,
        cutting: Cutting,
        entered: Vec<Entered>,
        places: [Rect; 2],
    }

    impl Rig {
        fn new(cutting: Cutting) -> Self {
            Self::in_window(cutting, vec2(1400.0, 800.0))
        }

        fn in_window(cutting: Cutting, size: Vec2) -> Self {
            let mut rig = Self {
                screen: Screen::new(size),
                cutting,
                entered: Vec::new(),
                places: [Rect::ZERO; 2],
            };
            rig.settle();
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            act(&mut self.screen, &mut |ctx| {
                let unit = LengthUnit::Millimetre;
                let (mut tools, past) = (Tools::default(), Past::default());
                let bar = toolbar::show(ctx, &mut tools, &past, &[], WorkPlane::XY, unit).rect;
                let (strip, entered) = show(ctx, bar, &self.cutting, unit);
                self.cutting.keeps = entered.keeps.unwrap_or(self.cutting.keeps);
                self.cutting.clearance = entered.clearance.unwrap_or(self.cutting.clearance);
                if entered != Entered::default() {
                    self.entered.push(entered);
                }
                self.places = [bar, strip];
            });
        }

        fn settle(&mut self) {
            self.with(|screen, ui| screen.settle(ui));
        }

        fn click(&mut self, words: &str) {
            self.with(|screen, ui| screen.click(words, 0, ui));
        }

        fn press(&mut self, key: Key) {
            self.with(|screen, ui| screen.press(key, ui));
        }

        fn count(&self, is_it: impl Fn(&Entered) -> bool) -> usize {
            self.entered.iter().filter(|entered| is_it(entered)).count()
        }
    }

    fn hole() -> [Option<Listed>; 3] {
        let listed = |size, length| Listed {
            size,
            length,
            can_change: true,
            kept: Kept::default(),
        };
        let across = listed(Size::Diameter(Axis::Z), 20.0);
        [
            Some(across),
            None,
            Some(listed(Size::Along(Axis::Z, End::Max), 18.0)),
        ]
    }

    fn cut(name: &str, is_through: bool) -> Cut {
        Cut {
            name: name.into(),
            pieces: vec![hole()],
            is_through,
        }
    }

    fn cutting(cuts: Vec<Cut>) -> Cutting {
        Cutting {
            cutter: "Cylinder 1".into(),
            can_cut: !cuts.is_empty(),
            cuts,
            none: "Click an object to cut",
            refused: None,
            keeps: false,
            clearance: 0.0,
        }
    }

    #[test]
    fn it_says_what_goes_and_whether_it_comes_out_at_the_other_side() {
        let rig = |cuts| Rig::new(cutting(cuts)).screen;
        let screen = rig(vec![cut("Box 1", true)]);
        for words in ["Cuts Box 1", "Takes out Ø 20 × 18 mm", "Right through"] {
            assert!(screen.shows(words), "{:?}", screen.words);
        }
        let screen = rig(vec![cut("Left side", true), cut("Back", false)]);
        for words in [
            "Cuts Left side and Back",
            "Takes out 2 pieces of Ø 20 × 18 mm",
            "Right through Left side",
        ] {
            assert!(screen.shows(words), "{:?}", screen.words);
        }
        let screen = rig(["A", "B", "C", "D"].map(|name| cut(name, false)).into());
        assert!(screen.shows("Cuts A, B and 2 more"));
        assert!(!screen.shows("Right through"));
        let screen = rig(["A", "B", "C"].map(|name| cut(name, false)).into());
        assert!(screen.shows("Cuts A, B and C"));
        assert!(rig(Vec::new()).shows("Click an object to cut"));
    }

    #[test]
    fn cut_or_enter_does_it_and_cancel_does_not() {
        let mut rig = Rig::new(cutting(vec![cut("Box 1", true)]));
        rig.click("Cut");
        rig.press(Key::Enter);
        assert_eq!(rig.count(|entered| entered.is_done), 2);
        rig.click("Cancel");
        assert_eq!(rig.count(|entered| entered.is_cancelled), 1);
        assert_eq!(rig.count(|entered| entered.is_done), 2);

        let mut refused = cutting(vec![cut("Box 1", false)]);
        refused.can_cut = false;
        refused.refused = Some("Box 1 cannot be cut. Nothing would be left of it.".into());
        let mut rig = Rig::new(refused);
        assert!(
            rig.screen
                .shows("Box 1 cannot be cut. Nothing would be left of it.")
        );
        rig.click("Cut");
        rig.press(Key::Enter);
        assert_eq!(rig.count(|entered| entered.is_done), 0);
    }

    #[test]
    fn clearance_is_there_to_type_only_while_the_cutter_is_kept() {
        let mut rig = Rig::new(cutting(vec![cut("Box 1", true)]));
        assert!(!rig.screen.shows("Clearance"));
        rig.click("Keep Cylinder 1");
        assert!(rig.cutting.keeps);
        rig.settle();
        assert!(rig.screen.shows("Clearance") && rig.screen.shows("on each side"));
        rig.press(Key::Tab);
        rig.settle();
        rig.with(|screen, ui| screen.type_in("0.2", ui));
        assert_eq!(rig.cutting.clearance, 0.2);
        rig.press(Key::Enter);
        assert_eq!(rig.count(|entered| entered.is_done), 1);
        rig.click("Keep Cylinder 1");
        rig.settle();
        assert!(!rig.screen.shows("Clearance"));
    }

    #[test]
    fn the_strip_fits_on_the_screen_whatever_it_says() {
        for size in [vec2(1280.0, 800.0), SMALLEST_WINDOW] {
            let name = "The left side of the bookcase in the hall";
            let mut long = cutting([name; 3].map(|name| cut(name, true)).into());
            long.cutter = name.into();
            long.keeps = true;
            let short = cutting(vec![cut("Box 1", true)]);
            for (cutting, height) in [(long, 80.0), (short, 50.0)] {
                let rig = Rig::in_window(cutting, size);
                let [bar, strip] = rig.places;
                assert!(strip.bottom() < bar.top());
                assert!(Rect::from_min_size(Default::default(), size).contains_rect(strip));
                assert!(strip.height() < height, "{strip}");
            }
        }
    }
}
