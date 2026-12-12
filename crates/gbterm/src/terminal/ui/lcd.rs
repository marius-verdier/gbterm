use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::Widget;

use super::raster::{CellAspect, PixelSize, nearest};
use crate::{SCREEN_HEIGHT, SCREEN_WIDTH, dmg_luminance};

const FRAMEBUFFER: PixelSize = PixelSize {
    width: SCREEN_WIDTH,
    height: SCREEN_HEIGHT,
};

const SAMPLES: [[u8; 2]; 4] = [[1, 2], [4, 8], [16, 32], [64, 128]];

// Each pair describes the painted positions of a solid block on the 2×4 grid.
// The last two shapes use the inverted colors of the lower-quarter blocks.
const BLOCKS: [(u8, char, bool); 20] = [
    (0x00, ' ', false),
    (0x05, '▘', false),
    (0x0a, '▝', false),
    (0x0f, '▀', false),
    (0x50, '▖', false),
    (0x55, '▌', false),
    (0x5a, '▞', false),
    (0x5f, '▛', false),
    (0xa0, '▗', false),
    (0xa5, '▚', false),
    (0xaa, '▐', false),
    (0xaf, '▜', false),
    (0xf0, '▄', false),
    (0xf5, '▙', false),
    (0xfa, '▟', false),
    (0xff, '█', false),
    (0xc0, '▂', false),
    (0xfc, '▆', false),
    (0x3f, '▂', true),
    (0x03, '▆', true),
];

const OPAQUE_BLOCKS: [(char, bool); 256] = block_lookup(true);
const EDGE_BLOCKS: [(char, bool); 256] = block_lookup(false);

const fn block_lookup(opaque: bool) -> [(char, bool); 256] {
    let mut lookup = [(' ', false); 256];
    let mut index = 0;
    while index < lookup.len() {
        let target = index as u8;
        let mut best_cost = u32::MAX;
        let mut candidate = 0;
        while candidate < BLOCKS.len() {
            let (mask, glyph, inverted) = BLOCKS[candidate];
            if opaque || !inverted {
                // Match the samples first. Break ties by keeping the ink area
                // and favoring a visible stroke over dropping it.
                let errors = (target ^ mask).count_ones();
                let area = target.count_ones().abs_diff(mask.count_ones());
                let missing = (target & !mask).count_ones();
                let cost = errors * 100 + area * 10 + missing;
                if cost < best_cost {
                    best_cost = cost;
                    lookup[index] = (glyph, inverted);
                }
            }
            candidate += 1;
        }
        index += 1;
    }
    lookup
}

pub(super) struct Lcd<'a>(pub &'a [u8; SCREEN_WIDTH * SCREEN_HEIGHT], pub CellAspect);

impl Widget for Lcd<'_> {
    fn render(self, area: Rect, buffer: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let blocks = FRAMEBUFFER.fit(area, self.1, true);
        if blocks.width >= SCREEN_WIDTH && blocks.height >= SCREEN_HEIGHT {
            blocks.draw(area, buffer, FRAMEBUFFER, |x, y| {
                shade(self.0[y * SCREEN_WIDTH + x])
            });
        } else {
            self.draw_dense(area, buffer);
        }
    }
}

impl Lcd<'_> {
    fn draw_dense(&self, area: Rect, buffer: &mut Buffer) {
        // Each character has two columns by four rows of samples. Those samples
        // have the same physical aspect as the half-block grid, at twice the density.
        let size = FRAMEBUFFER.fit_pixels(
            PixelSize {
                width: usize::from(area.width) * 2,
                height: usize::from(area.height) * 4,
            },
            self.1,
            false,
        );
        let columns = size.width.div_ceil(2);
        let rows = size.height.div_ceil(4);
        let left = area.x + (area.width - columns as u16) / 2;
        let top = area.y + (area.height - rows as u16) / 2;

        for row in 0..rows {
            for column in 0..columns {
                let mut coverage = 0;
                let mut by_shade = [0; 4];
                for (offset_y, row_samples) in SAMPLES.iter().enumerate() {
                    let y = 4 * row + offset_y;
                    if y >= size.height {
                        break;
                    }
                    let source_y = nearest(y, SCREEN_HEIGHT, size.height);
                    for (offset_x, sample) in row_samples.iter().enumerate() {
                        let x = 2 * column + offset_x;
                        if x >= size.width {
                            break;
                        }
                        let source_x = nearest(x, SCREEN_WIDTH, size.width);
                        let level = self.0[source_y * SCREEN_WIDTH + source_x];
                        coverage |= sample;
                        by_shade[usize::from(level)] |= sample;
                    }
                }
                let cell = &mut buffer[(left + column as u16, top + row as u16)];
                draw_cell(cell, coverage, by_shade);
            }
        }
    }
}

fn draw_cell(cell: &mut Cell, coverage: u8, by_shade: [u8; 4]) {
    if coverage != u8::MAX {
        // The last cell can be partial. Leave the area outside the LCD transparent.
        let level = by_shade
            .iter()
            .enumerate()
            .rfind(|(_, dots)| **dots != 0)
            .unwrap()
            .0;
        cell.set_char(EDGE_BLOCKS[usize::from(coverage)].0)
            .set_fg(shade(level as u8));
        return;
    }

    let light = by_shade.iter().position(|&dots| dots != 0).unwrap();
    let dark = by_shade.iter().rposition(|&dots| dots != 0).unwrap();
    if light == dark {
        let color = shade(light as u8);
        cell.set_symbol("▀").set_fg(color).set_bg(color);
        return;
    }

    // A cell can show two colors. Keep its lightest and darkest DMG shades
    // and map any intermediate samples to the closer one.
    let midpoint = (light + dark).div_ceil(2);
    let mask = by_shade[midpoint..]
        .iter()
        .copied()
        .reduce(|all, dots| all | dots)
        .unwrap();
    let (mask, foreground, background) = if mask.count_ones() <= 4 {
        (mask, dark, light)
    } else {
        (!mask, light, dark)
    };
    let (symbol, inverted) = OPAQUE_BLOCKS[usize::from(mask)];
    let (foreground, background) = if inverted {
        (background, foreground)
    } else {
        (foreground, background)
    };
    cell.set_char(symbol)
        .set_fg(shade(foreground as u8))
        .set_bg(shade(background as u8));
}

fn shade(level: u8) -> Color {
    let gray = dmg_luminance(level);
    Color::Rgb(gray, gray, gray)
}
