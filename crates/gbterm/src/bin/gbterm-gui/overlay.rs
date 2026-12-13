use std::sync::LazyLock;

use fontdue::{Font, FontSettings};
static INTER: LazyLock<Font> = LazyLock::new(|| {
    // Inter Medium from the Inter 4.1 release.
    let bytes = include_bytes!("../../../assets/inter/Inter-Medium.ttf");
    Font::from_bytes(bytes.as_slice(), FontSettings::default()).expect("bundled Inter font")
});

#[derive(Clone, Copy)]
pub(crate) struct Rect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

impl Rect {
    #[cfg(target_os = "linux")]
    pub(crate) fn outset(self, amount: usize) -> Self {
        Self {
            x: self.x - amount,
            y: self.y - amount,
            width: self.width + amount * 2,
            height: self.height + amount * 2,
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn inset(self, amount: usize) -> Self {
        Self {
            x: self.x + amount,
            y: self.y + amount,
            width: self.width - amount * 2,
            height: self.height - amount * 2,
        }
    }

    pub(crate) fn contains(self, point: winit::dpi::PhysicalPosition<f64>) -> bool {
        (self.x as f64..(self.x + self.width) as f64).contains(&point.x)
            && (self.y as f64..(self.y + self.height) as f64).contains(&point.y)
    }
}

pub(crate) struct Canvas<'a> {
    pub pixels: &'a mut [u32],
    pub width: usize,
}

impl Canvas<'_> {
    pub(crate) fn rounded_rect(&mut self, rect: Rect, radius: usize, color: u32, opacity: u8) {
        let radius = radius as f32;
        for y in 0..rect.height {
            let dy = (y.min(rect.height - 1 - y) as f32 + 0.5 - radius).min(0.0);
            let start = (rect.y + y) * self.width + rect.x;
            for (x, pixel) in self.pixels[start..start + rect.width]
                .iter_mut()
                .enumerate()
            {
                let dx = (x.min(rect.width - 1 - x) as f32 + 0.5 - radius).min(0.0);
                let alpha = if dx == 0.0 || dy == 0.0 {
                    opacity
                } else {
                    let coverage = (radius + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
                    (coverage * f32::from(opacity)).round() as u8
                };
                *pixel = blend(*pixel, color, alpha);
            }
        }
    }

    pub(crate) fn text(&mut self, text: &str, bounds: Rect, size: f32, color: u32, centered: bool) {
        let line = INTER
            .horizontal_line_metrics(size)
            .expect("Inter line metrics");
        let baseline = (bounds.y as f32 + (bounds.height as f32 + line.ascent + line.descent) * 0.5)
            .round() as isize;
        let mut cursor = bounds.x as f32;
        if centered {
            let advance: f32 = text
                .chars()
                .map(|ch| INTER.metrics(ch, size).advance_width)
                .sum();
            cursor += (bounds.width as f32 - advance) * 0.5;
        }

        for ch in text.chars() {
            let (glyph, coverage) = INTER.rasterize(ch, size);
            let left = cursor.round() as isize + glyph.xmin as isize;
            let top = baseline - glyph.ymin as isize - glyph.height as isize;
            for y in 0..glyph.height {
                let row = top + y as isize;
                if !(bounds.y as isize..(bounds.y + bounds.height) as isize).contains(&row) {
                    continue;
                }
                for x in 0..glyph.width {
                    let column = left + x as isize;
                    if (bounds.x as isize..(bounds.x + bounds.width) as isize).contains(&column) {
                        let index = row as usize * self.width + column as usize;
                        self.pixels[index] =
                            blend(self.pixels[index], color, coverage[y * glyph.width + x]);
                    }
                }
            }
            cursor += glyph.advance_width;
        }
    }
}

pub(crate) fn blend(background: u32, foreground: u32, alpha: u8) -> u32 {
    match alpha {
        0 => background,
        255 => foreground,
        _ => {
            let alpha = u32::from(alpha);
            let channel = |shift: u32| {
                let old = (background >> shift) & 255;
                let new = (foreground >> shift) & 255;
                ((old * (255 - alpha) + new * alpha + 127) / 255) << shift
            };
            channel(16) | channel(8) | channel(0)
        }
    }
}

pub(crate) fn notification(
    target: &mut [u32],
    size: winit::dpi::PhysicalSize<u32>,
    display_scale: f64,
    message: &str,
) {
    let width = size.width as usize;
    let height = size.height as usize;
    let scale = (display_scale as f32)
        .min(width as f32 / 140.0)
        .min(height as f32 / 72.0);
    let px = |units: f32| (units * scale).round() as usize;
    let mut canvas = Canvas {
        pixels: target,
        width,
    };
    let bounds = Rect {
        x: width - px(124.0),
        y: height - px(40.0),
        width: px(112.0),
        height: px(28.0),
    };
    canvas.rounded_rect(bounds, px(8.0), 0x2c2630, 235);
    canvas.text(message, bounds, 13.0 * scale, 0xfffaf6, true);
}
