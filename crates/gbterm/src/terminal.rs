use std::io::{self, IsTerminal, Stdout, Write};
use std::time::{Duration, Instant};

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{
    self, DisableFocusChange, EnableFocusChange, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use crossterm::style::{
    Color, Print, ResetColor, SetBackgroundColor, SetForegroundColor, force_color_output,
};
use crossterm::terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{execute, queue};
use gb_core::gameboy::GameBoy;
use gb_core::joypad::Button;
use rustix::event::{PollFd, PollFlags, Timespec, poll};

use crate::{SCREEN_HEIGHT, SCREEN_WIDTH, dmg_luminance};

const DMG_CLOCK_HZ: u128 = 4_194_304;
const NANOS_PER_SECOND: u128 = 1_000_000_000;
const FRAME_CYCLES: u128 = 70_224;
const INPUT_POLL_CYCLES: u128 = DMG_CLOCK_HZ / 250;

const KEYBOARD_FLAGS: KeyboardEnhancementFlags =
    KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
        .union(KeyboardEnhancementFlags::REPORT_EVENT_TYPES)
        .union(KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES);
const CONTROLS: [&str; 2] = [
    "Arrows Move  X A  Z B  Enter Start",
    "Backspace Select  Esc / Ctrl-C Quit",
];
const BUTTONS: [Button; 8] = [
    Button::Right,
    Button::Left,
    Button::Up,
    Button::Down,
    Button::A,
    Button::B,
    Button::Start,
    Button::Select,
];

pub fn play(game: &mut GameBoy) -> io::Result<()> {
    let mut session = Session::enter()?;
    let (columns, rows) = terminal::size()?;
    let mut display = Display::new(columns, rows);
    let mut needs_redraw = true;
    let clock = Instant::now();
    let mut cycles = 0;
    let mut discarded_cycles = 0;

    loop {
        // Stay anchored to one clock and discard backlog beyond one frame so a
        // slow terminal or a suspended process does not cause fast-forward.
        let elapsed_cycles =
            clock.elapsed().as_nanos() * DMG_CLOCK_HZ / NANOS_PER_SECOND - discarded_cycles;
        let target_cycles = elapsed_cycles.min(cycles + FRAME_CYCLES);
        discarded_cycles += elapsed_cycles - target_cycles;
        while cycles < target_cycles {
            cycles += u128::from(game.step());
            needs_redraw |= game.take_frame_ready();
        }

        if needs_redraw {
            display.draw(&mut session.output, game.framebuffer())?;
            needs_redraw = false;
        }

        let next_poll =
            (cycles + discarded_cycles + INPUT_POLL_CYCLES) * NANOS_PER_SECOND / DMG_CLOCK_HZ;
        let wait = next_poll.saturating_sub(clock.elapsed().as_nanos()) as u64;
        if !event::poll(Duration::from_nanos(wait))? {
            continue;
        }

        match event::read()? {
            Event::Key(key) if is_quit(key) => return Ok(()),
            Event::Key(key) => update_button(game, key),
            Event::FocusLost => {
                for button in BUTTONS {
                    game.release_button(button);
                }
            }
            Event::Resize(columns, rows) => {
                display = Display::new(columns, rows);
                needs_redraw = true;
            }
            _ => {}
        }
    }
}

fn is_quit(key: KeyEvent) -> bool {
    key.kind == KeyEventKind::Press
        && (key.code == KeyCode::Esc
            || (matches!(key.code, KeyCode::Char('c' | 'C'))
                && key.modifiers.contains(KeyModifiers::CONTROL)))
}

fn update_button(game: &mut GameBoy, key: KeyEvent) {
    let button = match key.code {
        KeyCode::Right => Button::Right,
        KeyCode::Left => Button::Left,
        KeyCode::Up => Button::Up,
        KeyCode::Down => Button::Down,
        KeyCode::Char('x' | 'X') => Button::A,
        KeyCode::Char('z' | 'Z') => Button::B,
        KeyCode::Enter => Button::Start,
        KeyCode::Backspace => Button::Select,
        _ => return,
    };

    match key.kind {
        KeyEventKind::Press => game.press_button(button),
        KeyEventKind::Release => game.release_button(button),
        KeyEventKind::Repeat => {}
    }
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
    columns: usize,
    rows: usize,
    width: usize,
    height: usize,
    previous: Vec<u8>,
    output: Vec<u8>,
    clear: bool,
}

impl Display {
    fn new(columns: u16, rows: u16) -> Self {
        let columns = usize::from(columns);
        let rows = usize::from(rows);
        let max_height = rows.saturating_sub(CONTROLS.len()).min(SCREEN_HEIGHT / 2);
        let width = columns.min(max_height * SCREEN_WIDTH / (SCREEN_HEIGHT / 2));
        let height = (width * (SCREEN_HEIGHT / 2)).div_ceil(SCREEN_WIDTH);
        Self {
            columns,
            rows,
            width,
            height,
            previous: vec![u8::MAX; width * height],
            output: Vec::new(),
            clear: true,
        }
    }

    fn draw(
        &mut self,
        terminal: &mut Stdout,
        framebuffer: &[u8; SCREEN_WIDTH * SCREEN_HEIGHT],
    ) -> io::Result<()> {
        self.output.clear();
        let controls_start = self.rows.saturating_sub(CONTROLS.len());
        if self.clear {
            queue!(self.output, ResetColor, Clear(ClearType::All))?;
            for (row, controls) in (controls_start..self.rows).zip(CONTROLS) {
                // Avoid wrapping on the last row of the terminal.
                let length = controls.len().min(self.columns.saturating_sub(1));
                queue!(
                    self.output,
                    MoveTo(0, row as u16),
                    Print(&controls[..length])
                )?;
            }
            self.clear = false;
        }

        let left = (self.columns - self.width) / 2;
        let top = (controls_start - self.height) / 2;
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

fn shade(level: u8) -> Color {
    let luminance = dmg_luminance(level);
    Color::Rgb {
        r: luminance,
        g: luminance,
        b: luminance,
    }
}
