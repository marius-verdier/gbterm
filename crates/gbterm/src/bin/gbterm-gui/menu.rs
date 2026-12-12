use font8x8::{BASIC_FONTS, UnicodeFonts};
use gbterm::{SCREEN_HEIGHT, SCREEN_WIDTH};
use winit::dpi::{PhysicalPosition, PhysicalSize};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    Resume,
    Quit,
}

const CHOICES: [Choice; 2] = [Choice::Resume, Choice::Quit];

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
        position: PhysicalPosition<f64>,
    ) -> Option<Choice> {
        self.selected()?;
        Layout::new(size)?
            .buttons
            .into_iter()
            .zip(CHOICES)
            .find_map(|(rect, choice)| rect.contains(position).then_some(choice))
    }

    pub fn draw(&self, target: &mut [u32], size: PhysicalSize<u32>) {
        let Some(layout) = Layout::new(size) else {
            return;
        };
        let width = size.width as usize;
        for pixel in &mut *target {
            *pixel = (*pixel & 0xfcfcfc) >> 2;
        }
        layout.panel.fill(target, width, 0x655449);
        layout.rect(1, 1, 142, 86).fill(target, width, 0x151921);
        let heading = match self {
            Self::Paused(_) => "Paused",
            Self::Saving => "Saving...",
            Self::SaveFailed { .. } => "Save failed",
        };
        layout.text(target, width, (10, 10), heading, 0xffba96);
        layout.rect(10, 23, 124, 1).fill(target, width, 0x3c414b);
        if matches!(self, Self::SaveFailed { .. }) {
            layout.text(target, width, (10, 27), "Check save path.", 0xd2d7de);
        }
        if let Some(selected) = self.selected() {
            for (rect, choice) in layout.buttons.into_iter().zip(CHOICES) {
                let (background, foreground) = if choice == selected {
                    (0xffba96, 0x18171a)
                } else {
                    (0x2a303b, 0xf1f3f6)
                };
                let label = match (choice, self) {
                    (Choice::Resume, _) => "Resume",
                    (Choice::Quit, Self::SaveFailed { .. }) => "Retry quit",
                    (Choice::Quit, _) => "Quit",
                };
                rect.fill(target, width, background);
                layout.text(
                    target,
                    width,
                    (16, (rect.y - layout.panel.y) / layout.scale + 4),
                    label,
                    foreground,
                );
            }
            layout.text(target, width, (10, 76), "Esc resumes", 0xacb5c3);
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
    fn fill(self, target: &mut [u32], width: usize, color: u32) {
        for y in self.y..self.y + self.height {
            let start = y * width + self.x;
            target[start..start + self.width].fill(color);
        }
    }

    fn contains(self, point: PhysicalPosition<f64>) -> bool {
        (self.x as f64..(self.x + self.width) as f64).contains(&point.x)
            && (self.y as f64..(self.y + self.height) as f64).contains(&point.y)
    }
}

struct Layout {
    panel: Rect,
    scale: usize,
    buttons: [Rect; 2],
}

impl Layout {
    fn new(size: PhysicalSize<u32>) -> Option<Self> {
        let (width, height) = (size.width as usize, size.height as usize);
        let scale = (width / SCREEN_WIDTH).min(height / SCREEN_HEIGHT).min(4);
        if scale == 0 {
            return None;
        }
        let panel = Rect {
            x: (width - 144 * scale) / 2,
            y: (height - 88 * scale) / 2,
            width: 144 * scale,
            height: 88 * scale,
        };
        let buttons = [38, 56].map(|y| Rect {
            x: panel.x + 10 * scale,
            y: panel.y + y * scale,
            width: 124 * scale,
            height: 15 * scale,
        });
        Some(Self {
            panel,
            scale,
            buttons,
        })
    }

    fn rect(&self, x: usize, y: usize, width: usize, height: usize) -> Rect {
        Rect {
            x: self.panel.x + x * self.scale,
            y: self.panel.y + y * self.scale,
            width: width * self.scale,
            height: height * self.scale,
        }
    }

    fn text(
        &self,
        target: &mut [u32],
        width: usize,
        (x, y): (usize, usize),
        text: &str,
        color: u32,
    ) {
        for (index, character) in text.chars().enumerate() {
            if let Some(glyph) = BASIC_FONTS.get(character) {
                for (row, bits) in glyph.into_iter().enumerate() {
                    for column in 0..8 {
                        if bits & (1 << column) != 0 {
                            self.rect(x + index * 8 + column, y + row, 1, 1)
                                .fill(target, width, color);
                        }
                    }
                }
            }
        }
    }
}
