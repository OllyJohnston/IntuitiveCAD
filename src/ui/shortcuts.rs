//! A page with every key and what the mouse does, in front of everything else.

use egui::{
    Align, Button, Color32, Context, Frame, Grid, Id, Key, Layout, Modal, Modifiers, RichText,
    ScrollArea, Ui, Vec2,
};

use super::{EDGE, SHADOW, notices, toolbar, went_down};

const KEY: Key = Key::F1;
const COLUMN: f32 = 350.0;
const COLUMN_GAP: f32 = 28.0;
/// Room for the longest combination of keys.
const KEYS_WIDTH: f32 = 112.0;
/// What the page takes up of the height of the window besides the lists.
const OTHER_ROOM: f32 = 110.0;
const PADDING: i8 = 20;
const FILL: Color32 = Color32::from_rgb(20, 21, 25);
const KEY_COLOR: Color32 = Color32::from_rgb(235, 237, 242);

type Rows = Vec<(String, &'static str)>;

fn id() -> Id {
    Id::unique("keyboard shortcuts")
}

pub fn is_open(ctx: &Context) -> bool {
    ctx.data(|data| data.get_temp(id()).unwrap_or(false))
}

pub fn open(ctx: &Context) {
    set_open(ctx, true);
}

fn set_open(ctx: &Context, is_open: bool) {
    ctx.data_mut(|data| data.insert_temp(id(), is_open));
}

/// Shows the page while it is open, and opens or closes it with the key for that.
pub fn show(ctx: &Context) {
    if notices::is_open(ctx) {
        return;
    }
    if went_down(ctx, KEY, Modifiers::is_none) {
        set_open(ctx, !is_open(ctx));
    }
    if !is_open(ctx) {
        return;
    }
    let frame = Frame::new()
        .fill(FILL)
        .stroke(EDGE)
        .shadow(SHADOW)
        .corner_radius(8)
        .inner_margin(PADDING);
    let page = Modal::new(id()).frame(frame).show(ctx, |ui| {
        let is_done = title(ui);
        ui.add_space(8.0);
        let height = ctx.content_rect().height() - OTHER_ROOM;
        // Otherwise it would scroll long before there is no more room.
        let lists = ScrollArea::vertical().min_scrolled_height(height);
        lists.max_height(height).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                for (index, column) in columns().iter().enumerate() {
                    if index > 0 {
                        ui.add_space(COLUMN_GAP - ui.spacing().item_spacing.x);
                    }
                    ui.vertical(|ui| {
                        ui.set_width(COLUMN);
                        for (name, rows) in column {
                            group(ui, name, rows);
                        }
                    });
                }
            });
        });
        is_done
    });
    if page.inner || page.should_close() {
        set_open(ctx, false);
    }
}

/// Returns whether the page is to be closed.
fn title(ui: &mut Ui) -> bool {
    let size = Vec2::new(2.0 * COLUMN + COLUMN_GAP, 24.0);
    let layout = Layout::left_to_right(Align::Center);
    let row = ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.label(RichText::new("Keyboard shortcuts").strong().size(16.0));
        let to_the_right = Layout::right_to_left(Align::Center);
        let close = |ui: &mut Ui| ui.add(Button::new("Close").shortcut_text("Esc")).clicked();
        ui.with_layout(to_the_right, close).inner
    });
    row.inner
}

fn group(ui: &mut Ui, name: &str, rows: &Rows) {
    ui.label(RichText::new(name).strong());
    let grid = Grid::new(name)
        .min_col_width(KEYS_WIDTH)
        .spacing([10.0, 4.0]);
    grid.show(ui, |ui| {
        for (keys, purpose) in rows {
            ui.label(RichText::new(keys).color(KEY_COLOR));
            ui.label(*purpose);
            ui.end_row();
        }
    });
    ui.add_space(10.0);
}

fn columns() -> [Vec<(&'static str, Rows)>; 2] {
    let fixed = |rows: &[(&str, &'static str)]| {
        let rows = rows
            .iter()
            .map(|&(keys, purpose)| (keys.to_owned(), purpose));
        rows.collect::<Rows>()
    };
    let tools = toolbar::KEYS.map(|(key, name)| (key.name().to_owned(), name));
    let project = fixed(&[
        ("Ctrl+N", "New project"),
        ("Ctrl+O", "Open a project"),
        ("Ctrl+S", "Save"),
        ("Ctrl+Shift+S", "Save as another file"),
        (KEY.name(), "This page"),
    ]);
    let objects = fixed(&[
        ("F2", "Rename the selected object"),
        ("Ctrl+D", "Duplicate it"),
        ("Delete", "Delete it"),
        ("Ctrl+Z", "Undo"),
        ("Ctrl+Y", "Redo"),
        ("Enter", "Finish what you are doing"),
        ("Esc", "Stop, or clear the selection"),
        ("Tab", "Go to the next box or button"),
        ("Backspace", "Take back the last corner of an outline"),
    ]);
    let view = fixed(&[
        ("W  A  S  D", "Move ahead, left, back and right"),
        ("E  Q", "Move up and down"),
        ("Shift", "Move faster, with any of those"),
        ("1  2", "Look from the top, the bottom"),
        ("3  4", "Look from the front, the back"),
        ("5  6", "Look from the left, the right"),
    ]);
    let mouse = fixed(&[
        ("Left drag", "Turn round what is under the pointer"),
        ("Shift + left drag", "Slide the view"),
        ("Right drag", "Look around"),
        ("Wheel", "Zoom in and out"),
        ("Right click", "Menu for an object"),
        ("Ctrl + click", "Select one more object"),
        ("Alt", "Hold to drag without snapping"),
    ]);
    [
        vec![("Project", project), ("Objects", objects), ("Mouse", mouse)],
        vec![("Tools", tools.into()), ("View", view)],
    ]
}

#[cfg(test)]
mod tests {
    use egui::{Event, MouseWheelSource, MouseWheelUnit, Pos2, Rect, TouchPhase, vec2};

    use super::*;
    use crate::ui::test_support::Screen;
    use crate::ui::{SMALLEST_WINDOW, is_pressed, owns_keyboard};

    #[test]
    fn a_key_opens_the_page_and_closes_it_again() {
        for close in [KEY, Key::Escape] {
            let mut screen = Screen::new(vec2(1280.0, 800.0));
            let mut others = 0;
            let mut ui = |ctx: &Context| {
                show(ctx);
                others += usize::from(
                    [Key::B, Key::Escape]
                        .iter()
                        .any(|&key| is_pressed(ctx, key)),
                );
            };
            screen.press(KEY, &mut ui);
            screen.settle(&mut ui);
            assert!(screen.shows("Keyboard shortcuts") && owns_keyboard(&screen.ctx));
            screen.press(Key::B, &mut ui);
            screen.press(close, &mut ui);
            screen.settle(&mut ui);
            assert!(!screen.shows("Keyboard shortcuts") && !owns_keyboard(&screen.ctx));
            assert_eq!(others, 0, "nothing behind it heard of any of that");
        }
    }

    #[test]
    fn all_of_it_is_there_and_it_fits_in_every_window() {
        for size in [SMALLEST_WINDOW, vec2(1280.0, 800.0)] {
            let mut screen = Screen::new(size);
            let mut ui = |ctx: &Context| show(ctx);
            open(&screen.ctx);
            screen.settle(&mut ui);
            let window = Rect::from_min_size(Pos2::ZERO, size);
            assert!(window.contains_rect(screen.space_of("Close", 0)));
            let left = screen.space_of("Save as another file", 0);
            let second = screen.space_of("Tools", 0).left();
            assert!(left.right() < second);
            // A line wider than its column would push the page out past the button at its edge.
            let apart = second - screen.space_of("Project", 0).left();
            assert!((apart - COLUMN - COLUMN_GAP).abs() <= 1.0, "{apart}");
            if size == SMALLEST_WINDOW {
                let first = screen.space_of("Ctrl+N", 0).center();
                screen.hover(first, &mut ui);
                let wheel = Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0.0, -900.0),
                    phase: TouchPhase::Move,
                    source: MouseWheelSource::Wheel,
                    modifiers: Modifiers::NONE,
                };
                screen.frame(vec![wheel], &mut ui);
                screen.hover(first, &mut ui);
            } else {
                for (key, name) in toolbar::KEYS {
                    assert!(screen.shows(key.name()) && screen.shows(name), "{name}");
                }
            }
            let last = screen.space_of("Hold to drag without snapping", 0);
            assert!(window.contains_rect(last), "{last:?}");
            screen.click("Close", 0, &mut ui);
            assert!(!is_open(&screen.ctx));
        }
    }
}
