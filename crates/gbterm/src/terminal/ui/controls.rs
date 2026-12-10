use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::Widget;

use super::super::{Control, HeldButtons};

pub(super) const WIDTH: u16 = 34;
pub(super) const HEIGHT: u16 = 8;
const PIXEL_COLUMNS: usize = WIDTH as usize;
const PIXEL_ROWS: usize = 2 * HEIGHT as usize;

// Bitmap pixels are highlight (h), face (f), edge (s), shadow (.), or transparent.
const DPAD: &[&str] = &[
    "    hhh    ",
    "   hfffs   ",
    "   hfffs   ",
    "hhhfffffsss",
    "hfffffffffs",
    "hfffffffffs",
    "sssfffffsss",
    "   sfffs   ",
    "   sfffs   ",
    "    sss    ",
    "    ...    ",
];
const CAP: &[&str] = &[
    "   hhh   ",
    " hhhfffs ",
    "hfffffffs",
    "hfffffffs",
    "sfffffffs",
    " sffffs. ",
    "  ssss.. ",
    "   ....  ",
];
const BAR: &[&str] = &["   hhh ", " hffffs", " ssss  "];

struct Surface {
    highlight: Color,
    face: Color,
    edge: Color,
    shadow: Color,
    pressed: Color,
}

const CHARCOAL: Surface = Surface {
    highlight: Color::Rgb(147, 153, 178),
    face: Color::Rgb(83, 87, 108),
    edge: Color::Rgb(54, 57, 76),
    shadow: Color::Rgb(38, 40, 56),
    pressed: Color::Rgb(169, 171, 194),
};
const BURGUNDY: Surface = Surface {
    highlight: Color::Rgb(237, 163, 191),
    face: Color::Rgb(164, 70, 112),
    edge: Color::Rgb(102, 44, 72),
    shadow: Color::Rgb(57, 32, 56),
    pressed: Color::Rgb(207, 110, 151),
};
const SLATE: Surface = Surface {
    highlight: Color::Rgb(175, 181, 204),
    face: Color::Rgb(111, 120, 146),
    edge: Color::Rgb(67, 73, 96),
    shadow: Color::Rgb(45, 48, 67),
    pressed: Color::Rgb(173, 178, 201),
};

impl Surface {
    fn pixel(&self, shade: u8, pressed: bool) -> Color {
        match (shade, pressed) {
            (b'h', false) => self.highlight,
            (b'h', true) => self.face,
            (b'f', false) => self.face,
            (b'f', true) => self.pressed,
            (b's', _) => self.edge,
            (b'.', false) => self.shadow,
            _ => Color::Reset,
        }
    }
}

pub(super) struct Controller<'a>(pub &'a HeldButtons);

impl Widget for Controller<'_> {
    fn render(self, area: Rect, buffer: &mut Buffer) {
        let (columns, rows) = (area.width.min(WIDTH), area.height.min(HEIGHT));
        let mut pixels = [[Color::Reset; PIXEL_COLUMNS]; PIXEL_ROWS];
        for (y, row) in DPAD.iter().enumerate() {
            for (x, pixel) in row.bytes().enumerate() {
                let direction = match (x, y) {
                    (_, 0..=2) => Some(Control::Up),
                    (_, 7..) => Some(Control::Down),
                    (0..=2, _) => Some(Control::Left),
                    (8.., _) => Some(Control::Right),
                    _ => None,
                };
                let pressed = direction.is_some_and(|direction| direction.held(self.0));
                pixels[y + 1][x + 1] = CHARCOAL.pixel(pixel, pressed);
            }
        }
        for (control, origin, bitmap, surface) in [
            (Control::A, (25, 0), CAP, &BURGUNDY),
            (Control::B, (15, 3), CAP, &BURGUNDY),
            (Control::Select, (9, 12), BAR, &SLATE),
            (Control::Start, (20, 12), BAR, &SLATE),
        ] {
            let pressed = control.held(self.0);
            let (left, top) = (origin.0, origin.1 + usize::from(pressed));
            for (y, row) in bitmap.iter().enumerate() {
                for (x, pixel) in row.bytes().enumerate() {
                    let color = surface.pixel(pixel, pressed);
                    if color != Color::Reset {
                        pixels[top + y][left + x] = color;
                    }
                }
            }
        }

        let left = area.x + (area.width - columns) / 2;
        let top = area.y + (area.height - rows) / 2;
        // Sample the centers of the smaller pixel grid for the compact controller.
        let sample_row = |y| (2 * y + 1) * PIXEL_ROWS / (4 * usize::from(rows));
        for row in 0..rows {
            for column in 0..columns {
                let x = (2 * usize::from(column) + 1) * PIXEL_COLUMNS / (2 * usize::from(columns));
                let upper = pixels[sample_row(2 * usize::from(row))][x];
                let lower = pixels[sample_row(2 * usize::from(row) + 1)][x];
                let cell = &mut buffer[(left + column, top + row)];
                match (upper, lower) {
                    (Color::Reset, Color::Reset) => {}
                    (Color::Reset, lower) => {
                        cell.set_symbol("▄").set_fg(lower);
                    }
                    (upper, lower) => {
                        cell.set_symbol("▀").set_fg(upper).set_bg(lower);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_button_changes_the_full_and_compact_artwork() {
        for area in [Rect::new(0, 0, WIDTH, HEIGHT), Rect::new(0, 0, 22, 4)] {
            let mut idle = Buffer::empty(area);
            Controller(&HeldButtons::default()).render(area, &mut idle);
            for control in Control::ALL {
                let mut held = HeldButtons::default();
                held[control as usize] = true;
                let mut pressed = Buffer::empty(area);
                Controller(&held).render(area, &mut pressed);
                assert_ne!(
                    pressed,
                    idle,
                    "{:?} has no pressed state in {area:?}",
                    control.binding().0
                );
            }
        }
    }
}
