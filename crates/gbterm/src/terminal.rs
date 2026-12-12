use std::io::{self, IsTerminal, Stdout, Write};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use crossterm::cursor::{Hide, Show};
use crossterm::event::{
    self, DisableFocusChange, EnableFocusChange, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::style::{ResetColor, force_color_output};
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use gb_core::gameboy::GameBoy;
use gb_core::joypad::Button;
use rustix::event::{PollFd, PollFlags, Timespec, poll};

use ratatui::{Terminal, backend::CrosstermBackend};

use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};
use ui::{CellAspect, View};

mod ui;

const DMG_CLOCK_HZ: u128 = gb_core::gameboy::DMG_CLOCK_HZ as u128;
const NANOS_PER_SECOND: u128 = 1_000_000_000;
const FRAME_CYCLES: u128 = 70_224;
const INPUT_POLL_CYCLES: u128 = DMG_CLOCK_HZ / 250;

const KEYBOARD_FLAGS: KeyboardEnhancementFlags =
    KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
        .union(KeyboardEnhancementFlags::REPORT_EVENT_TYPES)
        .union(KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES);
#[derive(Clone, Copy)]
enum Control {
    Up,
    Down,
    Left,
    Right,
    A,
    B,
    Select,
    Start,
}

impl Control {
    const ALL: [Self; 8] = [
        Self::Up,
        Self::Down,
        Self::Left,
        Self::Right,
        Self::A,
        Self::B,
        Self::Select,
        Self::Start,
    ];

    fn binding(self) -> (KeyCode, Button) {
        match self {
            Self::Up => (KeyCode::Up, Button::Up),
            Self::Down => (KeyCode::Down, Button::Down),
            Self::Left => (KeyCode::Left, Button::Left),
            Self::Right => (KeyCode::Right, Button::Right),
            Self::A => (KeyCode::Char('x'), Button::A),
            Self::B => (KeyCode::Char('z'), Button::B),
            Self::Select => (KeyCode::Backspace, Button::Select),
            Self::Start => (KeyCode::Enter, Button::Start),
        }
    }

    fn hint(self) -> Option<(String, &'static str)> {
        let (key, _) = self.binding();
        let key = match key {
            KeyCode::Up => "Arrows".to_owned(),
            KeyCode::Down | KeyCode::Left | KeyCode::Right => return None,
            KeyCode::Backspace => "Backspace".to_owned(),
            KeyCode::Enter => "Enter".to_owned(),
            KeyCode::Char(key) => key.to_ascii_uppercase().to_string(),
            key => key.to_string(),
        };
        let action = match self {
            Self::Up | Self::Down | Self::Left | Self::Right => "D-pad",
            Self::A => "A",
            Self::B => "B",
            Self::Select => "Select",
            Self::Start => "Start",
        };
        Some((key, action))
    }

    fn held(self, buttons: &HeldButtons) -> bool {
        buttons[self as usize]
    }
}

type HeldButtons = [bool; Control::ALL.len()];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane {
    GameBoy,
    Explorer,
}

struct Screen {
    pixels: [u8; SCREEN_WIDTH * SCREEN_HEIGHT],
    warning: Option<Arc<str>>,
    held: HeldButtons,
    focus: Pane,
}

pub fn play(game: &mut GameBoy, mute: bool) -> io::Result<()> {
    let mut session = Session::enter()?;
    let size = terminal::size()?;
    // Rendezvous only when the renderer is ready. A slow terminal can never
    // accumulate old frames or block the audio producer.
    let (frames, updates) = mpsc::sync_channel::<Screen>(0);
    std::thread::scope(|scope| {
        let renderer = scope.spawn(|| {
            let mut display = Terminal::new(CrosstermBackend::new(&mut session.output))?;
            let mut measured_area = None;
            let mut cell = CellAspect::default();
            for screen in updates {
                display.draw(|frame| {
                    let area = frame.area();
                    if measured_area != Some(area) {
                        cell = terminal::window_size()
                            .ok()
                            .map(CellAspect::from_window)
                            .unwrap_or_default();
                        measured_area = Some(area);
                    }
                    ui::draw(frame, &screen, cell);
                })?;
            }
            io::Result::Ok(())
        });
        let result = emulate(game, mute, frames, size, || renderer.is_finished());
        renderer
            .join()
            .map_err(|_| io::Error::other("terminal renderer stopped"))??;
        result
    })
}

fn emulate(
    game: &mut GameBoy,
    mute: bool,
    frames: mpsc::SyncSender<Screen>,
    size: (u16, u16),
    renderer_finished: impl Fn() -> bool,
) -> io::Result<()> {
    let mut warning = None;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let mut audio = if mute {
        None
    } else {
        match crate::audio::Output::open() {
            Ok(output) => {
                game.set_audio_sample_rate(output.rate);
                Some(output)
            }
            Err(error) => {
                warning = Some(Arc::from(format!("Sound unavailable: {error}")));
                None
            }
        }
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    if !mute {
        warning = Some(Arc::from("Sound unavailable on this platform"));
    }

    let mut needs_redraw = true;
    let mut held = HeldButtons::default();
    let mut focus = Pane::GameBoy;
    let mut split = View::for_size(size.0, size.1) == View::Split;
    let mut clock = Instant::now();
    let mut cycles = 0;
    let mut discarded_cycles = 0;

    while !renderer_finished() {
        let mut audio_budget: Option<u128> = None;
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if let Some(output) = &mut audio {
            match output.free_frames() {
                Ok(free) => {
                    // One instruction may run past the budget by up to 24 T-cycles.
                    let ticks = free as u128 * DMG_CLOCK_HZ / u128::from(output.rate);
                    audio_budget = Some(ticks.saturating_sub(24).min(FRAME_CYCLES));
                }
                Err(error) => {
                    audio = None;
                    game.set_audio_sample_rate(0);
                    warning = Some(Arc::from(format!("Sound unavailable: {error}")));
                    needs_redraw = true;
                    clock = Instant::now();
                    cycles = 0;
                    discarded_cycles = 0;
                }
            }
        }

        let target = if let Some(budget) = audio_budget {
            cycles + budget
        } else {
            let elapsed =
                clock.elapsed().as_nanos() * DMG_CLOCK_HZ / NANOS_PER_SECOND - discarded_cycles;
            let target = elapsed.min(cycles + FRAME_CYCLES);
            discarded_cycles += elapsed - target;
            target
        };
        while cycles < target {
            cycles += u128::from(game.step());
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            if let Some(output) = &mut audio {
                output.enqueue(game.audio_samples());
            }
            needs_redraw |= game.take_frame_ready();
        }

        if needs_redraw {
            let screen = Screen {
                pixels: *game.framebuffer(),
                warning: warning.clone(),
                held,
                focus,
            };
            match frames.try_send(screen) {
                Ok(()) => needs_redraw = false,
                Err(mpsc::TrySendError::Full(_)) => {}
                Err(mpsc::TrySendError::Disconnected(_)) => break,
            }
        }

        let wait = if audio_budget.is_some() {
            Duration::from_millis(2)
        } else {
            let next =
                (cycles + discarded_cycles + INPUT_POLL_CYCLES) * NANOS_PER_SECOND / DMG_CLOCK_HZ;
            Duration::from_nanos(next.saturating_sub(clock.elapsed().as_nanos()) as u64)
        };
        if !event::poll(wait)? {
            continue;
        }
        match event::read()? {
            Event::Key(key) if is_quit(key) => break,
            Event::Key(key) if split && switches_pane(key) => {
                focus = match focus {
                    Pane::GameBoy => {
                        release_buttons(game, &mut held);
                        Pane::Explorer
                    }
                    Pane::Explorer => Pane::GameBoy,
                };
                needs_redraw = true;
            }
            Event::Key(key) if focus == Pane::GameBoy => {
                needs_redraw |= update_button(game, &mut held, key);
            }
            Event::FocusLost => needs_redraw |= release_buttons(game, &mut held),
            Event::Resize(columns, rows) => {
                split = View::for_size(columns, rows) == View::Split;
                if !split {
                    focus = Pane::GameBoy;
                }
                needs_redraw = true;
            }
            _ => {}
        }
    }
    Ok(())
}

fn is_quit(key: KeyEvent) -> bool {
    key.kind == KeyEventKind::Press
        && (key.code == KeyCode::Esc
            || (matches!(key.code, KeyCode::Char('c' | 'C'))
                && key.modifiers.contains(KeyModifiers::CONTROL)))
}

fn switches_pane(key: KeyEvent) -> bool {
    key.kind == KeyEventKind::Press
        && matches!(key.code, KeyCode::Tab | KeyCode::BackTab)
        && matches!(key.modifiers, KeyModifiers::NONE | KeyModifiers::SHIFT)
}

fn update_button(game: &mut GameBoy, held: &mut HeldButtons, key: KeyEvent) -> bool {
    let code = match key.code {
        KeyCode::Char(character) => KeyCode::Char(character.to_ascii_lowercase()),
        code => code,
    };
    let Some((control, button)) = Control::ALL.into_iter().find_map(|control| {
        let (key, button) = control.binding();
        (key == code).then_some((control, button))
    }) else {
        return false;
    };
    let index = control as usize;

    let pressed = match key.kind {
        KeyEventKind::Press => true,
        KeyEventKind::Release => false,
        KeyEventKind::Repeat => return false,
    };
    if held[index] == pressed {
        return false;
    }
    held[index] = pressed;
    if pressed {
        game.press_button(button);
    } else {
        game.release_button(button);
    }
    true
}

fn release_buttons(game: &mut GameBoy, held: &mut HeldButtons) -> bool {
    let released = std::mem::take(held);
    for (was_held, control) in released.into_iter().zip(Control::ALL) {
        if was_held {
            game.release_button(control.binding().1);
        }
    }
    released.contains(&true)
}

struct Session {
    output: Stdout,
    alternate_screen: bool,
    keyboard: bool,
    focus: bool,
}

impl Session {
    fn enter() -> io::Result<Self> {
        let input = io::stdin();
        let output = io::stdout();
        if !input.is_terminal() || !output.is_terminal() {
            return Err(io::Error::other(
                "play requires an interactive terminal. Use --headless to export PGM frames.",
            ));
        }

        terminal::enable_raw_mode()?;
        let mut session = Self {
            output,
            alternate_screen: false,
            keyboard: false,
            focus: false,
        };

        session.alternate_screen = true;
        execute!(session.output, EnterAlternateScreen, Hide)?;
        session.keyboard = true;
        execute!(session.output, PushKeyboardEnhancementFlags(KEYBOARD_FLAGS))?;
        if !has_keyboard_flags(&input, &mut session.output)? {
            return Err(io::Error::other(
                "this terminal did not enable Kitty key press and release reporting. \
                 Try a direct session in Kitty or iTerm2 with application key reporting enabled, \
                 or use --headless.",
            ));
        }

        session.focus = true;
        execute!(session.output, EnableFocusChange)?;
        force_color_output(true);
        Ok(session)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.focus {
            let _ = execute!(self.output, DisableFocusChange);
        }
        if self.keyboard {
            let _ = execute!(self.output, PopKeyboardEnhancementFlags);
        }
        if self.alternate_screen {
            let _ = execute!(self.output, ResetColor, Show, LeaveAlternateScreen);
        }
        let _ = terminal::disable_raw_mode();
    }
}

fn has_keyboard_flags(input: &io::Stdin, output: &mut Stdout) -> io::Result<bool> {
    // Query active flags followed by primary device attributes. A terminal without
    // enhancement support normally answers only the device attributes query.
    output.write_all(b"\x1b[?u\x1b[c")?;
    output.flush()?;

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut response = Vec::new();
    let mut active_flags = None;
    let mut fds = [PollFd::new(input, PollFlags::IN)];
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        let timeout = Timespec {
            tv_sec: remaining.as_secs() as _,
            tv_nsec: remaining.subsec_nanos() as _,
        };
        match poll(&mut fds, Some(&timeout)) {
            Ok(0) => break,
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        }

        let mut bytes = [0; 128];
        let count = rustix::io::read(input, &mut bytes)?;
        if count == 0 {
            break;
        }
        for &byte in &bytes[..count] {
            if byte == 0x1b || response.len() == 64 {
                response.clear();
            }
            response.push(byte);
            let Some(parameters) = response.strip_prefix(b"\x1b[?") else {
                continue;
            };
            match byte {
                b'u' => {
                    active_flags = std::str::from_utf8(&parameters[..parameters.len() - 1])
                        .ok()
                        .and_then(|digits| digits.parse::<u8>().ok())
                        .map(KeyboardEnhancementFlags::from_bits_truncate);
                }
                b'c' => return Ok(active_flags.is_some_and(|flags| flags.contains(KEYBOARD_FLAGS))),
                _ => {}
            }
        }
    }

    Ok(active_flags.is_some_and(|flags| flags.contains(KEYBOARD_FLAGS)))
}
