use std::io::{self, IsTerminal, Stdout, Write};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{
    self, DisableFocusChange, EnableFocusChange, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use crossterm::style::{
    Attribute, Color, Print, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor,
    force_color_output,
};
use crossterm::terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{execute, queue};
use gb_core::gameboy::GameBoy;
use gb_core::joypad::Button;
use rustix::event::{PollFd, PollFlags, Timespec, poll};

use crate::{SCREEN_HEIGHT, SCREEN_WIDTH, dmg_luminance};

const DMG_CLOCK_HZ: u128 = gb_core::gameboy::DMG_CLOCK_HZ as u128;
const NANOS_PER_SECOND: u128 = 1_000_000_000;
const FRAME_CYCLES: u128 = 70_224;
const INPUT_POLL_CYCLES: u128 = DMG_CLOCK_HZ / 250;

const KEYBOARD_FLAGS: KeyboardEnhancementFlags =
    KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
        .union(KeyboardEnhancementFlags::REPORT_EVENT_TYPES)
        .union(KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES);
const SHORTCUTS: &str = "Tab / Shift+Tab Focus  Esc / Ctrl-C Quit";
const MIN_PANE_COLUMNS: usize = 36;
const CONTROL_COLUMNS: usize = 32;
const CONTROL_ROWS: usize = 3;
const COMPACT_CONTROL_WIDTH: usize = 8;

struct Control {
    key: KeyCode,
    button: Button,
    label: &'static str,
    compact_label: Option<&'static str>,
    column: usize,
    row: usize,
}

const CONTROLS: [Control; 8] = [
    Control {
        key: KeyCode::Up,
        button: Button::Up,
        label: "[Up]",
        compact_label: None,
        column: 7,
        row: 0,
    },
    Control {
        key: KeyCode::Char('x'),
        button: Button::A,
        label: "[A:X]",
        compact_label: None,
        column: 22,
        row: 0,
    },
    Control {
        key: KeyCode::Left,
        button: Button::Left,
        label: "[Left]",
        compact_label: None,
        column: 0,
        row: 1,
    },
    Control {
        key: KeyCode::Down,
        button: Button::Down,
        label: "[Down]",
        compact_label: None,
        column: 7,
        row: 1,
    },
    Control {
        key: KeyCode::Right,
        button: Button::Right,
        label: "[Right]",
        compact_label: None,
        column: 14,
        row: 1,
    },
    Control {
        key: KeyCode::Char('z'),
        button: Button::B,
        label: "[B:Z]",
        compact_label: None,
        column: 22,
        row: 1,
    },
    Control {
        key: KeyCode::Backspace,
        button: Button::Select,
        label: "[Select:Backspace]",
        compact_label: Some("[Select]"),
        column: 0,
        row: 2,
    },
    Control {
        key: KeyCode::Enter,
        button: Button::Start,
        label: "[Start:Enter]",
        compact_label: Some("[Start]"),
        column: 19,
        row: 2,
    },
];
type HeldButtons = [bool; CONTROLS.len()];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane {
    GameBoy,
    Explorer,
}

struct Screen {
    size: (u16, u16),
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
            let mut display = Display::new(size, None, Pane::GameBoy);
            for screen in updates {
                display.draw(&mut session.output, &screen)?;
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
    mut size: (u16, u16),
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
                size,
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
            Event::Key(key) if switches_pane(key) => {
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
                size = (columns, rows);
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
    let Some((index, control)) = CONTROLS
        .into_iter()
        .enumerate()
        .find(|(_, control)| control.key == code)
    else {
        return false;
    };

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
        game.press_button(control.button);
    } else {
        game.release_button(control.button);
    }
    true
}

fn release_buttons(game: &mut GameBoy, held: &mut HeldButtons) -> bool {
    let released = std::mem::take(held);
    for (was_held, control) in released.into_iter().zip(CONTROLS) {
        if was_held {
            game.release_button(control.button);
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

struct Display {
    warning: Option<Arc<str>>,
    columns: usize,
    rows: usize,
    split: bool,
    focus: Pane,
    game_columns: usize,
    explorer_column: Option<usize>,
    footer_start: usize,
    controls_start: usize,
    compact_control_columns: Option<usize>,
    width: usize,
    height: usize,
    previous: Vec<u8>,
    held: HeldButtons,
    output: Vec<u8>,
    clear: bool,
}

impl Display {
    fn new(size: (u16, u16), warning: Option<Arc<str>>, focus: Pane) -> Self {
        let (columns, rows) = (usize::from(size.0), usize::from(size.1));
        let split = columns > MIN_PANE_COLUMNS * 2;
        let (game_columns, explorer_column) = if split {
            let left = (columns - 1) / 2;
            (left, Some(left + 1))
        } else {
            match focus {
                Pane::GameBoy => (columns, None),
                Pane::Explorer => (0, Some(0)),
            }
        };
        let footer_rows = 1 + usize::from(warning.is_some());
        let footer_start = rows.saturating_sub(footer_rows).max(1).min(rows);
        let compact_control_columns =
            (game_columns < CONTROL_COLUMNS).then(|| (game_columns / COMPACT_CONTROL_WIDTH).max(1));
        let control_rows = compact_control_columns
            .map_or(CONTROL_ROWS, |columns| CONTROLS.len().div_ceil(columns));
        let controls_start = footer_start.saturating_sub(control_rows).max(1);
        let max_height = (controls_start - 1).min(SCREEN_HEIGHT / 2);
        let width = game_columns.min(max_height * SCREEN_WIDTH / (SCREEN_HEIGHT / 2));
        let height = (width * (SCREEN_HEIGHT / 2)).div_ceil(SCREEN_WIDTH);
        Self {
            warning,
            columns,
            rows,
            split,
            focus,
            game_columns,
            explorer_column,
            footer_start,
            controls_start,
            compact_control_columns,
            width,
            height,
            previous: vec![u8::MAX; width * height],
            held: HeldButtons::default(),
            output: Vec::new(),
            clear: true,
        }
    }

    fn draw(&mut self, terminal: &mut Stdout, screen: &Screen) -> io::Result<()> {
        if screen.size != (self.columns as u16, self.rows as u16)
            || self.warning != screen.warning
            || (!self.split && self.focus != screen.focus)
        {
            *self = Self::new(screen.size, screen.warning.clone(), screen.focus);
        }
        self.output.clear();
        if self.clear {
            queue!(self.output, ResetColor, Clear(ClearType::All))?;
            if let Some(column) = self.explorer_column.filter(|&column| column > 0) {
                for row in 0..self.footer_start {
                    queue!(
                        self.output,
                        MoveTo((column - 1) as u16, row as u16),
                        Print('│')
                    )?;
                }
            }
        }
        if self.footer_start > 0 && (self.clear || self.focus != screen.focus) {
            if self.game_columns > 0 {
                let title = &"Game Boy"[..self.game_columns.min("Game Boy".len())];
                draw_label(&mut self.output, 0, 0, title, screen.focus == Pane::GameBoy)?;
            }
            if let Some(column) = self.explorer_column {
                let title = &"Explorer"[..(self.columns - column).min("Explorer".len())];
                draw_label(
                    &mut self.output,
                    column,
                    0,
                    title,
                    screen.focus == Pane::Explorer,
                )?;
            }
            self.focus = screen.focus;
        }
        if self.clear {
            let footer = self.warning.as_deref().into_iter().chain([SHORTCUTS]);
            for (row, controls) in (self.footer_start..self.rows).zip(footer) {
                // Avoid wrapping on the last row of the terminal.
                let text: String = controls
                    .chars()
                    .take(self.columns.saturating_sub(1))
                    .collect();
                queue!(self.output, MoveTo(0, row as u16), Print(text))?;
            }
        }

        let held = screen.held;
        let control_width = self
            .compact_control_columns
            .map_or(CONTROL_COLUMNS, |columns| columns * COMPACT_CONTROL_WIDTH);
        let control_left = self.game_columns.saturating_sub(control_width) / 2;
        for (index, control) in CONTROLS.into_iter().enumerate() {
            let (column, row, label) = if let Some(columns) = self.compact_control_columns {
                (
                    (index % columns) * COMPACT_CONTROL_WIDTH,
                    index / columns,
                    control.compact_label.unwrap_or(control.label),
                )
            } else {
                (control.column, control.row, control.label)
            };
            let x = control_left + column;
            let y = self.controls_start + row;
            if x >= self.game_columns
                || y >= self.footer_start
                || (!self.clear && held[index] == self.held[index])
            {
                continue;
            }
            let label = &label[..label.len().min(self.game_columns - x)];
            draw_label(&mut self.output, x, y, label, held[index])?;
        }
        self.held = held;
        self.clear = false;

        let framebuffer = &screen.pixels;
        let left = (self.game_columns - self.width) / 2;
        let top = 1 + (self.controls_start - 1 - self.height) / 2;
        let mut foreground = None;
        let mut background = None;
        for row in 0..self.height {
            let bottom_pixels = (row * 2 + 1) * SCREEN_HEIGHT / (2 * self.height) * SCREEN_WIDTH;
            let top_pixels = row * SCREEN_HEIGHT / self.height * SCREEN_WIDTH;
            let mut positioned = false;
            for column in 0..self.width {
                let x = column * SCREEN_WIDTH / self.width;
                let upper = framebuffer[top_pixels + x];
                let lower = framebuffer[bottom_pixels + x];
                let previous = &mut self.previous[row * self.width + column];
                let pair = (upper << 2) | lower;
                if *previous == pair {
                    positioned = false;
                    continue;
                }

                *previous = pair;
                if !positioned {
                    queue!(
                        self.output,
                        MoveTo((left + column) as u16, (top + row) as u16)
                    )?;
                    positioned = true;
                }
                if foreground != Some(upper) {
                    queue!(self.output, SetForegroundColor(shade(upper)))?;
                    foreground = Some(upper);
                }
                if background != Some(lower) {
                    queue!(self.output, SetBackgroundColor(shade(lower)))?;
                    background = Some(lower);
                }
                self.output.extend_from_slice("▀".as_bytes());
            }
        }

        if !self.output.is_empty() {
            queue!(self.output, ResetColor)?;
            terminal.write_all(&self.output)?;
            terminal.flush()?;
        }
        Ok(())
    }
}

fn draw_label(
    output: &mut Vec<u8>,
    x: usize,
    y: usize,
    label: &str,
    highlighted: bool,
) -> io::Result<()> {
    queue!(output, MoveTo(x as u16, y as u16))?;
    if highlighted {
        queue!(
            output,
            SetAttribute(Attribute::Reverse),
            Print(label),
            SetAttribute(Attribute::NoReverse)
        )
    } else {
        queue!(output, Print(label))
    }
}

fn shade(level: u8) -> Color {
    let luminance = dmg_luminance(level);
    Color::Rgb {
        r: luminance,
        g: luminance,
        b: luminance,
    }
}
