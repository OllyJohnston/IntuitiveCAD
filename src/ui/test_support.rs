//! Works panels in tests by finding the words on them.

use egui::{Context, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, Vec2};

pub struct Screen {
    pub ctx: Context,
    pub size: Vec2,
    /// Everything written on the last frame, and where.
    pub words: Vec<(String, Rect)>,
    /// Everything else drawn on the last frame.
    pub shapes: Vec<Shape>,
}

impl Screen {
    pub fn new(size: Vec2) -> Self {
        Self {
            ctx: Context::default(),
            size,
            words: Vec::new(),
            shapes: Vec::new(),
        }
    }

    pub fn frame(&mut self, events: Vec<Event>, ui: &mut dyn FnMut(&Context)) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            events,
            ..Default::default()
        };
        let mut output = self.ctx.run_pass(input, |ctx| ui(ctx));
        output.textures_delta.clear();
        self.words.clear();
        self.shapes.clear();
        for clipped in output.shapes {
            match clipped.shape {
                Shape::Text(text) => {
                    let words = text.galley.text().to_owned();
                    self.words.push((words, text.visual_bounding_rect()));
                }
                shape => self.shapes.push(shape),
            }
        }
    }

    /// Long enough for new panels and lists to be laid out.
    pub fn settle(&mut self, ui: &mut dyn FnMut(&Context)) {
        for _ in 0..3 {
            self.frame(vec![], ui);
        }
    }

    pub fn area(&self, id: egui::Id) -> Rect {
        self.ctx
            .memory(|memory| memory.area_rect(id))
            .expect("shown")
    }

    /// Where some words are, and the smallest box drawn around them.
    pub fn box_around(&self, words: &str) -> (Rect, Rect) {
        let found = self.words.iter().find(|(shown, _)| shown == words);
        let (_, text) = found.unwrap_or_else(|| panic!("no {words:?} in {:?}", self.words));
        self.box_at(*text)
    }

    /// The same for the last such words to be drawn.
    pub fn box_around_last(&self, words: &str) -> (Rect, Rect) {
        let found = self.words.iter().rfind(|(shown, _)| shown == words);
        let (_, text) = found.unwrap_or_else(|| panic!("no {words:?} in {:?}", self.words));
        self.box_at(*text)
    }

    fn box_at(&self, text: Rect) -> (Rect, Rect) {
        let boxes = self.shapes.iter().filter_map(|shape| match shape {
            Shape::Rect(shape) if shape.rect.contains(text.center()) => Some(shape.rect),
            _ => None,
        });
        let smallest = boxes.min_by(|a, b| a.area().total_cmp(&b.area()));
        (text, smallest.expect("a box around the words"))
    }

    /// Where a widget with an id of its own is.
    pub fn widget(&self, id: egui::Id) -> Rect {
        self.ctx.read_response(id).expect("shown").rect
    }

    pub fn shows(&self, words: &str) -> bool {
        self.words.iter().any(|(shown, _)| shown == words)
    }

    /// The middle of some words, counting from the top if they appear more than once.
    pub fn find(&self, words: &str, index: usize) -> Pos2 {
        self.space_of(words, index).center()
    }

    /// The space that some words take up, counting from the top if they appear more than once.
    pub fn space_of(&self, words: &str, index: usize) -> Rect {
        let mut found: Vec<_> = self
            .words
            .iter()
            .filter(|(shown, _)| shown == words)
            .map(|(_, rect)| *rect)
            .collect();
        found.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
        *found
            .get(index)
            .unwrap_or_else(|| panic!("no {words:?} in {:?}", self.words))
    }

    pub fn click_at(&mut self, at: Pos2, ui: &mut dyn FnMut(&Context)) {
        self.frame(vec![Event::PointerMoved(at)], ui);
        for pressed in [true, false] {
            self.frame(vec![button(at, pressed)], ui);
        }
        self.settle(ui);
    }

    pub fn right_click_at(&mut self, at: Pos2, ui: &mut dyn FnMut(&Context)) {
        self.frame(vec![Event::PointerMoved(at)], ui);
        for pressed in [true, false] {
            let press = Event::PointerButton {
                pos: at,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![press], ui);
        }
        self.settle(ui);
    }

    pub fn click(&mut self, words: &str, index: usize, ui: &mut dyn FnMut(&Context)) {
        self.click_at(self.find(words, index), ui);
    }

    /// Holds the pointer over something for long enough to be told about it.
    pub fn hover(&mut self, at: Pos2, ui: &mut dyn FnMut(&Context)) {
        self.frame(vec![Event::PointerMoved(at)], ui);
        for _ in 0..60 {
            self.frame(vec![], ui);
        }
    }

    pub fn press(&mut self, key: Key, ui: &mut dyn FnMut(&Context)) {
        for pressed in [true, false] {
            self.frame(vec![key_event(key, pressed, Modifiers::NONE)], ui);
        }
    }

    pub fn type_in(&mut self, text: &str, ui: &mut dyn FnMut(&Context)) {
        for letter in text.chars() {
            self.frame(vec![Event::Text(letter.to_string())], ui);
        }
    }
}

pub fn button(at: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

/// A key going down or coming up. egui works out for itself which presses are repeats.
pub fn key_event(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}
