use std::io;
use std::num::NonZeroU32;
use std::rc::Rc;

use gb_core::joypad::Button;
use gbterm::{Framebuffer, GameFile, SCREEN_HEIGHT, SCREEN_WIDTH};
use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::menu::{Choice, Menu};
use crate::pixels;
use crate::worker::{Event, Input, Worker};

const NATIVE: PhysicalSize<u32> = PhysicalSize::new(SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);

pub(crate) fn run(file: GameFile, mute: bool) -> io::Result<()> {
    let events = EventLoop::<Event>::with_user_event()
        .build()
        .map_err(window_error)?;
    let mut app = App {
        pending: Some(file),
        display: None,
        events: events.create_proxy(),
        mute,
        error: None,
    };
    let result = events.run_app(&mut app).map_err(window_error);
    let saved = app
        .display
        .take()
        .map(|display| display.worker.finish())
        .transpose();
    result?;
    saved?;
    app.error.map_or(Ok(()), Err)
}

struct App {
    pending: Option<GameFile>,
    display: Option<Display>,
    events: EventLoopProxy<Event>,
    mute: bool,
    error: Option<io::Error>,
}

impl ApplicationHandler<Event> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(file) = self.pending.take() {
            match Display::open(event_loop, file, self.mute, self.events.clone()) {
                Ok(display) => self.display = Some(display),
                Err(error) => {
                    self.error = Some(error);
                    event_loop.exit();
                }
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: Event) {
        let Some(display) = &mut self.display else {
            return;
        };
        match event {
            Event::Frame => display.window.request_redraw(),
            Event::AudioWarning(warning) => {
                display.audio_warning = Some(warning);
                display.update_title();
            }
            Event::Saved => event_loop.exit(),
            Event::SaveFailed(error) => {
                eprintln!("gbterm-gui: {error}");
                display.set_menu(Some(Menu::SaveFailed {
                    selected: Choice::Quit,
                    error,
                }));
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(display) = self.display.as_mut().filter(|d| d.window.id() == id) else {
            return;
        };
        let result = match event {
            WindowEvent::CloseRequested => display.choose(Choice::Quit),
            WindowEvent::Destroyed => {
                event_loop.exit();
                return;
            }
            WindowEvent::Focused(false) => {
                let _ = display.worker.input.send(Input::ReleaseAll);
                Ok(())
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if !event.repeat => display.key(event.physical_key, event.state),
            WindowEvent::CursorMoved { position, .. } => {
                display.cursor = Some(position);
                Ok(())
            }
            WindowEvent::CursorLeft { .. } => {
                display.cursor = None;
                Ok(())
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => display.click_menu(),
            WindowEvent::ScaleFactorChanged { .. } => {
                display.window.set_min_inner_size(Some(NATIVE));
                display.window.request_redraw();
                Ok(())
            }
            WindowEvent::Resized(size) => {
                if size.width > 0
                    && size.height > 0
                    && (size.width < NATIVE.width || size.height < NATIVE.height)
                {
                    let _ = display.window.request_inner_size(PhysicalSize::new(
                        size.width.max(NATIVE.width),
                        size.height.max(NATIVE.height),
                    ));
                }
                display.window.request_redraw();
                Ok(())
            }
            WindowEvent::RedrawRequested => display.draw(),
            _ => Ok(()),
        };
        if let Err(error) = result {
            self.error = Some(error);
            event_loop.exit();
        }
    }
}

struct Display {
    window: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    title: String,
    audio_warning: Option<String>,
    menu: Option<Menu>,
    cursor: Option<PhysicalPosition<f64>>,
    worker: Worker,
    frame: Box<Framebuffer>,
}

impl Display {
    fn open(
        event_loop: &ActiveEventLoop,
        file: GameFile,
        mute: bool,
        events: EventLoopProxy<Event>,
    ) -> io::Result<Self> {
        let title = format!("{} — gbterm", file.title.trim());
        let scale = event_loop.primary_monitor().map_or(3, |monitor| {
            let size = monitor.size();
            // Allow room for desktop chrome around the drawable area.
            (size.width.saturating_sub(32) / NATIVE.width)
                .min(size.height.saturating_sub(64) / NATIVE.height)
                .clamp(1, 3)
        });
        let window = Rc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title(&title)
                        .with_inner_size(PhysicalSize::new(
                            NATIVE.width * scale,
                            NATIVE.height * scale,
                        ))
                        .with_min_inner_size(NATIVE),
                )
                .map_err(window_error)?,
        );
        let context = Context::new(window.clone()).map_err(window_error)?;
        let surface = Surface::new(&context, window.clone()).map_err(window_error)?;
        let frame = Box::new(*file.game.framebuffer());
        let worker = Worker::start(file, mute, events)?;
        window.request_redraw();
        Ok(Self {
            window,
            surface,
            title,
            audio_warning: None,
            menu: None,
            cursor: None,
            worker,
            frame,
        })
    }

    fn set_menu(&mut self, menu: Option<Menu>) {
        self.menu = menu;
        self.update_title();
        self.window.request_redraw();
    }

    fn update_title(&self) {
        let status = match self.menu.as_ref() {
            Some(Menu::Paused(_)) => Some("Paused"),
            Some(Menu::Saving) => Some("Saving..."),
            Some(Menu::SaveFailed { error, .. }) => Some(error.as_str()),
            None => self.audio_warning.as_deref(),
        };
        match status {
            Some(status) => self.window.set_title(&format!("{} — {status}", self.title)),
            None => self.window.set_title(&self.title),
        }
    }

    fn key(&mut self, key: PhysicalKey, state: ElementState) -> io::Result<()> {
        if key == PhysicalKey::Code(KeyCode::Escape) && state == ElementState::Pressed {
            return match self.menu {
                Some(Menu::Saving) => Ok(()),
                Some(_) => self.choose(Choice::Resume),
                None => {
                    self.send(Input::Pause)?;
                    self.set_menu(Some(Menu::Paused(Choice::Resume)));
                    Ok(())
                }
            };
        }
        if let Some(menu) = &mut self.menu {
            if state == ElementState::Pressed {
                match key {
                    PhysicalKey::Code(KeyCode::ArrowUp | KeyCode::ArrowDown | KeyCode::Tab) => {
                        menu.cycle();
                        self.window.request_redraw();
                    }
                    PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space) => {
                        if let Some(choice) = menu.selected() {
                            return self.choose(choice);
                        }
                    }
                    _ => {}
                }
            }
        } else if let Some(button) = button_for(key) {
            self.send(Input::Button(button, state == ElementState::Pressed))?;
        }
        Ok(())
    }

    fn click_menu(&mut self) -> io::Result<()> {
        if let Some((menu, cursor)) = self.menu.as_ref().zip(self.cursor)
            && let Some(choice) =
                menu.choice_at(self.window.inner_size(), self.window.scale_factor(), cursor)
        {
            self.choose(choice)?;
        }
        Ok(())
    }

    fn choose(&mut self, choice: Choice) -> io::Result<()> {
        if matches!(self.menu, Some(Menu::Saving)) {
            return Ok(());
        }
        match choice {
            Choice::Resume => {
                self.send(Input::Resume)?;
                self.set_menu(None);
            }
            Choice::Quit => {
                self.send(Input::SaveAndQuit)?;
                self.set_menu(Some(Menu::Saving));
            }
        }
        Ok(())
    }

    fn send(&self, input: Input) -> io::Result<()> {
        self.worker
            .input
            .send(input)
            .map_err(|_| io::Error::other("emulation worker stopped unexpectedly"))
    }

    fn draw(&mut self) -> io::Result<()> {
        if let Ok(frame) = self.worker.frames.try_recv()
            && self.menu.is_none()
        {
            self.frame = frame;
        }
        let size = self.window.inner_size();
        if size.width < NATIVE.width || size.height < NATIVE.height {
            return Ok(());
        }
        self.surface
            .resize(
                NonZeroU32::new(size.width).unwrap(),
                NonZeroU32::new(size.height).unwrap(),
            )
            .map_err(window_error)?;
        let mut buffer = self.surface.buffer_mut().map_err(window_error)?;
        pixels::draw(
            &mut buffer,
            size.width as usize,
            size.height as usize,
            &self.frame,
        );
        if let Some(menu) = &self.menu {
            menu.draw(&mut buffer, size, self.window.scale_factor());
        }
        self.window.pre_present_notify();
        buffer.present().map_err(window_error)
    }
}

fn button_for(key: PhysicalKey) -> Option<Button> {
    match key {
        PhysicalKey::Code(KeyCode::ArrowUp) => Some(Button::Up),
        PhysicalKey::Code(KeyCode::ArrowDown) => Some(Button::Down),
        PhysicalKey::Code(KeyCode::ArrowLeft) => Some(Button::Left),
        PhysicalKey::Code(KeyCode::ArrowRight) => Some(Button::Right),
        PhysicalKey::Code(KeyCode::KeyX) => Some(Button::A),
        PhysicalKey::Code(KeyCode::KeyZ) => Some(Button::B),
        PhysicalKey::Code(KeyCode::Enter) => Some(Button::Start),
        PhysicalKey::Code(KeyCode::Backspace) => Some(Button::Select),
        _ => None,
    }
}

fn window_error(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}
