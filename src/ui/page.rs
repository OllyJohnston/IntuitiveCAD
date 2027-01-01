//! Pages in front of everything else, each with a title and a button to close it.

use egui::{Align, Button, Color32, Context, Frame, Id, Layout, Modal, RichText, Ui, Vec2};

use super::{EDGE, SHADOW};

const PADDING: i8 = 20;
const FILL: Color32 = Color32::from_rgb(20, 21, 25);

pub struct Page {
    pub title: &'static str,
    pub width: f32,
}

impl Page {
    fn id(&self) -> Id {
        Id::unique(self.title)
    }

    pub fn is_open(&self, ctx: &Context) -> bool {
        ctx.data(|data| data.get_temp(self.id()).unwrap_or(false))
    }

    pub fn set_open(&self, ctx: &Context, is_open: bool) {
        ctx.data_mut(|data| data.insert_temp(self.id(), is_open));
    }

    /// Shows the page while it is open, and closes it with its button, Escape or a click beside it.
    pub fn show<T>(&self, ctx: &Context, content: impl FnOnce(&mut Ui) -> T) -> Option<T> {
        if !self.is_open(ctx) {
            return None;
        }
        let frame = Frame::new()
            .fill(FILL)
            .stroke(EDGE)
            .shadow(SHADOW)
            .corner_radius(8)
            .inner_margin(PADDING);
        let page = Modal::new(self.id()).frame(frame).show(ctx, |ui| {
            let is_done = self.title_row(ui);
            ui.add_space(8.0);
            (is_done, content(ui))
        });
        if page.inner.0 || page.should_close() {
            self.set_open(ctx, false);
        }
        Some(page.inner.1)
    }

    /// Returns whether the page is to be closed.
    fn title_row(&self, ui: &mut Ui) -> bool {
        let size = Vec2::new(self.width, 24.0);
        let layout = Layout::left_to_right(Align::Center);
        let row = ui.allocate_ui_with_layout(size, layout, |ui| {
            ui.label(RichText::new(self.title).strong().size(16.0));
            let to_the_right = Layout::right_to_left(Align::Center);
            let close = |ui: &mut Ui| ui.add(Button::new("Close").shortcut_text("Esc")).clicked();
            ui.with_layout(to_the_right, close).inner
        });
        row.inner
    }
}
