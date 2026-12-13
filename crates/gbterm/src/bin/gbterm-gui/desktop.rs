use std::io;
use std::num::NonZeroU32;
use std::rc::Rc;

use crate::config::Preferences;
use gb_core::joypad::Button;
use gbterm::{Framebuffer, GameFile, SCREEN_HEIGHT, SCREEN_WIDTH};
use softbuffer::{Context, Surface};
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};
#[cfg(target_os = "linux")]
use winit::{dpi::PhysicalPosition, event::MouseButton};
#[cfg(target_os = "macos")]
use winit::{event_loop::ControlFlow, platform::macos::EventLoopBuilderExtMacOS};

#[cfg(target_os = "linux")]
use crate::menu::{Choice, Menu};
use crate::pixels;
use crate::worker::{Event, Input, Worker};

const NATIVE: PhysicalSize<u32> = PhysicalSize::new(SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);

pub(crate) fn run(file: GameFile, mute: bool) -> io::Result<()> {
    let mut builder = EventLoop::<Event>::with_user_event();
    #[cfg(target_os = "macos")]
    builder.with_default_menu(false);
    let events = builder.build().map_err(window_error)?;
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
        let result = match event {
            Event::Frame => return display.window.request_redraw(),
            Event::AudioWarning(warning) => {
                display.audio_warning = warning;
                return display.update_title();
            }
            Event::Saved => return event_loop.exit(),
            Event::SaveFailed(error) => display.save_failed(error, true),
            // A pending quit has its own final flush and error handling.
            Event::AutosaveFailed(_) if display.saving => return,
            Event::AutosaveFailed(error) => display.save_failed(error, false),
            #[cfg(target_os = "macos")]
            Event::TogglePause => display.toggle_pause(),
            #[cfg(target_os = "macos")]
            Event::ToggleMute => display.toggle_mute(),
            #[cfg(target_os = "macos")]
            Event::Quit => display.quit(),
        };
        if let Err(error) = result {
            self.error = Some(error);
            event_loop.exit();
        }
    }

    #[cfg(target_os = "macos")]
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(display) = &mut self.display else {
            return;
        };
        if let Some((_, deadline)) = display.notice {
            if Instant::now() < deadline {
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
            } else {
                display.notice = None;
                display.window.request_redraw();
                event_loop.set_control_flow(ControlFlow::Wait);
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(display) = self.display.as_mut().filter(|d| d.window.id() == id) else {
            return;
        };
        let result = match event {
            WindowEvent::CloseRequested => display.quit(),
            WindowEvent::Destroyed => {
                event_loop.exit();
                return;
            }
            WindowEvent::Focused(focused) => display.focus(focused),
            #[cfg(target_os = "macos")]
            WindowEvent::ModifiersChanged(modifiers) => {
                display.command_held = modifiers.state().super_key();
                Ok(())
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if !event.repeat => display.key(event.physical_key, event.state),
            #[cfg(target_os = "linux")]
            WindowEvent::CursorMoved { position, .. } => {
                display.cursor = Some(position);
                Ok(())
            }
            #[cfg(target_os = "linux")]
            WindowEvent::CursorLeft { .. } => {
                display.cursor = None;
                Ok(())
            }
            #[cfg(target_os = "linux")]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlayState {
    Playing,
    Paused,
    FocusPaused,
}

impl PlayState {
    fn on_focus(self, focused: bool, auto_pause: bool) -> Self {
        match (self, focused) {
            (Self::Playing, false) if auto_pause => Self::FocusPaused,
            (Self::FocusPaused, true) => Self::Playing,
            _ => self,
        }
    }
}

struct Display {
    window: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    title: String,
    audio_warning: Option<String>,
    state: PlayState,
    saving: bool,
    preferences: Preferences,
    #[cfg(target_os = "macos")]
    bar: crate::macos::MenuBar,
    #[cfg(target_os = "macos")]
    command_held: bool,
    #[cfg(target_os = "macos")]
    notice: Option<(&'static str, Instant)>,
    #[cfg(target_os = "linux")]
    menu: Option<Menu>,
    #[cfg(target_os = "linux")]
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
        let preferences = Preferences::load(mute);
        #[cfg(target_os = "macos")]
        let bar = crate::macos::MenuBar::install(events.clone()).map_err(window_error)?;
        #[cfg(target_os = "macos")]
        bar.update(false, preferences.muted, false);
        let worker = Worker::start(file, preferences.muted, events)?;
        window.request_redraw();
        Ok(Self {
            window,
            surface,
            title,
            audio_warning: None,
            state: PlayState::Playing,
            saving: false,
            preferences,
            #[cfg(target_os = "macos")]
            bar,
            #[cfg(target_os = "macos")]
            command_held: false,
            #[cfg(target_os = "macos")]
            notice: None,
            #[cfg(target_os = "linux")]
            menu: None,
            #[cfg(target_os = "linux")]
            cursor: None,
            worker,
            frame,
        })
    }

    fn refresh(&self) {
        #[cfg(target_os = "macos")]
        self.bar.update(
            self.state != PlayState::Playing,
            self.preferences.muted,
            self.saving,
        );
        self.update_title();
        self.window.request_redraw();
    }

    fn update_title(&self) {
        #[cfg(target_os = "linux")]
        if let Some(Menu::SaveFailed { error, .. }) = &self.menu {
            self.window.set_title(&format!("{} — {error}", self.title));
            return;
        }
        let status = if self.saving {
            Some("Saving…")
        } else if self.state != PlayState::Playing {
            Some("Paused")
        } else {
            self.audio_warning.as_deref()
        };
        match status {
            Some(status) => self.window.set_title(&format!("{} — {status}", self.title)),
            None => self.window.set_title(&self.title),
        }
    }

    fn focus(&mut self, focused: bool) -> io::Result<()> {
        if !focused {
            #[cfg(target_os = "macos")]
            {
                self.command_held = false;
            }
            if !self.saving {
                self.send(Input::ReleaseAll)?;
            }
        }
        let next = self
            .state
            .on_focus(focused, self.preferences.pause_on_focus_loss);
        if next != self.state && !self.saving {
            self.set_state(next)?;
        }
        Ok(())
    }

    fn set_state(&mut self, state: PlayState) -> io::Result<()> {
        self.send(if state == PlayState::Playing {
            Input::Resume
        } else {
            Input::Pause
        })?;
        self.state = state;
        #[cfg(target_os = "linux")]
        {
            self.menu = (state == PlayState::Paused).then_some(Menu::Paused(Choice::Resume));
        }
        self.refresh();
        Ok(())
    }

    fn toggle_pause(&mut self) -> io::Result<()> {
        if self.saving {
            return Ok(());
        }
        match self.state {
            PlayState::Playing => self.set_state(PlayState::Paused),
            _ => self.set_state(PlayState::Playing),
        }
    }

    #[cfg(target_os = "macos")]
    fn toggle_mute(&mut self) -> io::Result<()> {
        if self.saving {
            return Ok(());
        }
        if let Err(error) = self.preferences.toggle_mute() {
            eprintln!("gbterm-gui: could not save mute preference: {error}");
        }
        let muted = self.preferences.muted;
        self.send(Input::Mute(muted))?;
        let message = if muted { "Muted" } else { "Unmuted" };
        self.notice = Some((message, Instant::now() + Duration::from_secs(2)));
        self.refresh();
        Ok(())
    }

    fn quit(&mut self) -> io::Result<()> {
        if !self.saving {
            self.send(Input::SaveAndQuit)?;
            self.saving = true;
            #[cfg(target_os = "linux")]
            {
                self.menu = Some(Menu::Saving);
            }
            self.refresh();
        }
        Ok(())
    }

    fn save_failed(&mut self, error: String, quitting: bool) -> io::Result<()> {
        if !quitting {
            self.send(Input::Pause)?;
        }
        eprintln!("gbterm-gui: {error}");
        self.saving = false;
        #[cfg(target_os = "macos")]
        {
            if crate::macos::retry_save(&error) {
                if quitting {
                    return self.quit();
                }
                self.send(Input::RetrySave)?;
            }
            // Restore the pause intent from before the alert.
            self.set_state(self.state.on_focus(
                self.window.has_focus(),
                self.preferences.pause_on_focus_loss,
            ))
        }
        #[cfg(target_os = "linux")]
        {
            self.state = PlayState::Paused;
            let retry = if quitting {
                Choice::Quit
            } else {
                Choice::RetrySave
            };
            self.menu = Some(Menu::SaveFailed {
                selected: retry,
                retry,
                error,
            });
            self.refresh();
            Ok(())
        }
    }

    fn key(&mut self, key: PhysicalKey, state: ElementState) -> io::Result<()> {
        if self.saving {
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        if state == ElementState::Pressed {
            if key == PhysicalKey::Code(KeyCode::Escape) && self.window.fullscreen().is_some() {
                self.window.set_fullscreen(None);
                return Ok(());
            }
            if self.command_held {
                return Ok(());
            }
        }
        #[cfg(target_os = "linux")]
        if state == ElementState::Pressed {
            if key == PhysicalKey::Code(KeyCode::Escape) {
                return self.toggle_pause();
            }
            if let Some(menu) = &mut self.menu {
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
        }
        if self.state == PlayState::Playing
            && let Some(button) = button_for(key)
        {
            self.send(Input::Button(button, state == ElementState::Pressed))?;
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn click_menu(&mut self) -> io::Result<()> {
        if let Some((menu, cursor)) = self.menu.as_ref().zip(self.cursor)
            && let Some(choice) =
                menu.choice_at(self.window.inner_size(), self.window.scale_factor(), cursor)
        {
            self.choose(choice)?;
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn choose(&mut self, choice: Choice) -> io::Result<()> {
        match choice {
            Choice::Resume => self.set_state(PlayState::Playing),
            Choice::RetrySave => {
                self.send(Input::RetrySave)?;
                self.set_state(PlayState::Playing)
            }
            Choice::Quit => self.quit(),
        }
    }

    fn send(&self, input: Input) -> io::Result<()> {
        self.worker
            .input
            .send(input)
            .map_err(|_| io::Error::other("emulation worker stopped unexpectedly"))
    }

    fn draw(&mut self) -> io::Result<()> {
        if let Ok(frame) = self.worker.frames.try_recv()
            && self.state == PlayState::Playing
            && !self.saving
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
        #[cfg(target_os = "macos")]
        if let Some((message, _)) = self.notice {
            crate::overlay::notification(&mut buffer, size, self.window.scale_factor(), message);
        }
        #[cfg(target_os = "linux")]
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

#[cfg(test)]
mod tests {
    use super::PlayState::*;

    #[test]
    fn focus_only_resumes_an_automatic_pause() {
        assert_eq!(Playing.on_focus(false, true), FocusPaused);
        assert_eq!(FocusPaused.on_focus(true, true), Playing);
        assert_eq!(Paused.on_focus(false, true).on_focus(true, true), Paused);
        assert_eq!(Playing.on_focus(false, false), Playing);
        assert_eq!(Paused.on_focus(true, false), Paused);
    }
}
