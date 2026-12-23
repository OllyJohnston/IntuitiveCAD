//! Toolbar along the bottom, for the tools and switches used while working.

use egui::{Align2, Event, Key, Modifiers, Rect, Vec2};

use super::{BACKDROP, MARGIN, owns_keyboard};

const SIZES_KEY: Key = Key::M;
/// Between one switch and the next, in points.
const GROUP_GAP: f32 = 12.0;

pub fn toolbar_id() -> egui::Id {
    egui::Id::unique("toolbar")
}

/// Draws the toolbar, applies any changes made with it, and returns the space it takes up.
pub fn show(ctx: &egui::Context, floor_locked: &mut bool, show_sizes: &mut bool) -> Rect {
    if is_pressed(ctx, SIZES_KEY) {
        *show_sizes = !*show_sizes;
    }
    egui::Area::new(toolbar_id())
        .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -MARGIN))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(BACKDROP)
                .corner_radius(8)
                .inner_margin(10)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.checkbox(floor_locked, "Stay above floor (G)");
                        ui.add_space(GROUP_GAP);
                        ui.checkbox(show_sizes, "Show sizes (M)");
                    });
                });
        })
        .response
        .rect
}

/// Whether a key went down an odd number of times, not counting repeats from holding it, key
/// combinations or typing.
fn is_pressed(ctx: &egui::Context, wanted: Key) -> bool {
    let is_press = |event: &&Event| {
        matches!(
            event,
            Event::Key { key, pressed: true, repeat: false, modifiers: Modifiers::NONE, .. }
                if *key == wanted
        )
    };
    let presses = ctx.input(|input| input.events.iter().filter(is_press).count());
    presses % 2 == 1 && !owns_keyboard(ctx)
}

#[cfg(test)]
mod tests {
    use egui::RawInput;

    use super::*;

    /// A key going down or coming up. egui works out for itself which presses are repeats.
    fn event(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        }
    }

    fn press(key: Key, modifiers: Modifiers) -> Event {
        event(key, true, modifiers)
    }

    /// Whether sizes are shown after some key presses, starting from when they are.
    fn shown_after(events: Vec<Event>, while_typing: bool) -> bool {
        let ctx = egui::Context::default();
        let (mut show_sizes, mut text) = (true, String::new());
        for events in [vec![], vec![], events] {
            let input = RawInput {
                events,
                ..Default::default()
            };
            let mut output = ctx.run_pass(input, |ctx| {
                show(ctx, &mut false, &mut show_sizes);
                if while_typing {
                    egui::Window::new("Rename").show(ctx, |ui| {
                        ui.text_edit_singleline(&mut text).request_focus();
                    });
                }
            });
            output.textures_delta.clear();
        }
        show_sizes
    }

    #[test]
    fn m_switches_sizes_once_for_each_press() {
        let press = press(Key::M, Modifiers::NONE);
        let release = event(Key::M, false, Modifiers::NONE);
        let held = vec![press.clone(), press.clone(), press.clone()];
        let twice = vec![press.clone(), release, press.clone()];
        assert!(!shown_after(vec![press], false));
        assert!(!shown_after(held, false));
        assert!(shown_after(twice, false));
    }

    #[test]
    fn other_uses_of_the_keyboard_leave_sizes_alone() {
        assert!(shown_after(vec![], false));
        assert!(shown_after(vec![press(Key::M, Modifiers::CTRL)], false));
        assert!(shown_after(vec![press(Key::G, Modifiers::NONE)], false));
        assert!(shown_after(vec![press(Key::M, Modifiers::NONE)], true));
    }
}
