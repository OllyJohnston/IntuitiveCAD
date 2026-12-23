//! Decides when the next frame is due, so an idle window costs no CPU or GPU time.

use std::time::Duration;

use winit::event::WindowEvent;

/// What the event loop should do once a frame has been handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextRedraw {
    Immediately,
    After(Duration),
    OnInput,
}

impl NextRedraw {
    /// `ui_delay` is how long egui is happy to wait; `Duration::MAX` means it is idle.
    pub fn plan(continuous: bool, ui_delay: Duration) -> Self {
        if continuous || ui_delay.is_zero() {
            Self::Immediately
        } else if ui_delay == Duration::MAX {
            Self::OnInput
        } else {
            Self::After(ui_delay)
        }
    }
}

/// Whether `event` calls for a new frame, given egui's own opinion of it.
pub fn event_needs_redraw(event: &WindowEvent, egui_wants_repaint: bool) -> bool {
    // egui asks to repaint after every event, even the redraw itself, which would never settle.
    egui_wants_repaint && !matches!(event, WindowEvent::RedrawRequested)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_ui_waits_for_input() {
        assert_eq!(NextRedraw::plan(false, Duration::MAX), NextRedraw::OnInput);
    }

    #[test]
    fn ui_animation_redraws_when_it_asks_to() {
        let delay = Duration::from_millis(250);
        assert_eq!(NextRedraw::plan(false, delay), NextRedraw::After(delay));
        assert_eq!(
            NextRedraw::plan(false, Duration::ZERO),
            NextRedraw::Immediately
        );
    }

    #[test]
    fn continuous_mode_never_waits() {
        assert_eq!(
            NextRedraw::plan(true, Duration::MAX),
            NextRedraw::Immediately
        );
    }

    #[test]
    fn drawing_a_frame_does_not_request_another() {
        assert!(!event_needs_redraw(&WindowEvent::RedrawRequested, true));
    }

    #[test]
    fn input_redraws_only_when_egui_reacts_to_it() {
        let event = WindowEvent::Focused(true);
        assert!(event_needs_redraw(&event, true));
        assert!(!event_needs_redraw(&event, false));
    }
}
