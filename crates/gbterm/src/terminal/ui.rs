use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType};

use super::{Control, Pane, Screen};
use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};

mod controls;
mod lcd;
mod raster;

use lcd::Lcd;

pub(super) use raster::CellAspect;
use raster::PixelSize;

const PEACH: Color = Color::Rgb(250, 179, 135);
const INACTIVE: Color = Color::Rgb(166, 173, 200);
const TEXT: Color = Color::Rgb(205, 214, 244);
const KEY: Color = Color::Rgb(137, 180, 250);
const WARNING: Color = Color::Rgb(243, 139, 168);

const MIN_SPLIT_WIDTH: u16 = 80;
const MIN_SPLIT_HEIGHT: u16 = 22;
const MIN_GAME_WIDTH: u16 = 28;
const MIN_GAME_HEIGHT: u16 = 14;
const LCD_PROPORTION_WIDTH: usize = 36;
const LCD_PROPORTION_HEIGHT: usize = LCD_PROPORTION_WIDTH * SCREEN_HEIGHT / SCREEN_WIDTH;
const STACK_HEIGHT: usize = LCD_PROPORTION_HEIGHT + 2 + controls::ART.height;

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

pub(super) fn draw(frame: &mut Frame, screen: &Screen, cell: CellAspect) {
    let window = frame.area();
    let view = View::for_size(window.width, window.height);
    if view == View::Screen {
        frame.render_widget(Lcd(&screen.pixels, cell), window);
        return;
    }

    let split = view == View::Split;
    let footer = hints(window.width, split, screen.warning.as_deref());
    let mut body = window;
    body.height -= footer.len() as u16;
    let mut game = body;
    if split {
        game.width = (u32::from(body.width - 1) * 55 / 100) as u16;
        let explorer = Rect::new(
            game.right() + 1,
            body.y,
            body.width - game.width - 1,
            body.height,
        );
        frame.render_widget(pane("Explorer", screen.focus == Pane::Explorer), explorer);
    }

    let game_pane = pane("Game Boy", !split || screen.focus == Pane::GameBoy);
    let content = game_pane.inner(game);
    frame.render_widget(game_pane, game);
    let (lcd, controller) = game_sections(content, cell);
    frame.render_widget(Lcd(&screen.pixels, cell), lcd);
    frame.render_widget(controls::Controller(&screen.held, cell), controller);

    let footer_y = body.bottom();
    for (offset, line) in footer.into_iter().enumerate() {
        frame.render_widget(
            line,
            Rect::new(window.x, footer_y + offset as u16, window.width - 1, 1),
        );
    }
}

fn game_sections(content: Rect, cell: CellAspect) -> (Rect, Rect) {
    // Fit a fixed-shape stack first so the LCD and controls grow together.
    let stack_pixels = PixelSize {
        width: controls::ART.width,
        height: STACK_HEIGHT,
    }
    .fit(content, cell, false);
    let stack = stack_pixels.centered(content);
    let controls_height =
        (stack_pixels.height * controls::ART.height / STACK_HEIGHT).div_ceil(2) as u16;
    let lcd_width = (stack_pixels.width * LCD_PROPORTION_WIDTH / controls::ART.width).max(1) as u16;
    let lcd = Rect::new(
        stack.x + (stack.width - lcd_width) / 2,
        stack.y,
        lcd_width,
        stack.height.saturating_sub(controls_height + 1),
    );
    let controls = Rect::new(
        stack.x,
        stack.bottom() - controls_height,
        stack.width,
        controls_height,
    );
    (lcd, controls)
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
        terminal
            .draw(|frame| draw(frame, &screen, CellAspect::default()))
            .unwrap();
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
        assert_eq!(pixels, 18 * 8);
    }

    #[test]
    fn resizing_hides_explorer_before_controls_and_keeps_controls_wider_than_the_lcd() {
        let mut screen = Screen {
            pixels: [2; SCREEN_WIDTH * SCREEN_HEIGHT],
            warning: None,
            held: Default::default(),
            focus: Pane::GameBoy,
        };
        for (width, height, has_explorer, has_controls) in [
            (80, 24, true, true),
            (160, 60, true, true),
            (40, 24, false, true),
            (22, 24, false, false),
            (80, 10, false, false),
        ] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| draw(frame, &screen, CellAspect::default()))
                .unwrap();
            let buffer = terminal.backend().buffer();
            let title_row = (0..width)
                .map(|x| buffer[(x, 0)].symbol())
                .collect::<String>();
            assert_eq!(
                title_row.contains("Explorer"),
                has_explorer,
                "at {width}×{height}"
            );

            let mut lcd_bounds = None;
            let mut controls_bounds = None;
            for y in 0..height {
                for x in 0..width {
                    let cell = &buffer[(x, y)];
                    if matches!(cell.symbol(), "▀" | "▄") {
                        let bounds = if cell.fg == Color::Rgb(85, 85, 85) {
                            &mut lcd_bounds
                        } else {
                            &mut controls_bounds
                        };
                        let (left, right, top, bottom) = bounds.get_or_insert((x, x, y, y));
                        *left = (*left).min(x);
                        *right = (*right).max(x);
                        *top = (*top).min(y);
                        *bottom = (*bottom).max(y);
                    }
                }
            }
            let (lcd_left, lcd_right, _, lcd_bottom) = lcd_bounds.unwrap();
            assert_eq!(
                controls_bounds.is_some(),
                has_controls,
                "at {width}×{height}"
            );
            if let Some((controls_left, controls_right, controls_top, _)) = controls_bounds {
                assert!(controls_top > lcd_bottom, "controls touch the LCD");
                assert!(controls_right - controls_left > lcd_right - lcd_left);

                let resting = buffer.clone();
                screen.held[Control::A as usize] = true;
                terminal
                    .draw(|frame| draw(frame, &screen, CellAspect::default()))
                    .unwrap();
                screen.held[Control::A as usize] = false;
                let pressed = terminal.backend().buffer();
                let changed = (0..width)
                    .filter(|&x| (controls_top..height).any(|y| pressed[(x, y)] != resting[(x, y)]))
                    .collect::<Vec<_>>();
                let cap_width = changed.last().unwrap() - changed.first().unwrap() + 1;
                let lcd_width = lcd_right - lcd_left + 1;
                assert!(
                    10 * cap_width <= 3 * lcd_width,
                    "A cap is {cap_width} columns wide for a {lcd_width}-column LCD at {width}×{height}",
                );
            }
        }
    }

    #[test]
    fn split_view_retains_thin_game_text_at_eighty_by_twenty_four() {
        let mut screen = Screen {
            pixels: [0; SCREEN_WIDTH * SCREEN_HEIGHT],
            warning: None,
            held: Default::default(),
            focus: Pane::GameBoy,
        };
        // An eight-pixel F with the two-pixel strokes of a small game font.
        for y in 52..60 {
            for x in 34..42 {
                if x < 36 || y < 54 || (y >= 58 && x < 40) {
                    screen.pixels[y * SCREEN_WIDTH + x] = 3;
                }
            }
        }
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| draw(frame, &screen, CellAspect::default()))
            .unwrap();
        let black = Color::Rgb(0, 0, 0);
        let ink = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .filter(|cell| cell.fg == black || cell.bg == black)
            .count();
        assert!(
            ink >= 2,
            "the glyph retained only {ink} terminal cells of ink"
        );
        assert!(
            terminal.backend().buffer().content().iter().all(|cell| {
                cell.symbol()
                    .chars()
                    .all(|glyph| !('\u{2800}'..='\u{28ff}').contains(&glyph))
            }),
            "the LCD uses stippled Braille glyphs for thin strokes",
        );
    }
}
