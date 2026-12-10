use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Widget};

use super::{Control, Pane, Screen};
use crate::{SCREEN_HEIGHT, SCREEN_WIDTH, dmg_luminance};

mod controls;

const PEACH: Color = Color::Rgb(250, 179, 135);
const INACTIVE: Color = Color::Rgb(166, 173, 200);
const TEXT: Color = Color::Rgb(205, 214, 244);
const KEY: Color = Color::Rgb(137, 180, 250);
const WARNING: Color = Color::Rgb(243, 139, 168);

const MIN_SPLIT_WIDTH: u16 = 76;
const MIN_SPLIT_HEIGHT: u16 = 20;
const MIN_GAME_WIDTH: u16 = 24;
const MIN_GAME_HEIGHT: u16 = 14;
const MIN_LCD_ROWS: u16 = 8;
const COMPACT_CONTROL_ROWS: u16 = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum View {
    Split,
    Game,
    Screen,
}

impl View {
    pub(super) fn for_size(width: u16, height: u16) -> Self {
        if width < MIN_GAME_WIDTH || height < MIN_GAME_HEIGHT {
            Self::Screen
        } else if width >= MIN_SPLIT_WIDTH && height >= MIN_SPLIT_HEIGHT {
            Self::Split
        } else {
            Self::Game
        }
    }
}

pub(super) fn draw(frame: &mut Frame, screen: &Screen) {
    let window = frame.area();
    let view = View::for_size(window.width, window.height);
    if view == View::Screen {
        frame.render_widget(Lcd(&screen.pixels), window);
        return;
    }

    let split = view == View::Split;
    let footer = hints(window.width, split, screen.warning.as_deref());
    let mut body = window;
    body.height -= footer.len() as u16;
    let mut game = body;
    if split {
        game.width = (body.width - 1) / 2;
        let explorer = Rect::new(
            game.right() + 1,
            body.y,
            body.width - game.width - 1,
            body.height,
        );
        frame.render_widget(pane("Explorer", screen.focus == Pane::Explorer), explorer);
    }

    let game_pane = pane("Game Boy", !split || screen.focus == Pane::GameBoy);
    let mut lcd = game_pane.inner(game);
    frame.render_widget(game_pane, game);
    let control_rows =
        if lcd.height >= controls::HEIGHT + MIN_LCD_ROWS && lcd.width >= controls::WIDTH {
            controls::HEIGHT
        } else {
            COMPACT_CONTROL_ROWS
        };
    lcd.height -= control_rows;
    frame.render_widget(Lcd(&screen.pixels), lcd);
    frame.render_widget(
        controls::Controller(&screen.held),
        Rect::new(lcd.x, lcd.bottom(), lcd.width, control_rows),
    );

    let footer_y = body.bottom();
    for (offset, line) in footer.into_iter().enumerate() {
        frame.render_widget(
            line,
            Rect::new(window.x, footer_y + offset as u16, window.width - 1, 1),
        );
    }
}

fn pane(title: &'static str, focused: bool) -> Block<'static> {
    let color = if focused { PEACH } else { INACTIVE };
    let style = Style::new().fg(color);
    let title_style = if focused {
        style.add_modifier(Modifier::BOLD)
    } else {
        style
    };
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(style)
        .title(Span::styled(format!(" {title} "), title_style))
}

fn hints(width: u16, split: bool, warning: Option<&str>) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    if let Some(warning) = warning {
        lines.push(Line::styled(warning, Style::new().fg(WARNING)));
    }
    let mut shortcuts = Vec::new();
    if split {
        shortcuts.push(("Tab/Shift+Tab".to_owned(), "Focus"));
    }
    shortcuts.push(("Esc/Ctrl+C".to_owned(), "Quit"));
    append_hints(&mut lines, width - 1, shortcuts);
    append_hints(
        &mut lines,
        width - 1,
        Control::ALL.iter().filter_map(|control| control.hint()),
    );
    lines
}

fn append_hints<'a>(
    lines: &mut Vec<Line<'a>>,
    width: u16,
    hints: impl IntoIterator<Item = (String, &'static str)>,
) {
    let mut line = Line::default();
    for (key, action) in hints {
        if line.width() != 0 && line.width() + key.len() + action.len() + 3 > usize::from(width) {
            lines.push(std::mem::take(&mut line));
        }
        if line.width() != 0 {
            line.spans.push(Span::raw("  "));
        }
        line.spans.extend([
            Span::styled(key, Style::new().fg(KEY)),
            Span::styled(format!(" {action}"), Style::new().fg(TEXT)),
        ]);
    }
    if line.width() != 0 {
        lines.push(line);
    }
}

struct Lcd<'a>(&'a [u8; SCREEN_WIDTH * SCREEN_HEIGHT]);

impl Widget for Lcd<'_> {
    fn render(self, area: Rect, buffer: &mut Buffer) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let (max_width, max_height) = (usize::from(area.width), usize::from(area.height));
        let width = max_width
            .min(max_height * SCREEN_WIDTH / (SCREEN_HEIGHT / 2))
            .min(SCREEN_WIDTH);
        let height = (width * (SCREEN_HEIGHT / 2)).div_ceil(SCREEN_WIDTH);
        let left = area.x + ((max_width - width) / 2) as u16;
        let top = area.y + ((max_height - height) / 2) as u16;
        for row in 0..height {
            let upper = row * SCREEN_HEIGHT / height * SCREEN_WIDTH;
            let lower = (2 * row + 1) * SCREEN_HEIGHT / (2 * height) * SCREEN_WIDTH;
            for column in 0..width {
                let x = column * SCREEN_WIDTH / width;
                buffer[(left + column as u16, top + row as u16)]
                    .set_symbol("▀")
                    .set_fg(shade(self.0[upper + x]))
                    .set_bg(shade(self.0[lower + x]));
            }
        }
    }
}

fn shade(level: u8) -> Color {
    let gray = dmg_luminance(level);
    Color::Rgb(gray, gray, gray)
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;

    #[test]
    fn a_small_terminal_draws_only_the_grayscale_lcd() {
        let mut terminal = Terminal::new(TestBackend::new(22, 8)).unwrap();
        let screen = Screen {
            pixels: [2; SCREEN_WIDTH * SCREEN_HEIGHT],
            warning: Some("Sound unavailable".into()),
            held: Default::default(),
            focus: Pane::Explorer,
        };
        terminal.draw(|frame| draw(frame, &screen)).unwrap();
        let buffer = terminal.backend().buffer();
        let gray = Color::Rgb(85, 85, 85);
        let mut pixels = 0;
        for cell in buffer.content() {
            if cell.symbol() == "▀" {
                assert_eq!((cell.fg, cell.bg), (gray, gray));
                pixels += 1;
            } else {
                assert_eq!(cell.symbol(), " ");
            }
        }
        assert_eq!(pixels, 17 * 8);
    }
}
