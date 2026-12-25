//! The list above the Open button: the latest projects, or any other file.

use std::path::PathBuf;

use egui::text::LayoutJob;
use egui::{Button, FontId, ScrollArea, TextFormat, TextStyle, TextWrapMode, Ui};

use super::icons::Icon;
use super::toolbar::{icon_space, paint_row_icon};
use crate::recent::Entry;

pub const WIDTH: f32 = 262.0;
/// What the toolbar and all of the list but the projects take up of the height of the window.
const OTHER_ROOM: f32 = 150.0;
const FOLDER_SIZE: f32 = 11.0;
const CUT: char = '…';

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Chosen {
    /// To look for a file.
    Browse,
    Project(PathBuf),
    /// To empty the list.
    Clear,
}

pub fn rows(ui: &mut Ui, recent: &[Entry]) -> Option<Chosen> {
    let mut chosen = None;
    let browse = Button::new((icon_space(), "Browse…")).shortcut_text("Ctrl+O");
    let browse = ui.add(browse);
    paint_row_icon(ui, &browse, Icon::Folder);
    if browse.clicked() {
        chosen = Some(Chosen::Browse);
    }
    ui.separator();
    let height = ui.ctx().content_rect().height() - OTHER_ROOM;
    ScrollArea::vertical().max_height(height).show(ui, |ui| {
        for entry in recent {
            let words = described(ui, entry);
            let row = ui.add(Button::new(words).wrap_mode(TextWrapMode::Extend));
            if row.gained_focus() {
                row.scroll_to_me(None);
            }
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
