//! Immediate-mode panels drawn over the viewport.

pub mod compass;
pub mod floor_tags;
pub mod painter;
pub mod view_panel;

/// Whether a press or scroll at `position`, in points, belongs to a panel rather than the viewport.
///
/// egui's own answer describes the last frame it drew, which a quick flick and click can outrun.
pub fn owns_pointer(ctx: &egui::Context, position: egui::Pos2) -> bool {
    let over_panel = ctx
        .layer_id_at(position)
        .is_some_and(|layer| layer.order != egui::Order::Background);
    over_panel || ctx.egui_is_using_pointer()
}

/// Whether key presses belong to a panel rather than the viewport.
///
/// Only typing counts: a focused checkbox must not silence the viewport's keys.
pub fn owns_keyboard(ctx: &egui::Context) -> bool {
    ctx.text_edit_focused()
}

#[cfg(test)]
mod tests {
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};

    use super::view_panel::{FloorView, ViewPanel};
    use super::*;

    const ON_PANEL: Pos2 = Pos2::new(60.0, 40.0);
    const ON_VIEWPORT: Pos2 = Pos2::new(600.0, 400.0);

    fn show_panel(ctx: &egui::Context) {
        ViewPanel::default().show(ctx, None, FloorView::default());
    }

    /// A context whose last drawn frame saw the pointer at `seen`, perhaps with a button down.
    fn context(seen: Pos2, pressed: bool) -> egui::Context {
        let ctx = egui::Context::default();
        let button = Event::PointerButton {
            pos: seen,
            button: PointerButton::Secondary,
            pressed: true,
            modifiers: Modifiers::NONE,
        };
        // A new window only becomes interactive once it has been laid out.
        for events in [vec![], vec![Event::PointerMoved(seen)]] {
            let events = events
                .into_iter()
                .chain(pressed.then(|| button.clone()))
                .collect();
            let input = RawInput {
                events,
                ..Default::default()
            };
            ctx.run_pass(input, show_panel).textures_delta.clear();
        }
        ctx
    }

    #[test]
    fn panel_owns_the_pointer_only_while_it_is_over_the_panel() {
        assert!(owns_pointer(&context(ON_PANEL, false), ON_PANEL));
        assert!(!owns_pointer(&context(ON_VIEWPORT, false), ON_VIEWPORT));
    }

    #[test]
    fn a_pointer_that_moved_since_the_last_frame_is_judged_where_it_is_now() {
        assert!(owns_pointer(&context(ON_VIEWPORT, false), ON_PANEL));
        assert!(!owns_pointer(&context(ON_PANEL, false), ON_VIEWPORT));
    }

    #[test]
    fn a_second_button_on_the_panel_still_belongs_to_it() {
        assert!(owns_pointer(&context(ON_PANEL, true), ON_PANEL));
    }

    fn run(ctx: &egui::Context, events: Vec<Event>, mut ui: impl FnMut(&egui::Context)) {
        let input = RawInput {
            events,
            ..Default::default()
        };
        ctx.run_pass(input, |ctx| ui(ctx)).textures_delta.clear();
    }

    fn click(pressed: bool) -> Event {
        Event::PointerButton {
            pos: ON_CHECKBOX,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    const ON_CHECKBOX: Pos2 = Pos2::new(60.0, 56.0);

    #[test]
    fn using_the_checkbox_leaves_view_keys_with_the_viewport() {
        let ctx = egui::Context::default();
        let mut floor = FloorView::default();
        for events in [
            vec![],
            vec![Event::PointerMoved(ON_CHECKBOX)],
            vec![click(true)],
            vec![click(false)],
            vec![],
        ] {
            run(&ctx, events, |ctx| {
                floor.locked = ViewPanel::default().show(ctx, None, floor);
            });
        }
        assert!(floor.locked, "the click missed the checkbox");
        assert!(!owns_keyboard(&ctx));
    }

    #[test]
    fn tabbing_to_the_checkbox_leaves_view_keys_with_the_viewport() {
        let ctx = egui::Context::default();
        let tab = Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        for events in [vec![], vec![tab], vec![]] {
            run(&ctx, events, show_panel);
        }
        assert!(ctx.memory(|memory| memory.focused()).is_some());
        assert!(!owns_keyboard(&ctx));
    }

    #[test]
    fn typing_in_a_text_field_keeps_keys_from_the_viewport() {
        let ctx = egui::Context::default();
        let mut text = String::new();
        for _ in 0..2 {
            run(&ctx, vec![], |ctx| {
                egui::Window::new("Rename").show(ctx, |ui| {
                    ui.text_edit_singleline(&mut text).request_focus();
                });
            });
        }
        assert!(owns_keyboard(&ctx));
    }
}
