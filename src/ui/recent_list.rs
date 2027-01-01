//! The lists beside the project menu: the latest projects, and the examples.

use std::path::PathBuf;

use egui::text::LayoutJob;
use egui::{Button, FontId, Response, ScrollArea, TextFormat, TextStyle, TextWrapMode, Ui};

use crate::recent::Entry;

pub const WIDTH: f32 = 262.0;
/// What the project button and all of the list but the projects take up of the height of the window.
const OTHER_ROOM: f32 = 150.0;
const FOLDER_SIZE: f32 = 11.0;
const CUT: char = '…';

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Chosen {
    Project(PathBuf),
    /// To empty the list.
    Clear,
}

pub fn rows(ui: &mut Ui, recent: &[Entry]) -> Option<Chosen> {
    let mut chosen = None;
    scrolled(ui, |ui| {
        for entry in recent {
            let words = described(ui, entry);
            let row = row(ui, Button::new(words));
            if row.on_hover_text(entry.path.to_string_lossy()).clicked() {
                chosen = Some(Chosen::Project(entry.path.clone()));
            }
        }
    });
    ui.separator();
    if ui.button("Clear this list").clicked() {
        chosen = Some(Chosen::Clear);
    }
    if chosen.is_some() {
        // The list closes by itself for the mouse, but not for the keyboard.
        ui.close();
    }
    chosen
}

/// The same list of things that come with the app, which are always there.
pub fn fixed_rows(ui: &mut Ui, names: impl Iterator<Item = &'static str>) -> Option<&'static str> {
    let mut chosen = None;
    scrolled(ui, |ui| {
        for name in names {
            if row(ui, Button::new(name)).clicked() {
                chosen = Some(name);
                ui.close();
            }
        }
    });
    chosen
}

/// As much of a list as there is room for, and the rest by scrolling.
fn scrolled(ui: &mut Ui, rows: impl FnOnce(&mut Ui)) {
    let height = ui.ctx().content_rect().height() - OTHER_ROOM;
    // Otherwise it would scroll long before there is no more room.
    let list = ScrollArea::vertical().min_scrolled_height(height);
    list.max_height(height).show(ui, rows);
}

/// One that comes into sight when the keys get to it.
fn row(ui: &mut Ui, button: Button<'_>) -> Response {
    let row = ui.add(button.wrap_mode(TextWrapMode::Extend));
    if row.gained_focus() {
        row.scroll_to_me(None);
    }
    row
}

/// The name of a project, and beneath that its folder, each on a line of its own.
fn described(ui: &Ui, entry: &Entry) -> LayoutJob {
    let room = ui.available_width() - 2.0 * ui.spacing().button_padding.x;
    let visuals = ui.visuals();
    let mut job = LayoutJob::default();
    ui.ctx().fonts_mut(|fonts| {
        let font = TextStyle::Button.resolve(ui.style());
        let name = start_of(&entry.name, room, |part| fonts.glyph_width(&font, part));
        let style = TextFormat::simple(font, visuals.widgets.inactive.text_color());
        job.append(&format!("{name}\n"), 0.0, style);
        let font = FontId::proportional(FOLDER_SIZE);
        let folder = end_of(&entry.folder, room, |part| fonts.glyph_width(&font, part));
        let style = TextFormat::simple(font, visuals.text_color());
        job.append(&folder, 0.0, style);
    });
    job
}

/// As much of the start of some text as there is room for.
fn start_of(text: &str, room: f32, width_of: impl FnMut(char) -> f32) -> String {
    match fitting(text.chars(), room, width_of) {
        None => text.into(),
        Some(count) => text.chars().take(count).chain([CUT]).collect(),
    }
}

/// As much of the end of some text as there is room for, which tells folders apart best.
fn end_of(text: &str, room: f32, width_of: impl FnMut(char) -> f32) -> String {
    match fitting(text.chars().rev(), room, width_of) {
        None => text.into(),
        Some(count) => {
            let cut = text.chars().count() - count;
            [CUT].into_iter().chain(text.chars().skip(cut)).collect()
        }
    }
}

/// How many of the parts fit along with the mark for what is cut off, unless they all do.
fn fitting(
    parts: impl Iterator<Item = char>,
    room: f32,
    mut width_of: impl FnMut(char) -> f32,
) -> Option<usize> {
    let with_mark = room - width_of(CUT);
    let (mut width, mut count) = (0.0, 0);
    for part in parts {
        width += width_of(part);
        if width > room {
            return Some(count);
        }
        count += usize::from(width <= with_mark);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_folders_keep_their_end() {
        for (text, room, expected) in [
            ("Documents", 9.0, "Documents"),
            ("Documents", 8.0, "…cuments"),
            ("", 0.0, ""),
            ("Work", 1.0, "…"),
        ] {
            assert_eq!(end_of(text, room, |_| 1.0), expected);
        }
        assert_eq!(start_of("Documents", 8.0, |_| 1.0), "Documen…");
    }
}
