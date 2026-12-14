use std::io;
use std::num::NonZeroU32;
use std::path::Path;
use std::rc::Rc;

use softbuffer::{Context, Surface};
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::Window;

use super::{Catalog, Command, Saves, Selection};
use crate::overlay::{Canvas, Rect};
use crate::worker::Event;

const ROWS: usize = 9;
const WIDTH: usize = 520;
const HEIGHT: usize = 504;

pub(crate) struct LibraryWindow {
    pub window: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    catalog: Catalog,
    game: usize,
    saves: Saves,
    slot: usize,
    browsing_saves: bool,
    draft: Option<String>,
    first: usize,
    cursor: Option<PhysicalPosition<f64>>,
    active: bool,
}

impl LibraryWindow {
    pub fn open(
        events: &ActiveEventLoop,
        _proxy: EventLoopProxy<Event>,
        dir: &Path,
        active: bool,
    ) -> io::Result<Self> {
        let window = Rc::new(
            events
                .create_window(
                    Window::default_attributes()
                        .with_title("ROM Library")
                        .with_inner_size(LogicalSize::new(WIDTH as f64, HEIGHT as f64))
                        .with_resizable(false),
                )
                .map_err(io::Error::other)?,
        );
        let context = Context::new(window.clone()).map_err(surface_error)?;
        let surface = Surface::new(&context, window.clone()).map_err(surface_error)?;
        window.request_redraw();
        let catalog = Catalog::scan(dir);
        let saves = Saves::scan(catalog.files.first().cloned());
        Ok(Self {
            window,
            surface,
            catalog,
            saves,
            game: 0,
            slot: 0,
            browsing_saves: false,
            draft: None,
            first: 0,
            cursor: None,
            active,
        })
    }

    pub fn selection(&self) -> Option<Selection> {
        self.saves.selection(self.slot)
    }

    pub fn refresh(&mut self, dir: &Path) {
        let previous = self.saves.path.clone();
        self.catalog = Catalog::scan(dir);
        self.game = self
            .catalog
            .files
            .iter()
            .position(|p| Some(p) == previous.as_ref())
            .unwrap_or(0);
        self.slot = self
            .saves
            .refresh(self.catalog.files.get(self.game).cloned(), self.slot);
        self.browsing_saves &= self.saves.slots.is_some();
        self.select(self.current());
    }

    fn count(&self) -> usize {
        if self.browsing_saves {
            self.saves.labels().count()
        } else {
            self.catalog.files.len()
        }
    }

    fn current(&self) -> usize {
        if self.browsing_saves {
            self.slot
        } else {
            self.game
        }
    }

    fn toggle_saves(&mut self) {
        if self.saves.slots.is_some() {
            self.browsing_saves = !self.browsing_saves;
            self.select(self.current());
        }
    }

    pub fn new_slot(&mut self) {
        if self.saves.slots.is_some() {
            self.draft = Some(String::new());
            self.catalog.problem = None;
            self.window.request_redraw();
        }
    }

    fn finish_draft(&mut self, create: bool) {
        if let Some(name) = &self.draft
            && create
        {
            match self.saves.create(name) {
                Ok(index) => self.slot = index,
                Err(error) => {
                    self.catalog.problem = Some(error.to_string());
                    self.window.request_redraw();
                    return;
                }
            }
        }
        self.draft = None;
        self.select(self.current());
    }

    pub fn report_error(&mut self, error: &io::Error) {
        self.window.set_title(&format!("ROM Library — {error}"));
        self.catalog.problem =
            Some("Couldn’t open the game or save. See the window title for details.".into());
        self.window.request_redraw();
    }

    fn select(&mut self, index: usize) {
        self.window.set_title("ROM Library");
        let index = index.min(self.count().saturating_sub(1));
        if self.browsing_saves {
            self.slot = index;
        } else if self.game != index {
            self.game = index;
            self.saves = Saves::scan(self.catalog.files.get(index).cloned());
            self.slot = 0;
        }
        self.first = self.first.clamp((index + 1).saturating_sub(ROWS), index);
        if !self.catalog.files.is_empty() {
            self.catalog.problem = None;
        }
        self.window.request_redraw();
    }

    pub fn event(&mut self, event: WindowEvent) -> io::Result<Option<Command>> {
        match event {
            WindowEvent::CloseRequested => return Ok(Some(Command::Cancel)),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state.is_pressed() => {
                use KeyCode::*;
                if let Some(name) = &mut self.draft {
                    self.catalog.problem = None;
                    match event.physical_key {
                        PhysicalKey::Code(Enter | NumpadEnter) if !event.repeat => {
                            self.finish_draft(true)
                        }
                        PhysicalKey::Code(Escape) => self.finish_draft(false),
                        PhysicalKey::Code(Backspace) => {
                            name.pop();
                        }
                        _ => {
                            if let Some(text) = event.text {
                                name.extend(
                                    text.chars()
                                        .filter(|c| !c.is_control())
                                        .take(41usize.saturating_sub(name.chars().count())),
                                );
                            }
                        }
                    }
                    self.window.request_redraw();
                    return Ok(None);
                }
                match event.physical_key {
                    PhysicalKey::Code(Tab) if !event.repeat => self.toggle_saves(),
                    PhysicalKey::Code(KeyN) if !event.repeat => self.new_slot(),
                    PhysicalKey::Code(Escape) if self.browsing_saves => self.toggle_saves(),
                    PhysicalKey::Code(ArrowUp) => self.select(self.current().saturating_sub(1)),
                    PhysicalKey::Code(ArrowDown) => self.select(self.current() + 1),
                    PhysicalKey::Code(PageUp) => self.select(self.current().saturating_sub(ROWS)),
                    PhysicalKey::Code(PageDown) => self.select(self.current() + ROWS),
                    PhysicalKey::Code(Home) => self.select(0),
                    PhysicalKey::Code(End) => self.select(self.count()),
                    PhysicalKey::Code(Enter | NumpadEnter) if !event.repeat => {
                        return Ok(Some(Command::Play));
                    }
                    PhysicalKey::Code(Escape) => return Ok(Some(Command::Cancel)),
                    PhysicalKey::Code(F5) => return Ok(Some(Command::Refresh)),
                    _ => {}
                }
            }
            WindowEvent::CursorMoved { position, .. } => self.cursor = Some(position),
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::MouseWheel { delta, .. } if self.draft.is_none() => {
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32,
                };
                if y > 0. {
                    self.select(self.current().saturating_sub(1));
                }
                if y < 0. {
                    self.select(self.current() + 1);
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } if !state.is_pressed() => {
                let Some(cursor) = self.cursor else {
                    return Ok(None);
                };
                let layout = Layout::new(self.window.inner_size());
                if self.draft.is_some() {
                    for (button, action) in layout.buttons() {
                        if button.contains(cursor)
                            && matches!(action, Command::Play | Command::Cancel)
                        {
                            self.finish_draft(matches!(action, Command::Play));
                        }
                    }
                    return Ok(None);
                }
                if layout.save().contains(cursor) {
                    self.toggle_saves();
                    return Ok(None);
                }
                for row in 0..ROWS {
                    if layout.row(row).contains(cursor) && self.first + row < self.count() {
                        self.select(self.first + row);
                        return Ok(None);
                    }
                }
                for (button, action) in layout.buttons() {
                    if button.contains(cursor) {
                        return Ok(Some(action));
                    }
                }
            }
            WindowEvent::RedrawRequested => self.draw()?,
            WindowEvent::Resized(_) => self.window.request_redraw(),
            _ => {}
        }
        Ok(None)
    }

    fn draw(&mut self) -> io::Result<()> {
        let size = self.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return Ok(());
        };
        self.surface.resize(w, h).map_err(surface_error)?;
        let count = self.count();
        let current = self.current();
        let mut pixels = self.surface.buffer_mut().map_err(surface_error)?;
        let layout = Layout::new(size);
        pixels.fill(0xf6f3ef);
        let mut canvas = Canvas {
            pixels: &mut pixels,
            width: w.get() as usize,
        };
        let scale = layout.scale;
        let ink = 0x302735;
        let plum = 0x663b55;
        canvas.text(
            if self.browsing_saves {
                "Battery Saves"
            } else {
                "ROM Library"
            },
            layout.rect(20, 12, 185, 28),
            19. * scale,
            ink,
            false,
        );

        if count > 0 {
            canvas.text(
                &format!("{} of {count}", current + 1),
                layout.rect(384, 12, 116, 28),
                13. * scale,
                plum,
                true,
            );
        }
        canvas.text(
            &self
                .saves
                .path
                .as_ref()
                .filter(|_| self.browsing_saves)
                .unwrap_or(&self.catalog.directory)
                .to_string_lossy(),
            layout.rect(20, 40, 480, 22),
            13. * scale,
            0x706571,
            false,
        );
        canvas.rounded_rect(layout.rect(20, 72, 480, 288), layout.px(8), 0xffffff, 255);
        for (row, index) in (self.first..count).take(ROWS).enumerate() {
            let selected = index == current;
            if selected {
                canvas.rounded_rect(layout.row(row), layout.px(7), plum, 255);
            }
            let label = if self.browsing_saves {
                self.saves.labels().nth(index).unwrap().to_owned()
            } else {
                self.catalog.name(index)
            };
            canvas.text(
                &label,
                layout.rect(32, 72 + 32 * row, 456, 32),
                14. * scale,
                if selected { 0xffffff } else { ink },
                false,
            );
        }
        let editing = self.draft.is_some();
        let row = layout.save();
        canvas.rounded_rect(
            row,
            layout.px(7),
            if editing { 0xffffff } else { 0xe7dfda },
            255,
        );
        let title = if let Some(draft) = &self.draft {
            format!("Name: {draft}│")
        } else if self.browsing_saves {
            "‹   Back to games".to_owned()
        } else {
            format!("Save: {}", self.saves.labels().nth(self.slot).unwrap())
        };
        canvas.text(
            &title,
            layout.rect(31, 372, 342, 34),
            14. * scale,
            ink,
            false,
        );
        let problem = self
            .catalog
            .problem
            .as_ref()
            .or(self.saves.problem.as_ref());
        let hint = if editing {
            "Enter a name, then press Enter to create or Esc to cancel."
        } else if self.saves.slots.is_some() {
            "Tab switches games and saves. N creates a save. Enter plays."
        } else {
            "Use the arrow keys to select a game and Enter to play."
        };
        canvas.text(
            problem.map_or(hint, String::as_str),
            layout.rect(20, 414, 480, 26),
            12. * scale,
            if problem.is_some() {
                0x9b3326
            } else {
                0x706571
            },
            false,
        );
        for (rect, command) in layout.buttons() {
            let (label, background, fg) = match command {
                Command::NewSlot if editing || self.saves.slots.is_none() => continue,
                Command::NewSlot => ("New…", 0xe7dfda, ink),
                Command::Play if editing => ("Create", plum, 0xffffff),
                Command::Play if count > 0 => ("Play", plum, 0xffffff),
                Command::Play => ("Play", 0xe7dfda, 0x887f79),
                Command::Refresh if editing => continue,
                Command::Refresh => ("Refresh", 0xe7dfda, ink),
                Command::Cancel => (
                    if editing || self.active {
                        "Cancel"
                    } else {
                        "Quit"
                    },
                    0xe7dfda,
                    ink,
                ),
            };
            canvas.rounded_rect(rect, layout.px(7), background, 255);
            canvas.text(label, rect, 14. * scale, fg, true);
        }
        self.window.pre_present_notify();
        pixels.present().map_err(surface_error)
    }
}

fn surface_error(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

struct Layout {
    scale: f32,
}

impl Layout {
    fn new(size: PhysicalSize<u32>) -> Self {
        Self {
            scale: (size.width as f32 / WIDTH as f32).min(size.height as f32 / HEIGHT as f32),
        }
    }
    fn px(&self, n: usize) -> usize {
        (n as f32 * self.scale).round() as usize
    }
    fn rect(&self, x: usize, y: usize, w: usize, h: usize) -> Rect {
        Rect {
            x: self.px(x),
            y: self.px(y),
            width: self.px(x + w) - self.px(x),
            height: self.px(y + h) - self.px(y),
        }
    }
    fn row(&self, i: usize) -> Rect {
        self.rect(20, 72 + 32 * i, 480, 32)
    }
    fn save(&self) -> Rect {
        self.rect(20, 372, 370, 34)
    }
    fn buttons(&self) -> [(Rect, Command); 4] {
        [
            (self.rect(402, 372, 98, 34), Command::NewSlot),
            (self.rect(20, 450, 100, 34), Command::Refresh),
            (self.rect(292, 450, 98, 34), Command::Cancel),
            (self.rect(402, 450, 98, 34), Command::Play),
        ]
    }
}
