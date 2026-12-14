use crate::overlay::{Canvas, Rect, blend};
use winit::dpi::{PhysicalPosition, PhysicalSize};

const PANEL: u32 = 0xe7e1d7;
const INK: u32 = 0x2c2630;
const PLUM: u32 = 0x663b55;
const PEACH: u32 = 0xb6664d;
const BUTTON_BORDER: u32 = 0x8e8186;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Resume,
    Settings,
    Quit,
    RetrySave,
    Return,
}

pub(crate) enum Menu {
    Paused(Choice),
    Saving,
    SaveFailed {
        selected: Choice,
        error: String,
        retry: Choice,
    },
}

impl Menu {
    fn choices(&self) -> Vec<Choice> {
        match self {
            Self::SaveFailed { retry, .. } => vec![*retry, Choice::Resume],
            Self::Paused(_) => vec![
                Choice::Quit,
                Choice::Resume,
                Choice::Settings,
                Choice::Return,
            ],
            Self::Saving => vec![],
        }
    }

    pub fn selected(&self) -> Option<Choice> {
        match self {
            Self::Paused(selected) | Self::SaveFailed { selected, .. } => Some(*selected),
            Self::Saving => None,
        }
    }

    pub fn cycle(&mut self, backwards: bool) {
        let choices = self.choices();
        if let Self::Paused(selected) | Self::SaveFailed { selected, .. } = self {
            let current = choices.iter().position(|c| c == selected).unwrap_or(0);
            let step = if backwards { choices.len() - 1 } else { 1 };
            *selected = choices[(current + step) % choices.len()];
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
            .zip(self.choices())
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
            for (button, choice) in layout.buttons().into_iter().zip(self.choices()) {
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
                    Choice::Settings | Choice::Quit | Choice::RetrySave | Choice::Return => {
                        canvas.rounded_rect(button, button_radius, BUTTON_BORDER, 255);
                        canvas.rounded_rect(button.inset(line), button_radius - line, PANEL, 255);
                        let label = match (self, choice) {
                            (_, Choice::RetrySave) => "Retry save",
                            (_, Choice::Settings) => "Settings…",
                            (_, Choice::Return) => "Return to Library",
                            (Self::SaveFailed { .. }, _) => "Retry",
                            _ => "Quit",
                        };
                        (label, INK)
                    }
                };
                canvas.text(label, button, 14.0 * layout.scale, foreground, true);
            }
        }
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
            Menu::Paused(_) => (188.0, 138.0),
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

    fn buttons(&self) -> [Rect; 4] {
        [
            self.region(16.0, self.button_y, 92.0, 34.0),
            self.region(118.0, self.button_y, 98.0, 34.0),
            self.region(16.0, 50.0, 200.0, 34.0),
            self.region(16.0, 94.0, 200.0, 34.0),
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
    fn pause_menu_exposes_settings_with_keyboard_and_pointer() {
        let mut menu = Menu::Paused(Choice::Resume);
        menu.cycle(false);
        assert_eq!(menu.selected(), Some(Choice::Settings));
        let size = PhysicalSize::new(160, 144);
        let mut pixels = vec![0; 160 * 144];
        menu.draw(&mut pixels, size, 2.0);
        let rect = Layout::new(&menu, size, 2.).unwrap().buttons()[2];
        let point = PhysicalPosition::new(
            (rect.x + rect.width / 2) as f64,
            (rect.y + rect.height / 2) as f64,
        );
        assert_eq!(menu.choice_at(size, 2., point), Some(Choice::Settings));
        menu.cycle(false);
        assert_eq!(menu.selected(), Some(Choice::Return));
        let rect = Layout::new(&menu, size, 2.).unwrap().buttons()[3];
        let point = PhysicalPosition::new(
            (rect.x + rect.width / 2) as f64,
            (rect.y + rect.height / 2) as f64,
        );
        assert_eq!(menu.choice_at(size, 2., point), Some(Choice::Return));
        menu.cycle(true);
        menu.cycle(true);
        assert_eq!(menu.selected(), Some(Choice::Resume));
    }

    #[test]
    fn retrying_an_autosave_never_selects_quit() {
        let mut menu = Menu::SaveFailed {
            selected: Choice::RetrySave,
            retry: Choice::RetrySave,
            error: "write failed".into(),
        };
        menu.cycle(false);
        assert_eq!(menu.selected(), Some(Choice::Resume));
        menu.cycle(false);
        assert_eq!(menu.selected(), Some(Choice::RetrySave));
        let size = PhysicalSize::new(480, 432);
        let button = Layout::new(&menu, size, 1.0).unwrap().buttons()[0];
        let point = PhysicalPosition::new(
            (button.x + button.width / 2) as f64,
            (button.y + button.height / 2) as f64,
        );
        assert_eq!(menu.choice_at(size, 1.0, point), Some(Choice::RetrySave));
    }

    #[test]
    fn compact_menu_keeps_visible_buttons_and_click_targets_at_native_resolution() {
        let menu = Menu::SaveFailed {
            selected: Choice::Quit,
            error: "test save failed".into(),
            retry: Choice::Quit,
        };
        let size = PhysicalSize::new(160, 144);
        let mut screen = vec![0xffffff; size.width as usize * size.height as usize];
        menu.draw(&mut screen, size, 2.0);
        assert!(screen.contains(&PLUM));
        assert!(screen.contains(&PEACH));
        let layout = Layout::new(&menu, size, 2.0).unwrap();
        assert!(layout.panel.width < size.width as usize);
        for (button, choice) in layout.buttons().into_iter().zip(menu.choices()) {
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
