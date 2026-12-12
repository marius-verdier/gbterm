use std::sync::LazyLock;

use fontdue::{Font, FontSettings};
use winit::dpi::{PhysicalPosition, PhysicalSize};

const PANEL: u32 = 0xe7e1d7;
const INK: u32 = 0x2c2630;
const PLUM: u32 = 0x663b55;
const PEACH: u32 = 0xb6664d;
const BUTTON_BORDER: u32 = 0x8e8186;

static INTER: LazyLock<Font> = LazyLock::new(|| {
    // Inter Medium from the Inter 4.1 release.
    let bytes = include_bytes!("../../../assets/inter/Inter-Medium.ttf");
    Font::from_bytes(bytes.as_slice(), FontSettings::default()).expect("bundled Inter font")
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Resume,
    Quit,
}

const CHOICES: [Choice; 2] = [Choice::Quit, Choice::Resume];

pub(crate) enum Menu {
    Paused(Choice),
    Saving,
    SaveFailed { selected: Choice, error: String },
}

impl Menu {
    pub fn selected(&self) -> Option<Choice> {
        match self {
            Self::Paused(selected) | Self::SaveFailed { selected, .. } => Some(*selected),
            Self::Saving => None,
        }
    }

    pub fn cycle(&mut self) {
        if let Self::Paused(selected) | Self::SaveFailed { selected, .. } = self {
            *selected = match selected {
                Choice::Resume => Choice::Quit,
                Choice::Quit => Choice::Resume,
            };
        }
    }

    pub fn choice_at(
        &self,
        size: PhysicalSize<u32>,
        display_scale: f64,
        position: PhysicalPosition<f64>,
    ) -> Option<Choice> {
        self.selected()?;
        Layout::new(self, size, display_scale)?
            .buttons()
            .into_iter()
            .zip(CHOICES)
            .find_map(|(button, choice)| button.contains(position).then_some(choice))
    }

    pub fn draw(&self, target: &mut [u32], size: PhysicalSize<u32>, display_scale: f64) {
        let Some(layout) = Layout::new(self, size, display_scale) else {
            return;
        };
        let mut canvas = Canvas {
            pixels: target,
            width: size.width as usize,
        };
        for pixel in canvas.pixels.iter_mut() {
            *pixel = blend(*pixel, 0x161118, 76);
        }

        let panel_radius = layout.px(12.0);
        canvas.rounded_rect(
            Rect {
                y: layout.panel.y + layout.px(4.0),
                ..layout.panel
            },
            panel_radius,
            0x221923,
            72,
        );
        canvas.rounded_rect(layout.panel, panel_radius, PANEL, 255);

        let title = match self {
            Self::Paused(_) => "Paused",
            Self::Saving => "Saving…",
            Self::SaveFailed { .. } => "Save failed",
        };
        canvas.text(
            title,
            layout.region(16.0, 12.0, 200.0, 32.0),
            20.0 * layout.scale,
            INK,
            false,
        );
        if matches!(self, Self::SaveFailed { .. }) {
            canvas.text(
                "Check the save path and retry.",
                layout.region(16.0, 43.0, 200.0, 19.0),
                12.0 * layout.scale,
                0x594d57,
                false,
            );
        }

        if let Some(selected) = self.selected() {
            let button_radius = layout.px(7.0);
            let line = layout.px(1.0).max(1);
            for (button, choice) in layout.buttons().into_iter().zip(CHOICES) {
                if choice == selected {
                    let focus_gap = layout.px(2.0).max(1);
                    let focus_area = button.outset(focus_gap + line);
                    let radius = button_radius + focus_gap + line;
                    canvas.rounded_rect(focus_area, radius, PEACH, 255);
                    canvas.rounded_rect(focus_area.inset(line), radius - line, PANEL, 255);
                }

                let (label, foreground) = match choice {
                    Choice::Resume => {
                        canvas.rounded_rect(button, button_radius, PLUM, 255);
                        ("Resume", 0xfffaf6)
                    }
                    Choice::Quit => {
                        canvas.rounded_rect(button, button_radius, BUTTON_BORDER, 255);
                        canvas.rounded_rect(button.inset(line), button_radius - line, PANEL, 255);
                        let label = if matches!(self, Self::SaveFailed { .. }) {
                            "Retry quit"
                        } else {
                            "Quit"
                        };
                        (label, INK)
                    }
                };
                canvas.text(label, button, 14.0 * layout.scale, foreground, true);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Rect {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
}

impl Rect {
    fn outset(self, amount: usize) -> Self {
        Self {
            x: self.x - amount,
            y: self.y - amount,
            width: self.width + amount * 2,
            height: self.height + amount * 2,
        }
    }

    fn inset(self, amount: usize) -> Self {
        Self {
            x: self.x + amount,
            y: self.y + amount,
            width: self.width - amount * 2,
            height: self.height - amount * 2,
        }
    }

    fn contains(self, point: PhysicalPosition<f64>) -> bool {
        (self.x as f64..(self.x + self.width) as f64).contains(&point.x)
            && (self.y as f64..(self.y + self.height) as f64).contains(&point.y)
    }
}

struct Layout {
    panel: Rect,
    scale: f32,
    button_y: f32,
}

impl Layout {
    fn new(menu: &Menu, size: PhysicalSize<u32>, display_scale: f64) -> Option<Self> {
        let (width, height) = (size.width as usize, size.height as usize);
        if width < 100 || height < 80 {
            return None;
        }
        let (panel_height, button_y) = match menu {
            Menu::Paused(_) => (100.0, 50.0),
            Menu::Saving => (56.0, 50.0),
            Menu::SaveFailed { .. } => (122.0, 72.0),
        };
        let max_width = (width * 2 / 3).max((width - 20).min(140));
        let scale = (display_scale as f32)
            .min(max_width as f32 / 232.0)
            .min(height as f32 * 0.75 / panel_height);
        let panel_width = (232.0 * scale).round() as usize;
        let panel_height = (panel_height * scale).round() as usize;
        let panel = Rect {
            x: (width - panel_width) / 2,
            y: (height - panel_height) / 2,
            width: panel_width,
            height: panel_height,
        };
        Some(Self {
            panel,
            scale,
            button_y,
        })
    }

    fn buttons(&self) -> [Rect; 2] {
        [
            self.region(16.0, self.button_y, 92.0, 34.0),
            self.region(118.0, self.button_y, 98.0, 34.0),
        ]
    }

    fn px(&self, length: f32) -> usize {
        (length * self.scale).round() as usize
    }

    fn region(&self, x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            x: self.panel.x + self.px(x),
            y: self.panel.y + self.px(y),
            width: self.px(width),
            height: self.px(height),
        }
    }
}

struct Canvas<'a> {
    pixels: &'a mut [u32],
    width: usize,
}

impl Canvas<'_> {
    fn rounded_rect(&mut self, rect: Rect, radius: usize, color: u32, opacity: u8) {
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

    fn text(&mut self, text: &str, bounds: Rect, size: f32, color: u32, centered: bool) {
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

fn blend(background: u32, foreground: u32, alpha: u8) -> u32 {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_size_follows_display_scale_instead_of_game_zoom() {
        let menu = Menu::Paused(Choice::Resume);
        let three_times = Layout::new(&menu, PhysicalSize::new(480, 432), 1.0).unwrap();
        let four_times = Layout::new(&menu, PhysicalSize::new(640, 576), 1.0).unwrap();
        let high_dpi = Layout::new(&menu, PhysicalSize::new(960, 864), 2.0).unwrap();
        assert_eq!(three_times.panel.width, four_times.panel.width);
        assert_eq!(high_dpi.panel.width, three_times.panel.width * 2);
    }

    #[test]
    fn compact_menu_keeps_visible_buttons_and_click_targets_at_native_resolution() {
        let menu = Menu::SaveFailed {
            selected: Choice::Quit,
            error: "test save failed".into(),
        };
        let size = PhysicalSize::new(160, 144);
        let mut screen = vec![0xffffff; size.width as usize * size.height as usize];
        menu.draw(&mut screen, size, 2.0);
        assert!(screen.contains(&PLUM));
        assert!(screen.contains(&PEACH));
        let layout = Layout::new(&menu, size, 2.0).unwrap();
        assert!(layout.panel.width < size.width as usize);
        for (button, choice) in layout.buttons().into_iter().zip(CHOICES) {
            let x = button.x + button.width / 2;
            let y = button.y + button.height / 2;
            let point = PhysicalPosition::new(x as f64, y as f64);
            assert_eq!(menu.choice_at(size, 2.0, point), Some(choice));
        }
        assert_eq!(
            menu.choice_at(size, 2.0, PhysicalPosition::new(0.0, 0.0)),
            None
        );
    }
}
