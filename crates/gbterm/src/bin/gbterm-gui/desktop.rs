use std::io;
use std::num::NonZeroU32;
use std::rc::Rc;

#[cfg(target_os = "linux")]
use crate::bindings::{ACTIONS, Shortcut};
use crate::bindings::{Action, HeldButtons};
use crate::config::Preferences;
use crate::settings::SettingsWindow;
use gbterm::{Framebuffer, GameFile, SCREEN_HEIGHT, SCREEN_WIDTH};
use softbuffer::{Context, Surface};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::ControlFlow;
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
#[cfg(target_os = "macos")]
use winit::platform::macos::EventLoopBuilderExtMacOS;
#[cfg(target_os = "linux")]
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{Fullscreen, Window, WindowId};
#[cfg(target_os = "linux")]
use winit::{dpi::PhysicalPosition, event::MouseButton};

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
            Event::Action(action) => display.action(event_loop, action),
            #[cfg(target_os = "macos")]
            Event::SettingsTarget(id, target) => display.settings_event(|settings, prefs| {
                Ok(settings.window.id() == id && settings.activate(target, prefs))
            }),
        };
        if let Err(error) = result {
            self.error = Some(error);
            event_loop.exit();
        }
    }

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
        let Some(display) = &mut self.display else {
            return;
        };
        if display
            .settings
            .as_ref()
            .is_some_and(|s| s.window.id() == id)
        {
            if let Err(error) = display.settings_event(|window, prefs| window.event(event, prefs)) {
                eprintln!("gbterm-gui: settings window: {error}");
                if let Err(error) = display.close_settings() {
                    self.error = Some(error);
                    event_loop.exit();
                }
            }
            return;
        }
        if id != display.window.id() {
            return;
        }
        let result = match event {
            WindowEvent::CloseRequested => display.quit(),
            WindowEvent::Destroyed => {
                event_loop.exit();
                return;
            }
            WindowEvent::Focused(focused) => display.focus(focused),
            WindowEvent::ModifiersChanged(modifiers) => {
                display.modifiers = modifiers.state();
                Ok(())
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if !event.repeat => display.key(event_loop, event),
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
            } => display.click_menu(event_loop),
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
                display.refresh();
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
            (Self::FocusPaused, false) if !auto_pause => Self::Playing,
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
    settings_events: EventLoopProxy<Event>,
    modifiers: ModifiersState,
    held: HeldButtons,
    settings: Option<SettingsWindow>,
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
        let bar = crate::macos::MenuBar::install(events.clone(), preferences.settings)
            .map_err(window_error)?;
        let worker = Worker::start(file, preferences.muted, events.clone())?;
        let display = Self {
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
            settings_events: events,
            modifiers: ModifiersState::empty(),
            held: HeldButtons::default(),
            settings: None,
            notice: None,
            #[cfg(target_os = "linux")]
            menu: None,
            #[cfg(target_os = "linux")]
            cursor: None,
            worker,
            frame,
        };
        display.refresh();
        Ok(display)
    }

    fn refresh(&self) {
        #[cfg(target_os = "macos")]
        {
            use crate::macos::MenuMode;
            let mode = match &self.settings {
                _ if self.saving => MenuMode::Disabled,
                Some(window) if window.capturing() => MenuMode::Disabled,
                Some(_) => MenuMode::Settings,
                None => MenuMode::Game,
            };
            self.bar.update(
                self.state != PlayState::Playing,
                self.preferences.muted,
                self.window.fullscreen().is_some(),
                mode,
            );
        }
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
        } else if self.settings.is_some() || self.state != PlayState::Playing {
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
            self.modifiers = ModifiersState::empty();
            self.held = HeldButtons::default();
            if !self.saving {
                self.send(Input::ReleaseAll)?;
            }
        }
        if let Some(settings) = &self.settings {
            if focused {
                settings.window.focus_window();
            }
            return Ok(());
        }
        let next = self
            .state
            .on_focus(focused, self.preferences.settings.pause_on_focus_loss);
        if next != self.state && !self.saving {
            self.set_state(next)?;
        }
        Ok(())
    }

    fn set_state(&mut self, state: PlayState) -> io::Result<()> {
        self.held = HeldButtons::default();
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
            self.settings = None;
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
            self.settings = None;
            self.held = HeldButtons::default();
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
                self.preferences.settings.pause_on_focus_loss,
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

    fn action(&mut self, events: &ActiveEventLoop, action: Action) -> io::Result<()> {
        if self.saving {
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        if matches!(self.menu, Some(Menu::SaveFailed { .. })) && action != Action::Quit {
            return Ok(());
        }
        if let Some(settings) = &self.settings {
            if action == Action::Quit && !settings.capturing() {
                return self.quit();
            }
            settings.window.focus_window();
            return Ok(());
        }
        match action {
            Action::Settings => {
                #[cfg(target_os = "macos")]
                let opened = SettingsWindow::open(
                    events,
                    self.settings_events.clone(),
                    self.preferences.settings,
                );
                #[cfg(target_os = "linux")]
                let opened = SettingsWindow::open(events);
                let window = match opened {
                    Ok(window) => window,
                    Err(error) => {
                        eprintln!("gbterm-gui: could not open Settings: {error}");
                        return Ok(());
                    }
                };
                self.send(Input::Pause)?;
                self.held = HeldButtons::default();
                self.settings = Some(window);
                self.refresh();
                Ok(())
            }
            Action::Pause => self.toggle_pause(),
            Action::Mute => self.toggle_mute(),
            Action::Quit => self.quit(),
            Action::Fullscreen => {
                let full = self
                    .window
                    .fullscreen()
                    .is_none()
                    .then_some(Fullscreen::Borderless(None));
                self.window.set_fullscreen(full);
                self.refresh();
                Ok(())
            }
        }
    }

    fn settings_event(
        &mut self,
        handle: impl FnOnce(&mut SettingsWindow, &mut Preferences) -> io::Result<bool>,
    ) -> io::Result<()> {
        let Some(settings) = &mut self.settings else {
            return Ok(());
        };
        #[cfg(target_os = "macos")]
        let before = self.preferences.settings.shortcuts;
        let capturing = settings.capturing();
        let close = handle(settings, &mut self.preferences)?;
        #[cfg(target_os = "macos")]
        if before != self.preferences.settings.shortcuts {
            self.bar
                .shortcuts(self.preferences.settings)
                .map_err(window_error)?;
        }
        if close {
            return self.close_settings();
        }
        if capturing != settings.capturing() {
            self.refresh();
        }
        Ok(())
    }

    fn close_settings(&mut self) -> io::Result<()> {
        self.settings = None;
        self.modifiers = ModifiersState::empty();
        self.window.focus_window();
        self.set_state(self.state.on_focus(
            self.window.has_focus(),
            self.preferences.settings.pause_on_focus_loss,
        ))
    }

    fn key(&mut self, _events: &ActiveEventLoop, event: winit::event::KeyEvent) -> io::Result<()> {
        if self.saving || self.settings.is_some() {
            return Ok(());
        }
        let key = event.physical_key;
        let state = event.state;
        #[cfg(target_os = "macos")]
        if state.is_pressed()
            && key == PhysicalKey::Code(KeyCode::Escape)
            && self.window.fullscreen().is_some()
        {
            self.window.set_fullscreen(None);
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        if state.is_pressed()
            && let Some(shortcut) =
                Shortcut::capture(self.modifiers, &event.key_without_modifiers())
            && let Some(action) = ACTIONS
                .into_iter()
                .find(|&a| self.preferences.settings.shortcuts[a as usize] == shortcut)
        {
            return self.action(_events, action);
        }
        #[cfg(target_os = "linux")]
        if state == ElementState::Pressed {
            if key == PhysicalKey::Code(KeyCode::Escape) {
                return self.toggle_pause();
            }
            if let Some(menu) = &mut self.menu {
                match key {
                    PhysicalKey::Code(KeyCode::ArrowUp | KeyCode::ArrowDown | KeyCode::Tab) => {
                        menu.cycle(
                            key == PhysicalKey::Code(KeyCode::ArrowUp)
                                || (key == PhysicalKey::Code(KeyCode::Tab)
                                    && self.modifiers.shift_key()),
                        );
                        self.window.request_redraw();
                    }
                    PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space) => {
                        if let Some(choice) = menu.selected() {
                            return self.choose(_events, choice);
                        }
                    }
                    _ => {}
                }
            }
        }
        if self.state == PlayState::Playing
            && let PhysicalKey::Code(code) = key
            && let Some(button) = self.held.change(
                &self.preferences.settings,
                code,
                self.modifiers,
                state.is_pressed(),
            )
        {
            self.send(Input::Button(button, state == ElementState::Pressed))?;
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn click_menu(&mut self, events: &ActiveEventLoop) -> io::Result<()> {
        if self.settings.is_some() {
            return Ok(());
        }
        if let Some((menu, cursor)) = self.menu.as_ref().zip(self.cursor)
            && let Some(choice) =
                menu.choice_at(self.window.inner_size(), self.window.scale_factor(), cursor)
        {
            self.choose(events, choice)?;
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn choose(&mut self, events: &ActiveEventLoop, choice: Choice) -> io::Result<()> {
        match choice {
            Choice::Resume => self.set_state(PlayState::Playing),
            Choice::Settings => self.action(events, Action::Settings),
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
            && self.settings.is_none()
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
        assert_eq!(FocusPaused.on_focus(false, false), Playing);
        assert_eq!(Paused.on_focus(false, false), Paused);
    }
}
