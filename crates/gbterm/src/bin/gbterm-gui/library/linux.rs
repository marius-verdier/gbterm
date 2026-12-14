use std::io;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use softbuffer::{Context, Surface};
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::Window;

use super::{Catalog, Command};
use crate::overlay::{Canvas, Rect};
use crate::worker::Event;

const ROWS: usize = 9;
const WIDTH: usize = 520;
const HEIGHT: usize = 456;

pub(crate) struct LibraryWindow {
    pub window: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    catalog: Catalog,
    selected: usize,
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
        Ok(Self {
            window,
            surface,
            catalog: Catalog::scan(dir),
            selected: 0,
            first: 0,
            cursor: None,
            active,
        })
    }

    pub fn selected(&self) -> Option<PathBuf> {
        self.catalog.files.get(self.selected).cloned()
    }

    pub fn refresh(&mut self, dir: &Path) {
        let previous = self.selected();
        self.catalog = Catalog::scan(dir);
        self.select(
            self.catalog
                .files
                .iter()
                .position(|p| Some(p) == previous.as_ref())
                .unwrap_or(0),
        );
    }

    pub fn report_error(&mut self, error: &io::Error) {
        self.window.set_title(&format!("ROM Library — {error}"));
        self.catalog.problem =
            Some("Couldn’t load this game. Check the file or select another ROM.".into());
        self.window.request_redraw();
    }

    fn select(&mut self, index: usize) {
        self.window.set_title("ROM Library");
        self.selected = index.min(self.catalog.files.len().saturating_sub(1));
        self.first = self
            .first
            .clamp((self.selected + 1).saturating_sub(ROWS), self.selected);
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
                match event.physical_key {
                    PhysicalKey::Code(ArrowUp) => self.select(self.selected.saturating_sub(1)),
                    PhysicalKey::Code(ArrowDown) => self.select(self.selected + 1),
                    PhysicalKey::Code(PageUp) => self.select(self.selected.saturating_sub(ROWS)),
                    PhysicalKey::Code(PageDown) => self.select(self.selected + ROWS),
                    PhysicalKey::Code(Home) => self.select(0),
                    PhysicalKey::Code(End) => self.select(self.catalog.files.len()),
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
            WindowEvent::MouseWheel { delta, .. } => {
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32,
                };
                if y > 0. {
                    self.select(self.selected.saturating_sub(1));
                }
                if y < 0. {
                    self.select(self.selected + 1);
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
                for row in 0..ROWS {
                    if layout.row(row).contains(cursor)
                        && self.first + row < self.catalog.files.len()
                    {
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
            "ROM Library",
            layout.rect(20, 12, 185, 28),
            19. * scale,
            ink,
            false,
        );
        let count = self.catalog.files.len();
        if count > 0 {
            canvas.text(
                &format!("{} of {count}", self.selected + 1),
                layout.rect(384, 12, 116, 28),
                13. * scale,
                plum,
                true,
            );
        }
        canvas.text(
            &self.catalog.directory.to_string_lossy(),
            layout.rect(20, 40, 480, 22),
            13. * scale,
            0x706571,
            false,
        );
        canvas.rounded_rect(layout.rect(20, 72, 480, 288), layout.px(8), 0xffffff, 255);
        for (row, index) in (self.first..count).take(ROWS).enumerate() {
            let selected = index == self.selected;
            if selected {
                canvas.rounded_rect(layout.row(row), layout.px(7), plum, 255);
            }
            canvas.text(
                &self.catalog.name(index),
                layout.rect(32, 72 + 32 * row, 456, 32),
                14. * scale,
                if selected { 0xffffff } else { ink },
                false,
            );
        }
        let message = self
            .catalog
            .problem
            .as_deref()
            .unwrap_or("Use the arrow keys to select a game and Enter to play.");
        canvas.text(
            message,
            layout.rect(20, 366, 480, 26),
            12. * scale,
            if self.catalog.problem.is_some() {
                0x9b3326
            } else {
                0x706571
            },
            false,
        );
        for (rect, command) in layout.buttons() {
            let (label, background, fg) = match command {
                Command::Play if count > 0 => ("Play", plum, 0xffffff),
                Command::Play => ("Play", 0xe7dfda, 0x887f79),
                Command::Refresh => ("Refresh", 0xe7dfda, ink),
                Command::Cancel => (if self.active { "Cancel" } else { "Quit" }, 0xe7dfda, ink),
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
    fn buttons(&self) -> [(Rect, Command); 3] {
        [
            (self.rect(20, 402, 100, 34), Command::Refresh),
            (self.rect(292, 402, 98, 34), Command::Cancel),
            (self.rect(402, 402, 98, 34), Command::Play),
        ]
    }
}
