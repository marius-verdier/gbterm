use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::Widget;

use super::super::{Control, HeldButtons};
use super::raster::{CellAspect, PixelSize};

pub(super) const ART: PixelSize = PixelSize {
    width: 44,
    height: 23,
};

// Bitmap pixels are highlight (h), face (f), edge (s), shadow (.), or transparent.
const DPAD: &[&str] = &[
    "      hhh      ",
    "     hhffs     ",
    "     hfffs     ",
    "     hfffs     ",
    "     hfffs     ",
    " hhhhfffffssss ",
    "hhffffffffffffs",
    "hfffffffffffffs",
    "hfffffffffffffs",
    "sssssfffffsssss",
    "     sfffs     ",
    "     sfffs     ",
    "     sfffs     ",
    "     sssss     ",
    "      ...      ",
];
const CAP: &[&str] = &[
    "     hhh     ",
    "   hhhhffs   ",
    "  hhffffffs  ",
    " hfffffffffs ",
    "hfffffffffffs",
    "hfffffffffffs",
    "sfffffffffffs",
    " sffffffffss ",
    "  ssssssss.. ",
    "   ........  ",
];
const BAR: &[&str] = &[
    "     hhhh  ",
    "   hhfffs  ",
    " hhffffs   ",
    " sfffs.    ",
    "  sss.     ",
];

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

pub(super) struct Controller<'a>(pub &'a HeldButtons, pub CellAspect);

impl Widget for Controller<'_> {
    fn render(self, area: Rect, buffer: &mut Buffer) {
        let mut pixels = [[Color::Reset; ART.width]; ART.height];
        for (y, row) in DPAD.iter().enumerate() {
            for (x, pixel) in row.bytes().enumerate() {
                let direction = match (x, y) {
                    (_, 0..=4) => Some(Control::Up),
                    (_, 10..) => Some(Control::Down),
                    (0..=4, _) => Some(Control::Left),
                    (10.., _) => Some(Control::Right),
                    _ => None,
                };
                let pressed = direction.is_some_and(|direction| direction.held(self.0));
                pixels[y + 2][x + 1] = CHARCOAL.pixel(pixel, pressed);
            }
        }
        for (control, origin, bitmap, surface) in [
            (Control::A, (31, 0), CAP, &BURGUNDY),
            (Control::B, (17, 5), CAP, &BURGUNDY),
            (Control::Select, (11, 17), BAR, &SLATE),
            (Control::Start, (25, 17), BAR, &SLATE),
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

        ART.fit(area, self.1, false)
            .draw(area, buffer, ART, |x, y| pixels[y][x]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_button_changes_the_full_and_compact_artwork() {
        for area in [Rect::new(0, 0, 41, 10), Rect::new(0, 0, 22, 4)] {
            let mut idle = Buffer::empty(area);
            Controller(&HeldButtons::default(), CellAspect::default()).render(area, &mut idle);
            for control in Control::ALL {
                let mut held = HeldButtons::default();
                held[control as usize] = true;
                let mut pressed = Buffer::empty(area);
                Controller(&held, CellAspect::default()).render(area, &mut pressed);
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
