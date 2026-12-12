use std::io;
use std::num::NonZeroU32;
use std::rc::Rc;

use gb_core::joypad::Button;
use gbterm::{Framebuffer, GameFile, SCREEN_HEIGHT, SCREEN_WIDTH};
use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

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

    fn user_event(&mut self, _: &ActiveEventLoop, event: Event) {
        let Some(display) = &self.display else {
            return;
        };
        match event {
            Event::Frame => display.window.request_redraw(),
            Event::AudioWarning(warning) => {
                display
                    .window
                    .set_title(&format!("{} — {warning}", display.title));
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(display) = self.display.as_mut().filter(|d| d.window.id() == id) else {
            return;
        };
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => event_loop.exit(),
            WindowEvent::Focused(false) => {
                let _ = display.worker.input.send(Input::ReleaseAll);
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if !event.repeat => {
                if let Some(button) = button_for(event.physical_key) {
                    let _ = display
                        .worker
                        .input
                        .send(Input::Button(button, event.state == ElementState::Pressed));
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                display.window.set_min_inner_size(Some(NATIVE));
                display.window.request_redraw();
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
            }
            WindowEvent::RedrawRequested => {
                if let Err(error) = display.draw() {
                    self.error = Some(error);
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }
}

struct Display {
    window: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    title: String,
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
            worker,
            frame,
        })
    }

    fn draw(&mut self) -> io::Result<()> {
        if let Ok(frame) = self.worker.frames.try_recv() {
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
