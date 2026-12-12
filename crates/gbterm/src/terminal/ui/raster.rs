use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::terminal) struct CellAspect {
    width: u64,
    height: u64,
}

impl Default for CellAspect {
    fn default() -> Self {
        Self {
            width: 1,
            height: 1,
        }
    }
}

impl CellAspect {
    pub(in crate::terminal) fn from_window(size: crossterm::terminal::WindowSize) -> Self {
        // One half-block is one cell wide and half a cell high.
        let width = 2 * u64::from(size.width) * u64::from(size.rows);
        let height = u64::from(size.height) * u64::from(size.columns);
        if width == 0 || height == 0 {
            return Self::default();
        }
        let common = gcd(width, height);
        Self {
            width: width / common,
            height: height / common,
        }
    }
}

fn gcd(mut first: u64, mut second: u64) -> u64 {
    while second != 0 {
        (first, second) = (second, first % second);
    }
    first
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PixelSize {
    pub width: usize,
    pub height: usize,
}

impl PixelSize {
    pub fn fit(self, area: Rect, cell: CellAspect, integer: bool) -> Self {
        self.fit_pixels(
            Self {
                width: usize::from(area.width),
                height: 2 * usize::from(area.height),
            },
            cell,
            integer,
        )
    }

    pub fn fit_pixels(self, available: Self, cell: CellAspect, integer: bool) -> Self {
        let width = available.width as u64;
        let height = available.height as u64;
        if width == 0 || height == 0 {
            return Self {
                width: 0,
                height: 0,
            };
        }

        // The destination grid must cancel the physical aspect of a sample.
        let proportional_width = self.width as u64 * cell.height;
        let proportional_height = self.height as u64 * cell.width;
        let multiplier = (width / proportional_width).min(height / proportional_height);
        let (width, height) = if integer && multiplier > 0 {
            (
                proportional_width * multiplier,
                proportional_height * multiplier,
            )
        } else if width * proportional_height <= height * proportional_width {
            (
                width,
                (width * proportional_height + proportional_width / 2) / proportional_width,
            )
        } else {
            (
                (height * proportional_width + proportional_height / 2) / proportional_height,
                height,
            )
        };
        Self {
            width: width.max(1) as usize,
            height: height.max(1) as usize,
        }
    }

    pub fn centered(self, area: Rect) -> Rect {
        let columns = self.width as u16;
        let rows = self.height.div_ceil(2) as u16;
        Rect::new(
            area.x + (area.width - columns) / 2,
            area.y + (area.height - rows) / 2,
            columns,
            rows,
        )
    }

    pub fn draw(
        self,
        area: Rect,
        buffer: &mut Buffer,
        source: Self,
        color: impl Fn(usize, usize) -> Color,
    ) {
        let output = self.centered(area);
        for row in 0..usize::from(output.height) {
            let upper_y = nearest(2 * row, source.height, self.height);
            let lower_y = (2 * row + 1 < self.height)
                .then(|| nearest(2 * row + 1, source.height, self.height));
            for col in 0..self.width {
                let x = nearest(col, source.width, self.width);
                let upper = color(x, upper_y);
                let lower = lower_y.map_or(Color::Reset, |y| color(x, y));
                let cell = &mut buffer[(output.x + col as u16, output.y + row as u16)];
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

pub(super) fn nearest(position: usize, source: usize, target: usize) -> usize {
    // Map the center of the output pixel directly into the original image.
    ((2 * position as u64 + 1) * source as u64 / (2 * target as u64)) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    const LCD: PixelSize = PixelSize {
        width: 160,
        height: 144,
    };

    #[test]
    fn lcd_uses_whole_pixel_multiples_when_they_fit() {
        let area = Rect::new(0, 0, 350, 160);
        assert_eq!(
            LCD.fit(area, CellAspect::default(), true),
            PixelSize {
                width: 320,
                height: 288
            }
        );
    }

    #[test]
    fn lcd_fit_accounts_for_taller_terminal_cells() {
        let cell = CellAspect::from_window(crossterm::terminal::WindowSize {
            columns: 100,
            rows: 20,
            width: 800,
            height: 400,
        });
        // 22 columns at 8 px, 16 half-blocks at 10 px: 176×160 on the display.
        assert_eq!(
            LCD.fit(Rect::new(0, 0, 22, 8), cell, true),
            PixelSize {
                width: 22,
                height: 16
            }
        );
    }

    #[test]
    fn odd_lcd_height_draws_one_half_in_the_last_row_and_samples_source_directly() {
        let source = PixelSize {
            width: 5,
            height: 5,
        };
        let size = PixelSize {
            width: 3,
            height: 3,
        };
        let area = Rect::new(0, 0, 3, 2);
        let mut buffer = Buffer::empty(area);
        size.draw(area, &mut buffer, source, |x, y| {
            Color::Rgb(x as u8, y as u8, 0)
        });
        assert_eq!(buffer[(2, 0)].fg, Color::Rgb(4, 0, 0));
        assert_eq!(buffer[(2, 0)].bg, Color::Rgb(4, 2, 0));
        assert_eq!(buffer[(2, 1)].fg, Color::Rgb(4, 4, 0));
        assert_eq!(buffer[(2, 1)].bg, Color::Reset);
    }
}
