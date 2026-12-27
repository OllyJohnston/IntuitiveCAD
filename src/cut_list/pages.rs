//! Lays the cut list out on paper: a page to take to the shop, and then every sheet to cut.

use std::mem;

use egui::{Rect, pos2};
use glam::{DVec2, dvec2};

use super::hatching::hatches;
use super::kind::{Across, Kind};
use super::layout::{Place, Sheet, Size};
use super::parts::Row;
use super::planner::{Cut, Drawing, Plan, Scope};
use super::stock::Cuts;
use super::wording::{
    describe, describe_size, describe_use, figures, names_of, noun, numbered, trouble,
};
use crate::pdf::{Color, Fonts, Mark, PAPER, Page, Style};
use crate::units::LengthUnit;

/// How far everything stays from the edges of the paper.
const EDGE: f64 = 36.0;
const RIGHT: f64 = PAPER.x - EDGE;
const WIDTH: f64 = RIGHT - EDGE;
/// Between what is at the top of every page and what is at the bottom.
const TOP: f64 = 80.0;
const BOTTOM: f64 = PAPER.y - EDGE - 22.0;

const TITLE_SIZE: f64 = 20.0;
const HEADING_SIZE: f64 = 13.0;
const WORDS_SIZE: f64 = 11.0;
const SMALL_SIZE: f64 = 9.5;
/// What to write a part's name on it in, from the best to the smallest that can still be read.
const PIECE_SIZES: [f64; 3] = [10.0, 8.5, 7.0];
const NUMBER_SIZE: f64 = 6.0;
/// From one line to the next, for each point of their size.
const LEADING: f64 = 1.25;
const ROW_GAP: f64 = 6.0;

/// Where the columns end on the first page.
const STOCK_RIGHT: f64 = RIGHT - 70.0;
const PART_SIZE_RIGHT: f64 = RIGHT - 80.0;
const COLUMN_WIDTH: f64 = 60.0;
const PART_SIZE_WIDTH: f64 = 150.0;

/// Leaves some room below for what to cut from it.
const TALLEST_SHEET: f64 = 420.0;
/// Of every length, however wide that really is.
const LENGTH_HEIGHT: f64 = 30.0;
/// How many parts have to fit below a sheet or a length for their list to start there.
const LEAST_LISTED: usize = 3;
const TICK: f64 = 9.0;
const HATCH_GAP: f32 = 5.0;

const INK: Color = [28, 28, 30];
const FAINT: Color = [105, 105, 110];
const RULE: Color = [205, 205, 210];
const ALERT: Color = [176, 32, 24];
const HATCH: Color = [150, 150, 155];
const SHEET_FILL: Color = [239; 3];
const PIECE_FILL: Color = [250, 238, 218];

const PLAIN: Style = Style {
    size: WORDS_SIZE,
    color: INK,
    is_bold: false,
};
const SMALL: Style = Style {
    size: SMALL_SIZE,
    color: FAINT,
    is_bold: false,
};
const HEADING: Style = Style {
    size: HEADING_SIZE,
    color: INK,
    is_bold: true,
};

/// Everything to put on paper.
#[derive(Clone, Debug)]
pub struct Handout {
    /// Of the project.
    pub name: String,
    pub date: String,
    pub unit: LengthUnit,
    pub plans: Vec<Plan>,
    pub cuts: Cuts,
    pub scope: Scope,
}

impl Handout {
    pub fn pages(&self, fonts: &Fonts) -> Vec<Page> {
        let mut paper = Paper {
            fonts,
            done: Vec::new(),
            page: Page::new(),
            y: TOP,
        };
        self.materials(&mut paper);
        self.parts(&mut paper);
        let mut was_length = false;
        for plan in &self.plans {
            let kind = &plan.group.kind;
            let drawings = plan.drawings(&self.cuts.supply_of(*kind)).into_iter();
            let mut before = 0;
            for drawing in drawings.filter(|own| !own.is_blank()) {
                let is_length = kind.is_length();
                if !(is_length && was_length) {
                    paper.turn_over();
                }
                was_length = is_length;
                self.sheet(&mut paper, plan, &drawing, before);
                before += drawing.count;
            }
        }
        paper.turn_over();
        let mut pages = paper.done;
        let count = pages.len();
        for (index, page) in pages.iter_mut().enumerate() {
            page.extend(self.frame(fonts, index + 1, count));
        }
        pages
    }

    /// What is at the top and at the bottom of every page.
    fn frame(&self, fonts: &Fonts, number: usize, count: usize) -> Page {
        let mut paper = Paper {
            fonts,
            done: Vec::new(),
            page: Page::new(),
            y: 0.0,
        };
        let title = Style {
            size: TITLE_SIZE,
            ..HEADING
        };
        let date = Style {
            color: FAINT,
            ..PLAIN
        };
        let line = EDGE + TITLE_SIZE;
        let left = paper.right(RIGHT, line, &self.date, date);
        let name = paper.cut_short(&self.name, title.size, left - 16.0 - EDGE);
        paper.words(EDGE, line, &name, title);
        paper.rule(line + 9.0, 1.0, INK);

        let unit = self.unit.symbol();
        let blade = self.unit.figure(self.cuts.blade);
        let mut about = format!("Saw blade {blade} {unit} · sizes in {unit}");
        if self.scope == Scope::Selected {
            about += " · only the selected objects";
        }
        let line = PAPER.y - EDGE - 4.0;
        paper.rule(line - 12.0, 0.5, RULE);
        paper.words(EDGE, line, &about, SMALL);
        paper.right(RIGHT, line, &format!("Page {number} of {count}"), SMALL);
        paper.page
    }

    /// What to buy, and whatever could make that too little.
    fn materials(&self, paper: &mut Paper<'_>) {
        let heading = |paper: &mut Paper<'_>, more: &str| {
            let line = paper.next_line(HEADING_SIZE);
            paper.words(EDGE, line, &format!("Materials{more}"), HEADING);
            paper.right(STOCK_RIGHT, line, "Stock", SMALL);
            paper.right(RIGHT, line, "To buy", SMALL);
            paper.end_row();
        };
        heading(paper, "");
        let width = STOCK_RIGHT - COLUMN_WIDTH - EDGE;
        for plan in &self.plans {
            let kind = &plan.group.kind;
            if !plan.has_stock() {
                let what = format!("{}: no sizes added yet", describe(kind, self.unit));
                paper.paragraph(&what, PLAIN);
                paper.end_row();
            }
            let supply = self.cuts.supply_of(*kind);
            for needed in plan.needed() {
                let count = needed.from_stock + needed.bought;
                let what = describe_size(kind, needed.size, self.unit);
                let lines = paper.wrap(&format!("{count} × {what}"), WORDS_SIZE, width);
                if paper.make_room(paper.height(&lines, PLAIN)) {
                    heading(paper, ", continued");
                }
                let line = paper.lines(EDGE, &lines, PLAIN);
                let mut own = supply.sized().filter(|(size, _)| *size == needed.size);
                let in_stock = own.next().map_or(0, |(_, own)| own.in_stock);
                paper.right(STOCK_RIGHT, line, &in_stock.to_string(), PLAIN);
                let to_buy = Style {
                    is_bold: needed.bought > 0,
                    ..PLAIN
                };
                paper.right(RIGHT, line, &needed.bought.to_string(), to_buy);
                paper.end_row();
            }
        }
        let missing: usize = self.plans.iter().map(not_cut).sum();
        if missing > 0 {
            let parts = if missing == 1 { "part is" } else { "parts are" };
            let warning = format!(
                "{missing} {parts} not cut from anything yet, so there may be more to buy."
            );
            let style = Style {
                color: ALERT,
                is_bold: true,
                ..PLAIN
            };
            paper.paragraph(&warning, style);
        }
        paper.y += 18.0;
    }

    /// Every part with its size, whatever it is cut from.
    fn parts(&self, paper: &mut Paper<'_>) {
        let rows = self.plans.iter().flat_map(|plan| &plan.group.rows);
        let count: usize = rows.map(|row| row.parts.len()).sum();
        let heading = |paper: &mut Paper<'_>, more: &str| {
            let line = paper.next_line(HEADING_SIZE);
            paper.words(EDGE, line, &format!("Parts ({count}){more}"), HEADING);
            paper.right(PART_SIZE_RIGHT, line, "Length × width × depth", SMALL);
            paper.right(RIGHT, line, "How many", SMALL);
            paper.end_row();
        };
        let width = PART_SIZE_RIGHT - PART_SIZE_WIDTH - EDGE;
        // The heading never stands at the bottom of a page by itself.
        paper.make_room(90.0);
        heading(paper, "");
        for plan in &self.plans {
            let of = |paper: &mut Paper<'_>, more: &str| {
                let of = format!("{}{more}", describe(&plan.group.kind, self.unit));
                paper.paragraph(&of, SMALL);
                paper.y += 3.0;
            };
            if paper.make_room(45.0) {
                heading(paper, ", continued");
            }
            of(paper, "");
            for (index, row) in plan.group.rows.iter().enumerate() {
                let lines = paper.wrap(&row.names().join(", "), WORDS_SIZE, width);
                let trouble = trouble(plan, index);
                let more = trouble.as_ref().map_or(0.0, |_| SMALL_SIZE * LEADING);
                if paper.make_room(paper.height(&lines, PLAIN) + more) {
                    heading(paper, ", continued");
                    of(paper, ", continued");
                }
                let line = paper.lines(EDGE, &lines, PLAIN);
                let size = self.size_of(&plan.group.kind, row);
                paper.right(PART_SIZE_RIGHT, line, &size, PLAIN);
                paper.right(RIGHT, line, &row.parts.len().to_string(), PLAIN);
                if let Some(trouble) = trouble {
                    let style = Style {
                        color: ALERT,
                        ..SMALL
                    };
                    paper.paragraph(&trouble, style);
                }
                paper.end_row();
            }
            paper.y += 8.0;
        }
    }

    /// All the sides of a part, the longest first.
    fn size_of(&self, kind: &Kind, row: &Row) -> String {
        let round = matches!(kind.across, Some(Across::Round));
        let mut sides = [row.length, row.width, kind.thickness];
        sides.sort_by(|a, b| b.total_cmp(a));
        let [length, width, depth] = sides.map(|own| self.unit.figure(own));
        if round {
            let across = self.unit.figure(kind.thickness);
            let length = self.unit.figure(row.length);
            format!("{length} × {across} round")
        } else {
            format!("{length} × {width} × {depth}")
        }
    }

    /// A sheet or a length to cut up, followed by a list of what comes from it to tick off.
    fn sheet(&self, paper: &mut Paper<'_>, plan: &Plan, drawing: &Drawing<'_>, before: usize) {
        let kind = &plan.group.kind;
        let sheet = &drawing.sheet;
        let size = picture_size(plan, sheet);
        let which = numbered(kind, before, drawing.count);
        let title = format!("{which}: {}", describe_size(kind, sheet.size, self.unit));
        let used = describe_use(sheet.used());
        let used_width = paper.fonts.width(&used, WORDS_SIZE);
        let lines = paper.wrap(&title, HEADING_SIZE, WIDTH - used_width - 16.0);
        let row = WORDS_SIZE * LEADING + ROW_GAP;
        let listed = drawing.cuts.iter().map(|cut| cut.parts.len()).sum();
        paper.make_room(100.0 + size.y + row * LEAST_LISTED.min(listed) as f64);

        let line = paper.lines(EDGE, &lines, HEADING);
        paper.right(RIGHT, line, &used, PLAIN);
        paper.y += 2.0;
        paper.paragraph(&self.note(kind, drawing), SMALL);
        paper.y += 6.0;
        let min = dvec2(EDGE, paper.y);
        paper.y += size.y + 8.0;
        let numbers = self.picture(paper, kind, drawing, min, size);
        let has_grain = plan.group.rows.iter().any(|row| !row.can_turn);
        if has_grain && !kind.is_length() {
            grain_arrow(paper);
        }
        self.list(paper, kind, drawing, &numbers);
    }

    /// What to know before the first cut.
    fn note(&self, kind: &Kind, drawing: &Drawing<'_>) -> String {
        let sheet = &drawing.sheet;
        let from = if sheet.is_bought {
            "To buy"
        } else {
            "In stock"
        };
        let mut note = from.to_owned();
        if sheet.trim.length > 0 {
            let trim = self.unit.describe(sheet.trim.length as f64 / 1000.0);
            let edges = if kind.is_length() {
                "both ends"
            } else {
                "every edge"
            };
            note += &format!(" · trim {trim} off {edges} first");
        }
        match drawing.count {
            1 => {}
            2 => note += " · cut both the same",
            count => note += &format!(" · cut all {count} the same"),
        }
        note
    }

    /// Draws a sheet with everything where it is cut out. Returns which of its parts have a number
    /// on them, for want of room for a name.
    fn picture(
        &self,
        paper: &mut Paper<'_>,
        kind: &Kind,
        drawing: &Drawing<'_>,
        min: DVec2,
        size: DVec2,
    ) -> Vec<bool> {
        let sheet = &drawing.sheet;
        let sides = |own: Size| dvec2(own.length as f64, own.width as f64);
        let scale = size / sides(sheet.size);
        let trim = (sides(sheet.trim) * scale).min(size / 2.0);
        paper.rectangle(min, size, Some(SHEET_FILL), None);
        let rect = |min: DVec2, max: DVec2| {
            let [min, max] = [min, max].map(|own| pos2(own.x as f32, own.y as f32));
            Rect::from_min_max(min, max)
        };
        let room = rect(min + trim, min + size - trim);
        for ends in hatches(rect(min, min + size), room, HATCH_GAP) {
            let ends = ends.map(|own| dvec2(own.x.into(), own.y.into()));
            paper.line(ends, 0.5, HATCH);
        }
        let on_paper = |place: Place| {
            let corner = min + trim + sides(place.at) * scale;
            [corner, sides(place.size) * scale]
        };
        for place in &sheet.left_over {
            let [corner, size] = on_paper(*place);
            let figures = figures(kind, place.size, self.unit);
            let long = format!("Left over {figures}");
            paper.write_on(
                corner,
                size,
                &[&[(long.as_str(), false)], &[(figures.as_str(), false)]],
                FAINT,
            );
        }
        let mut numbers = Vec::new();
        for (index, cut) in drawing.cuts.iter().enumerate() {
            let [corner, size] = on_paper(cut.place);
            paper.rectangle(corner, size, Some(PIECE_FILL), Some((0.6, INK)));
            numbers.push(!self.name_on(paper, kind, cut, corner, size));
            if numbers[index] {
                let number = (index + 1).to_string();
                let style = Style {
                    size: NUMBER_SIZE,
                    ..PLAIN
                };
                let across = paper.fonts.width(&number, NUMBER_SIZE);
                let middle = corner + size / 2.0;
                paper.words(
                    middle.x - across / 2.0,
                    middle.y + 0.35 * NUMBER_SIZE,
                    &number,
                    style,
                );
            }
        }
        paper.rectangle(min, size, None, Some((0.8, INK)));
        numbers
    }

    /// Writes what a part is called on it. Returns whether there was room.
    fn name_on(
        &self,
        paper: &mut Paper<'_>,
        kind: &Kind,
        cut: &Cut<'_>,
        corner: DVec2,
        room: DVec2,
    ) -> bool {
        let name = names_of(cut);
        let size = figures(kind, cut.place.size, self.unit);
        let both = format!("{name}  {size}");
        let (name, size) = ((name.as_str(), true), (size.as_str(), false));
        let ways: [&[(&str, bool)]; 3] = [&[name, size], &[(&both, true)], &[name]];
        paper.write_on(corner, room, &ways, INK)
    }

    fn list(&self, paper: &mut Paper<'_>, kind: &Kind, drawing: &Drawing<'_>, numbers: &[bool]) {
        let each = if drawing.count > 1 { "these" } else { "this" };
        let ending = if drawing.count > 1 { "s" } else { "" };
        let title = format!("Cut from {each} {}{ending}", noun(kind));
        let heading = |paper: &mut Paper<'_>, more: &str| {
            let style = Style {
                size: WORDS_SIZE,
                ..HEADING
            };
            paper.paragraph(&format!("{title}{more}"), style);
            paper.end_row();
        };
        heading(paper, "");
        let left = EDGE + TICK + 8.0;
        for (index, cut) in drawing.cuts.iter().enumerate() {
            let Size { length, width } = cut.place.size;
            let size = Size::new(length.max(width), length.min(width));
            let size = if kind.is_length() {
                cut.place.size
            } else {
                size
            };
            let size = figures(kind, size, self.unit);
            for (_, name) in &cut.parts {
                let name = if numbers[index] {
                    format!("{}. {name}", index + 1)
                } else {
                    (*name).to_owned()
                };
                let width = RIGHT - PART_SIZE_WIDTH - left;
                let lines = paper.wrap(&name, WORDS_SIZE, width);
                if paper.make_room(paper.height(&lines, PLAIN)) {
                    heading(paper, ", continued");
                }
                let line = paper.lines(left, &lines, PLAIN);
                paper.right(RIGHT, line, &size, PLAIN);
                let corner = dvec2(EDGE + 0.5, line - TICK + 0.5);
                paper.rectangle(corner, DVec2::splat(TICK), None, Some((0.8, INK)));
                paper.end_row();
            }
        }
        paper.y += 18.0;
    }
}

/// How many parts there is nothing to cut from.
fn not_cut(plan: &Plan) -> usize {
    let rows = plan.group.rows.iter();
    if !plan.has_stock() {
        return rows.map(|row| row.parts.len()).sum();
    }
    let against = rows.filter(|row| row.is_against_grain);
    let against: usize = against.map(|row| row.parts.len()).sum();
    let left_out = plan.layout.left_out.iter();
    against + left_out.map(|(_, count, _)| count).sum::<usize>()
}

/// As large as fits. Lengths are to one scale, so that an offcut looks like one.
fn picture_size(plan: &Plan, sheet: &Sheet) -> DVec2 {
    let Size { length, width } = sheet.size;
    if plan.group.kind.is_length() {
        let lengths = plan.layout.sheets.iter().map(|own| own.size.length);
        let longest = lengths.max().unwrap_or(length);
        return dvec2(WIDTH * length as f64 / longest as f64, LENGTH_HEIGHT);
    }
    let size = dvec2(length as f64, width as f64);
    size * (WIDTH / size.x).min(TALLEST_SHEET / size.y)
}

fn grain_arrow(paper: &mut Paper<'_>) {
    let words = "Grain runs this way";
    let line = paper.next_line(SMALL_SIZE);
    paper.words(EDGE, line, words, SMALL);
    let start = EDGE + paper.fonts.width(words, SMALL_SIZE) + 8.0;
    let tip = dvec2(start + 44.0, line - 0.35 * SMALL_SIZE);
    paper.line([dvec2(start, tip.y), tip], 1.0, FAINT);
    for side in [-3.0, 3.0] {
        paper.line([tip, tip + dvec2(-4.0, side)], 1.0, FAINT);
    }
    paper.y += 10.0;
}

/// Fills one page after another from the top.
struct Paper<'a> {
    fonts: &'a Fonts,
    done: Vec<Page>,
    page: Page,
    /// How far down the page is full.
    y: f64,
}

impl Paper<'_> {
    /// Goes on to a new page, unless there is nothing on this one yet.
    fn turn_over(&mut self) {
        if !self.page.is_empty() {
            self.done.push(mem::take(&mut self.page));
        }
        self.y = TOP;
    }

    /// Goes on to a new page if there is less than this left. Returns whether it did.
    fn make_room(&mut self, height: f64) -> bool {
        let is_full = self.y + height > BOTTOM && !self.page.is_empty();
        if is_full {
            self.turn_over();
        }
        is_full
    }

    /// Moves down by a line, and returns where it is to stand.
    fn next_line(&mut self, size: f64) -> f64 {
        self.y += size * LEADING;
        self.y - 0.25 * size
    }

    /// Rules off a line of a table.
    fn end_row(&mut self) {
        self.rule(self.y + ROW_GAP / 2.0, 0.5, RULE);
        self.y += ROW_GAP;
    }

    fn rule(&mut self, y: f64, width: f64, color: Color) {
        self.line([dvec2(EDGE, y), dvec2(RIGHT, y)], width, color);
    }

    fn line(&mut self, ends: [DVec2; 2], width: f64, color: Color) {
        self.page.push(Mark::Line { ends, width, color });
    }

    fn rectangle(
        &mut self,
        min: DVec2,
        size: DVec2,
        fill: Option<Color>,
        edge: Option<(f64, Color)>,
    ) {
        self.page.push(Mark::Box {
            min,
            size,
            fill,
            edge,
        });
    }

    fn words(&mut self, x: f64, y: f64, words: &str, style: Style) {
        self.page.push(Mark::Words {
            at: dvec2(x, y),
            words: words.into(),
            style,
            is_upright: false,
        });
    }

    /// Writes something that ends at `x`, and returns where it starts.
    fn right(&mut self, x: f64, y: f64, words: &str, style: Style) -> f64 {
        let x = x - self.fonts.width(words, style.size);
        self.words(x, y, words, style);
        x
    }

    fn height(&self, lines: &[String], style: Style) -> f64 {
        lines.len() as f64 * style.size * LEADING
    }

    /// Writes lines below each other, and returns where the first of them stands.
    fn lines(&mut self, x: f64, lines: &[String], style: Style) -> f64 {
        let first = self.y + style.size * (LEADING - 0.25);
        for own in lines {
            let line = self.next_line(style.size);
            self.words(x, line, own, style);
        }
        first
    }

    /// Writes something over the whole width.
    fn paragraph(&mut self, words: &str, style: Style) {
        let lines = self.wrap(words, style.size, WIDTH);
        self.make_room(self.height(&lines, style));
        self.lines(EDGE, &lines, style);
    }

    fn fits(&self, words: &str, size: f64, width: f64) -> bool {
        self.fonts.width(words, size) <= width
    }

    fn cut_short(&self, words: &str, size: f64, width: f64) -> String {
        if self.fits(words, size, width) {
            return words.into();
        }
        let mut words = words.to_owned();
        while words.pop().is_some() {
            let short = format!("{}…", words.trim_end());
            if self.fits(&short, size, width) {
                return short;
            }
        }
        words
    }

    /// Breaks something up into lines, between words wherever it can.
    fn wrap(&self, words: &str, size: f64, width: f64) -> Vec<String> {
        let mut lines = Vec::new();
        let mut line = String::new();
        for word in words.split_whitespace() {
            let longer = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if self.fits(&longer, size, width) {
                line = longer;
                continue;
            }
            if !line.is_empty() {
                lines.push(mem::take(&mut line));
            }
            for letter in word.chars() {
                line.push(letter);
                if !self.fits(&line, size, width) {
                    line.pop();
                    lines.push(mem::replace(&mut line, letter.into()));
                }
            }
        }
        lines.push(line);
        lines
    }

    /// Writes the first of several ways to say something that has room in the middle of a space, as
    /// large as it can and upwards if need be. Each way is one or more lines, which can be bold.
    /// Returns whether any has.
    fn write_on(
        &mut self,
        min: DVec2,
        space: DVec2,
        ways: &[&[(&str, bool)]],
        color: Color,
    ) -> bool {
        let room = space - dvec2(6.0, 4.0);
        let upright_room = dvec2(space.y, space.x) - dvec2(6.0, 4.0);
        for lines in ways {
            for size in PIECE_SIZES {
                let widths = lines.iter().map(|(own, _)| self.fonts.width(own, size));
                let widths: Vec<_> = widths.collect();
                let widest = widths.iter().copied().fold(0.0, f64::max);
                let all = dvec2(widest, lines.len() as f64 * size * LEADING);
                let is_upright = !all.cmple(room).all();
                if is_upright && !all.cmple(upright_room).all() {
                    continue;
                }
                let middle = min + space / 2.0;
                for (index, ((words, is_bold), width)) in lines.iter().zip(widths).enumerate() {
                    let down = (index as f64 + 1.0) * size * LEADING - 0.3 * size - all.y / 2.0;
                    let at = if is_upright {
                        middle + dvec2(down, width / 2.0)
                    } else {
                        middle + dvec2(-width / 2.0, down)
                    };
                    let style = Style {
                        size,
                        color,
                        is_bold: *is_bold,
                    };
                    self.page.push(Mark::Words {
                        at,
                        words: (*words).into(),
                        style,
                        is_upright,
                    });
                }
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use glam::DVec3;

    use super::super::parts::{Part, Whereabouts};
    use super::super::planner::CutList;
    use super::super::stock::Supply;
    use super::*;
    use crate::kernel::protocol::BodyId;
    use crate::pdf::document;
    use crate::viewport::axes::Axis;
    use crate::viewport::finish::Material;

    type Named<'a> = (&'a str, [f64; 3]);

    /// The pages for parts that are all of oak, with an answer to how each kind is to be cut.
    fn pages_of(parts: &[Named], supply: impl Fn(&mut Supply)) -> Vec<Page> {
        let parts = parts.iter().enumerate();
        let parts = parts.map(|(index, (name, size))| Part {
            at: Whereabouts {
                body: BodyId(index as u32),
                board: None,
            },
            name: (*name).into(),
            size: DVec3::from(*size),
            round_about: None,
            made_of: Some((Material::Oak, Axis::X)),
        });
        let parts: Vec<_> = parts.collect();
        let (wake, woken) = crossbeam_channel::unbounded();
        let mut list = CutList::new(move || wake.send(()).expect("still there"));
        let mut cuts = Cuts::default();
        for _ in 0..2 {
            // What kinds there are is only known after the first time.
            for plan in list.plans() {
                let mut own = cuts.supply_of(plan.group.kind);
                supply(&mut own);
                cuts.change(own);
            }
            list.follow(&[], &cuts, |_| parts.clone());
            while !list.is_up_to_date() {
                let soon = Duration::from_secs(20);
                woken.recv_timeout(soon).expect("an answer");
                list.take();
            }
            list.outdate();
        }
        let handout = Handout {
            name: "Bookcase".into(),
            date: "27 December 2026".into(),
            unit: LengthUnit::Millimetre,
            plans: list.plans().to_vec(),
            cuts,
            scope: Scope::All,
        };
        let pages = handout.pages(&Fonts::new());
        pages.iter().for_each(all_is_on_paper);
        pages
    }

    fn add(supply: &mut Supply, size: [f64; 2], in_stock: u32, trim: f64) {
        supply.add_own();
        let own = supply.own.last_mut().expect("the new one");
        (own.size, own.in_stock, own.trim) = (size.into(), in_stock, trim);
    }

    /// Nothing may reach into the edges, which many printers leave blank.
    fn all_is_on_paper(page: &Page) {
        let fonts = Fonts::new();
        let is_inside = |own: DVec2| {
            let far = PAPER - DVec2::splat(EDGE - 0.5);
            own.cmpge(DVec2::splat(EDGE - 0.5)).all() && own.cmple(far).all()
        };
        for mark in page {
            let ends = match mark {
                Mark::Words {
                    at,
                    words,
                    style,
                    is_upright,
                } => {
                    let along = fonts.width(words, style.size);
                    let way = if *is_upright {
                        DVec2::new(0.0, -along)
                    } else {
                        DVec2::new(along, 0.0)
                    };
                    [*at, *at + way]
                }
                Mark::Box { min, size, .. } => [*min, *min + *size],
                Mark::Line { ends, .. } => *ends,
            };
            assert!(ends.into_iter().all(is_inside), "{mark:?}");
        }
    }

    fn words(page: &Page) -> Vec<&str> {
        let words = page.iter().filter_map(|mark| match mark {
            Mark::Words { words, .. } => Some(words.as_str()),
            _ => None,
        });
        words.collect()
    }

    #[track_caller]
    fn assert_shows(page: &Page, wanted: &[&str]) {
        let shown = words(page);
        for own in wanted {
            assert!(shown.contains(own), "{own}: {shown:?}");
        }
    }

    fn filled(page: &Page, color: Color) -> Vec<[DVec2; 2]> {
        let boxes = page.iter().filter_map(|mark| match mark {
            Mark::Box {
                min,
                size,
                fill: Some(fill),
                ..
            } if *fill == color => Some([*min, *size]),
            _ => None,
        });
        boxes.collect()
    }

    fn count(page: &Page, wanted: &str) -> usize {
        words(page).iter().filter(|own| **own == wanted).count()
    }

    /// Boxes to tick.
    fn ticks(page: &Page) -> usize {
        let is_tick = |mark: &&Mark| matches!(mark, Mark::Box { size, fill: None, .. } if *size == DVec2::splat(TICK));
        page.iter().filter(is_tick).count()
    }

    const BOOKCASE: [Named; 5] = [
        ("Left side", [1800.0, 300.0, 18.0]),
        ("Right side", [1800.0, 300.0, 18.0]),
        ("Shelf", [764.0, 280.0, 18.0]),
        ("Shelf", [764.0, 280.0, 18.0]),
        ("Plinth", [80.0, 764.0, 18.0]),
    ];

    #[test]
    fn the_first_page_is_to_take_to_the_shop() {
        let pages = pages_of(&BOOKCASE, |own| {
            add(own, [2500.0, 1000.0], 0, 10.0);
            add(own, [900.0, 600.0], 1, 0.0);
            add(own, [500.0, 100.0], 1, 0.0);
        });
        assert_eq!(pages.len(), 3);
        assert_shows(
            &pages[0],
            &[
                "Bookcase",
                "27 December 2026",
                "Materials",
                "1 × Oak, 18 mm thick, 2500 × 1000 mm",
                "1 × Oak, 18 mm thick, 900 × 600 mm",
                "Parts (5)",
                "Left side, Right side",
                "1800 × 300 × 18",
                "764 × 280 × 18",
                "764 × 80 × 18",
                "Saw blade 3 mm · sizes in mm",
                "Page 1 of 3",
            ],
        );
        let shown = words(&pages[0]).join("\n");
        assert!(!shown.contains(" 500 × 100 mm"), "it is of no use: {shown}");
        assert!(!shown.contains("not cut"), "{shown}");
    }

    #[test]
    fn what_is_still_to_be_sorted_out_is_never_left_unsaid() {
        let pages = pages_of(&BOOKCASE, |_| ());
        assert_eq!(pages.len(), 1);
        let warning = "5 parts are not cut from anything yet, so there may be more to buy.";
        assert_shows(
            &pages[0],
            &["Oak, 18 mm thick: no sizes added yet", warning],
        );

        let pages = pages_of(&BOOKCASE, |own| add(own, [1000.0, 1000.0], 0, 0.0));
        let warning = "2 parts are not cut from anything yet, so there may be more to buy.";
        assert_shows(&pages[0], &["Longer than any of these sheets", warning]);
    }

    #[test]
    fn every_sheet_that_is_used_has_a_page_with_what_to_cut_from_it() {
        let pages = pages_of(&BOOKCASE, |own| {
            add(own, [2500.0, 1000.0], 0, 10.0);
            own.own[0].number = 3;
        });
        assert_eq!(pages.len(), 2, "blank ones are not for the workshop");
        let page = &pages[1];
        assert_shows(
            page,
            &[
                "Sheet 1: Oak, 18 mm thick, 2500 × 1000 mm",
                "63% used",
                "To buy · trim 10 mm off every edge first",
                "Grain runs this way",
                "Cut from this sheet",
                "Left side",
                "Page 2 of 2",
            ],
        );
        assert_eq!(count(page, "Shelf"), 4, "on the sheet and in the list");
        assert_eq!(ticks(page), 5);
        // As wide as the page, with the first piece in from the corner by what is trimmed off.
        let [corner, size] = filled(page, SHEET_FILL)[0];
        assert!((size.x - (PAPER.x - 2.0 * EDGE)).abs() < 1e-6);
        assert!((size.y / size.x - 0.4).abs() < 1e-6);
        let pieces = filled(page, PIECE_FILL);
        assert_eq!(pieces.len(), 5);
        let least = pieces.iter().map(|own| own[0]).reduce(DVec2::min);
        let trimmed = least.expect("a piece") - corner;
        assert!(trimmed.abs_diff_eq(DVec2::splat(10.0 / 2500.0 * size.x), 1e-6));
    }

    #[test]
    fn a_sheet_that_is_long_across_the_grain_still_leaves_room_for_its_list() {
        let pages = pages_of(&[("Panel", [500.0, 2000.0, 18.0])], |own| {
            add(own, [600.0, 2400.0], 1, 0.0);
        });
        assert_eq!(pages.len(), 2);
        assert_shows(
            &pages[1],
            &["In stock", "Cut from this sheet", "2000 × 500"],
        );
        let [_, size] = filled(&pages[1], SHEET_FILL)[0];
        assert!(size.y <= TALLEST_SHEET && (size.y / size.x - 4.0).abs() < 1e-6);
    }

    #[test]
    fn a_part_too_small_for_its_name_has_a_number_that_is_in_the_list() {
        let parts = [
            ("Back panel", [1500.0, 1000.0, 18.0]),
            ("Bracket for the lamp", [20.0, 20.0, 18.0]),
        ];
        let pages = pages_of(&parts, |own| add(own, [2500.0, 1000.0], 0, 0.0));
        assert_shows(&pages[1], &["2", "2. Bracket for the lamp", "Back panel"]);
    }

    #[test]
    fn lengths_share_pages_and_those_cut_alike_share_a_drawing() {
        let mut parts = vec![("Leg", [800.0, 60.0, 40.0]); 5];
        parts.push(("Rail", [1200.0, 90.0, 20.0]));
        let pages = pages_of(&parts, |own| add(own, [1700.0, 0.0], 0, 5.0));
        assert_eq!(pages.len(), 2);
        assert_shows(
            &pages[0],
            &["3 × Oak, 40 × 60 mm, 1700 mm long", "800 × 60 × 40"],
        );
        let page = &pages[1];
        assert_shows(
            page,
            &[
                "Lengths 1 and 2: Oak, 40 × 60 mm, 1700 mm long",
                "To buy · trim 5 mm off both ends first · cut both the same",
                "Length 3: Oak, 40 × 60 mm, 1700 mm long",
                "Length 1: Oak, 20 × 90 mm, 1700 mm long",
            ],
        );
        assert_eq!(filled(page, SHEET_FILL).len(), 3);
        assert_eq!(filled(page, PIECE_FILL).len(), 4);
        assert_eq!(ticks(page), 6);
    }

    #[test]
    fn long_lists_go_on_on_the_next_page() {
        let names: Vec<_> = (1..=90).map(|index| format!("Slat {index}")).collect();
        let parts = names.iter().enumerate().map(|(index, name)| {
            let size = [300.0 + index as f64, 200.0, 18.0];
            (name.as_str(), size)
        });
        let parts: Vec<_> = parts.collect();
        let pages = pages_of(&parts, |own| add(own, [9000.0, 1500.0], 0, 0.0));
        assert_shows(&pages[1], &["Parts (90), continued", "How many"]);
        let ticked: usize = pages.iter().map(ticks).sum();
        assert_eq!(ticked, 90);
        let last = pages.last().expect("a page");
        let which = format!("Page {0} of {0}", pages.len());
        assert_shows(last, &["Cut from this sheet, continued", which.as_str()]);
        assert!(!document("", &pages, &Fonts::new()).is_empty());
    }

    #[test]
    fn long_names_are_broken_up() {
        let long = "The second shelf from the top, right behind the door ".repeat(6);
        let endless = "x".repeat(200);
        let parts = [
            (long.as_str(), [1500.0, 1000.0, 18.0]),
            (endless.as_str(), [1400.0, 1000.0, 18.0]),
        ];
        let pages = pages_of(&parts, |own| add(own, [2500.0, 1000.0], 0, 0.0));
        let shown = words(&pages[0]);
        let shown: String = shown
            .iter()
            .filter(|own| own.starts_with("xx"))
            .copied()
            .collect();
        assert_eq!(shown, endless);
    }
}
