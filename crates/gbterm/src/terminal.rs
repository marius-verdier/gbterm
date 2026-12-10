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
const SHORTCUTS: &[&str] = &["Tab/Shift+Tab Focus", "Esc/Ctrl-C Quit"];
const MIN_PANE_COLUMNS: usize = 36;
const CONTROL_COLUMNS: usize = 32;
const CONTROL_ROWS: usize = 4;
const MIN_BEZEL_SCREEN_ROWS: usize = 12;
const COMPACT_CONTROL_WIDTH: usize = 5;
const MIN_COMPACT_SCREEN_ROWS: usize = 2;

struct Control {
    key: KeyCode,
    button: Button,
    label: &'static str,
    compact_label: &'static str,
    hint: Option<&'static str>,
    column: usize,
    row: usize,
}

impl Control {
    fn key_hint(&self) -> Option<String> {
        let button = self.hint?;
        let key = match self.key {
            KeyCode::Up => "Arrows".to_owned(),
            KeyCode::Backspace => "Backspace".to_owned(),
            KeyCode::Enter => "Enter".to_owned(),
            KeyCode::Char(key) => key.to_ascii_uppercase().to_string(),
            key => key.to_string(),
        };
        Some(format!("{key} {button}"))
    }
}

const CONTROLS: [Control; 8] = [
    Control {
        key: KeyCode::Up,
        button: Button::Up,
        label: "▲",
        compact_label: "▲",
        hint: Some("D-pad"),
        column: 5,
        row: 0,
    },
    Control {
        key: KeyCode::Char('x'),
        button: Button::A,
        label: "(A)",
        compact_label: "(A)",
        hint: Some("A"),
        column: 25,
        row: 0,
    },
    Control {
        key: KeyCode::Left,
        button: Button::Left,
        label: "◀",
        compact_label: "◀",
        hint: None,
        column: 4,
        row: 1,
    },
    Control {
        key: KeyCode::Down,
        button: Button::Down,
        label: "▼",
        compact_label: "▼",
        hint: None,
        column: 5,
        row: 2,
    },
    Control {
        key: KeyCode::Right,
        button: Button::Right,
        label: "▶",
        compact_label: "▶",
        hint: None,
        column: 6,
        row: 1,
    },
    Control {
        key: KeyCode::Char('z'),
        button: Button::B,
        label: "(B)",
        compact_label: "(B)",
        hint: Some("B"),
        column: 20,
        row: 1,
    },
    Control {
        key: KeyCode::Backspace,
        button: Button::Select,
        label: "[Select]",
        compact_label: "Sel",
        hint: Some("Select"),
        column: 8,
        row: 3,
    },
    Control {
        key: KeyCode::Enter,
        button: Button::Start,
        label: "[Start]",
        compact_label: "Start",
        hint: Some("Start"),
        column: 18,
        row: 3,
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

#[derive(Clone, Copy)]
struct Area {
    left: usize,
    top: usize,
    width: usize,
    height: usize,
}

impl Area {
    fn has_border(self) -> bool {
        self.width >= 3 && self.height >= 3
    }

    fn inside(self) -> Self {
        if self.has_border() {
            Self {
                left: self.left + 1,
                top: self.top + 1,
                width: self.width - 2,
                height: self.height - 2,
            }
        } else {
            Self {
                top: self.top + 1,
                height: self.height.saturating_sub(1),
                ..self
            }
        }
    }
}

#[derive(Clone, Copy)]
struct GameLayout {
    pane: Area,
    screen: Area,
    controls_top: usize,
    compact_columns: Option<usize>,
}

impl GameLayout {
    fn new(pane: Area) -> Self {
        let content = pane.inside();
        let has_bezel = content.width >= CONTROL_COLUMNS
            && content.height >= CONTROL_ROWS + 2 + MIN_BEZEL_SCREEN_ROWS;
        let compact_columns =
            (!has_bezel).then(|| (content.width / COMPACT_CONTROL_WIDTH).clamp(1, CONTROLS.len()));
        let control_rows =
            compact_columns.map_or(CONTROL_ROWS, |columns| CONTROLS.len().div_ceil(columns));
        let control_rows = control_rows.min(content.height.saturating_sub(MIN_COMPACT_SCREEN_ROWS));
        let screen_rows = content.height - control_rows;
        let bezel_margin = 2 * usize::from(has_bezel);
        let max_height = screen_rows
            .saturating_sub(bezel_margin)
            .min(SCREEN_HEIGHT / 2);
        let width = content
            .width
            .saturating_sub(bezel_margin)
            .min(max_height * SCREEN_WIDTH / (SCREEN_HEIGHT / 2));
        let height = (width * (SCREEN_HEIGHT / 2)).div_ceil(SCREEN_WIDTH);
        let screen = Area {
            left: content.left + (content.width - width) / 2,
            top: content.top + (screen_rows - height) / 2,
            width,
            height,
        };
        Self {
            pane,
            screen,
            controls_top: content.top + screen_rows,
            compact_columns,
        }
    }

    fn draw_controls(
        self,
        output: &mut Vec<u8>,
        held: HeldButtons,
        previous: HeldButtons,
        clear: bool,
    ) -> io::Result<()> {
        let content = self.pane.inside();
        let control_width = self
            .compact_columns
            .map_or(CONTROL_COLUMNS, |columns| columns * COMPACT_CONTROL_WIDTH);
        let control_left = content.left + content.width.saturating_sub(control_width) / 2;
        if clear && self.compact_columns.is_none() {
            let screen = self.screen;
            let bezel = Area {
                left: screen.left - 1,
                top: screen.top - 1,
                width: screen.width + 2,
                height: screen.height + 2,
            };
            draw_border(output, bezel, "", Border::Bezel)?;
            draw_label(output, control_left + 5, self.controls_top + 1, "╋", false)?;
        }
        for (index, control) in CONTROLS.into_iter().enumerate() {
            let (column, row, label) = if let Some(columns) = self.compact_columns {
                (
                    (index % columns) * COMPACT_CONTROL_WIDTH,
                    index / columns,
                    control.compact_label,
                )
            } else {
                (control.column, control.row, control.label)
            };
            let x = control_left + column;
            let y = self.controls_top + row;
            let right = content.left + content.width;
            if x >= right
                || y >= content.top + content.height
                || (!clear && held[index] == previous[index])
            {
                continue;
            }
            // These labels only contain ASCII or single-column controller glyphs.
            let label: String = label.chars().take(right - x).collect();
            draw_label(output, x, y, &label, held[index])?;
        }
        Ok(())
    }
}

struct Display {
    size: (u16, u16),
    warning: Option<Arc<str>>,
    split: bool,
    focus: Pane,
    game: Option<GameLayout>,
    explorer: Option<Area>,
    footer: Vec<String>,
    previous: Vec<u8>,
    held: HeldButtons,
    output: Vec<u8>,
    clear: bool,
}

impl Display {
    fn new(size: (u16, u16), warning: Option<Arc<str>>, focus: Pane) -> Self {
        let (columns, rows) = (usize::from(size.0), usize::from(size.1));
        let footer = footer_lines(columns, rows, warning.as_deref());
        let pane = Area {
            left: 0,
            top: 0,
            width: columns,
            height: rows - footer.len(),
        };
        let split = columns > MIN_PANE_COLUMNS * 2;
        let (game, explorer) = if split {
            let left = (columns - 1) / 2;
            (
                Some(GameLayout::new(Area {
                    width: left,
                    ..pane
                })),
                Some(Area {
                    left: left + 1,
                    width: columns - left - 1,
                    ..pane
                }),
            )
        } else {
            match focus {
                Pane::GameBoy => (Some(GameLayout::new(pane)), None),
                Pane::Explorer => (None, Some(pane)),
            }
        };
        let screen_cells = game.map_or(0, |game| game.screen.width * game.screen.height);
        Self {
            size,
            warning,
            split,
            focus,
            game,
            explorer,
            footer,
            previous: vec![u8::MAX; screen_cells],
            held: HeldButtons::default(),
            output: Vec::new(),
            clear: true,
        }
    }

    fn draw(&mut self, terminal: &mut Stdout, screen: &Screen) -> io::Result<()> {
        if screen.size != self.size
            || self.warning != screen.warning
            || (!self.split && self.focus != screen.focus)
        {
            *self = Self::new(screen.size, screen.warning.clone(), screen.focus);
        }
        self.output.clear();
        if self.clear {
            queue!(self.output, ResetColor, Clear(ClearType::All))?;
        }
        if self.clear || self.focus != screen.focus {
            if let Some(game) = self.game {
                draw_border(
                    &mut self.output,
                    game.pane,
                    "Game Boy",
                    Border::pane(screen.focus == Pane::GameBoy),
                )?;
            }
            if let Some(explorer) = self.explorer {
                draw_border(
                    &mut self.output,
                    explorer,
                    "Explorer",
                    Border::pane(screen.focus == Pane::Explorer),
                )?;
            }
            self.focus = screen.focus;
        }
        if self.clear {
            let footer_start = usize::from(self.size.1) - self.footer.len();
            for (row, text) in self.footer.iter().enumerate() {
                queue!(
                    self.output,
                    MoveTo(0, (footer_start + row) as u16),
                    Print(text)
                )?;
            }
        }
        if let Some(game) = self.game {
            game.draw_controls(&mut self.output, screen.held, self.held, self.clear)?;
            self.draw_framebuffer(game.screen, &screen.pixels)?;
        }
        self.held = screen.held;
        self.clear = false;

        if !self.output.is_empty() {
            queue!(self.output, ResetColor)?;
            terminal.write_all(&self.output)?;
            terminal.flush()?;
        }
        Ok(())
    }

    fn draw_framebuffer(
        &mut self,
        screen: Area,
        framebuffer: &[u8; SCREEN_WIDTH * SCREEN_HEIGHT],
    ) -> io::Result<()> {
        let mut foreground = None;
        let mut background = None;
        for row in 0..screen.height {
            let bottom_pixels = (row * 2 + 1) * SCREEN_HEIGHT / (2 * screen.height) * SCREEN_WIDTH;
            let top_pixels = row * SCREEN_HEIGHT / screen.height * SCREEN_WIDTH;
            let mut positioned = false;
            for column in 0..screen.width {
                let x = column * SCREEN_WIDTH / screen.width;
                let upper = framebuffer[top_pixels + x];
                let lower = framebuffer[bottom_pixels + x];
                let previous = &mut self.previous[row * screen.width + column];
                let pair = (upper << 2) | lower;
                if *previous == pair {
                    positioned = false;
                    continue;
                }

                *previous = pair;
                if !positioned {
                    queue!(
                        self.output,
                        MoveTo((screen.left + column) as u16, (screen.top + row) as u16)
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
        Ok(())
    }
}

fn footer_lines(columns: usize, rows: usize, warning: Option<&str>) -> Vec<String> {
    // Leave the last column free to avoid wrapping on the bottom row.
    let width = columns.saturating_sub(1);
    let mut footer = Vec::new();
    if let Some(warning) = warning {
        footer.push(warning.chars().take(width).collect());
    }
    append_footer_hints(&mut footer, width, SHORTCUTS.iter().copied());
    append_footer_hints(
        &mut footer,
        width,
        CONTROLS.iter().filter_map(Control::key_hint),
    );
    // Give the bordered pane enough height for at least one image row.
    footer.truncate((rows / 4).max(2).min(rows.saturating_sub(3)));
    footer
}

fn append_footer_hints(
    footer: &mut Vec<String>,
    width: usize,
    hints: impl IntoIterator<Item = impl AsRef<str>>,
) {
    let mut line = String::new();
    for hint in hints {
        let hint = hint.as_ref();
        if !line.is_empty() && line.len() + 2 + hint.len() > width {
            footer.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push_str("  ");
        }
        line.extend(hint.chars().take(width));
    }
    if !line.is_empty() {
        footer.push(line);
    }
}

enum Border {
    Focused,
    Inactive,
    Bezel,
}

impl Border {
    fn pane(focused: bool) -> Self {
        if focused {
            Self::Focused
        } else {
            Self::Inactive
        }
    }
}

fn draw_border(output: &mut Vec<u8>, area: Area, title: &str, border: Border) -> io::Result<()> {
    if area.width == 0 || area.height == 0 {
        return Ok(());
    }
    if !area.has_border() {
        let title = &title[..title.len().min(area.width)];
        return draw_label(
            output,
            area.left,
            area.top,
            title,
            matches!(border, Border::Focused),
        );
    }
    let [
        top_left,
        top_right,
        bottom_left,
        bottom_right,
        horizontal,
        vertical,
    ] = match border {
        Border::Focused => ['╔', '╗', '╚', '╝', '═', '║'],
        Border::Inactive => ['┌', '┐', '└', '┘', '─', '│'],
        Border::Bezel => ['╭', '╮', '╰', '╯', '─', '│'],
    };
    let inside = area.width - 2;
    let mut header = String::from(top_left);
    let title_width = title.len().min(inside.saturating_sub(3));
    let mut used = 0;
    if title_width > 0 {
        header.push(horizontal);
        header.push(' ');
        header.push_str(&title[..title_width]);
        header.push(' ');
        used = title_width + 3;
    }
    header.extend(std::iter::repeat_n(horizontal, inside - used));
    header.push(top_right);
    queue!(
        output,
        MoveTo(area.left as u16, area.top as u16),
        Print(header)
    )?;
    let right = area.left + area.width - 1;
    let bottom = area.top + area.height - 1;
    for row in area.top + 1..bottom {
        queue!(
            output,
            MoveTo(area.left as u16, row as u16),
            Print(vertical),
            MoveTo(right as u16, row as u16),
            Print(vertical),
        )?;
    }
    let footer: String = std::iter::once(bottom_left)
        .chain(std::iter::repeat_n(horizontal, inside))
        .chain(std::iter::once(bottom_right))
        .collect();
    queue!(
        output,
        MoveTo(area.left as u16, bottom as u16),
        Print(footer)
    )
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
