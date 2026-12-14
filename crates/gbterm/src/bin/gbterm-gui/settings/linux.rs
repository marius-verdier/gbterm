use std::io;
use std::num::NonZeroU32;
use std::rc::Rc;

use super::{Editor, Section, Target};
use softbuffer::{Context, Surface};
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::Window;

use crate::bindings::{ACTIONS, BUTTONS, Settings, key_name};
use crate::config::Preferences;
use crate::overlay::{Canvas, Rect};

const WIDTH: f32 = 448.;
const HEIGHT: f32 = 524.;

pub(crate) struct SettingsWindow {
    pub window: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    cursor: Option<PhysicalPosition<f64>>,
    modifiers: ModifiersState,
    editor: Editor,
}

impl SettingsWindow {
    pub fn open(events: &ActiveEventLoop) -> io::Result<Self> {
        let window = Rc::new(
            events
                .create_window(
                    Window::default_attributes()
                        .with_title("gbterm Settings")
                        .with_inner_size(LogicalSize::new(WIDTH, HEIGHT))
                        .with_resizable(false),
                )
                .map_err(io::Error::other)?,
        );
        let context = Context::new(window.clone()).map_err(|e| io::Error::other(e.to_string()))?;
        let surface =
            Surface::new(&context, window.clone()).map_err(|e| io::Error::other(e.to_string()))?;
        window.request_redraw();
        Ok(Self {
            window,
            surface,
            cursor: None,
            modifiers: ModifiersState::empty(),
            editor: Editor::default(),
        })
    }

    pub fn capturing(&self) -> bool {
        self.editor.capturing
    }

    /// Returns true when the settings window should close.
    pub fn event(&mut self, event: WindowEvent, prefs: &mut Preferences) -> io::Result<bool> {
        let size = self.window.inner_size();
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => return Ok(true),
            WindowEvent::Focused(false) => {
                self.modifiers = ModifiersState::empty();
                self.editor.capturing = false;
            }
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some(position);
                return Ok(false);
            }
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state: ElementState::Released,
                ..
            } => {
                if let Some(pos) = self.cursor
                    && let Some((target, _)) = self
                        .editor
                        .targets(size)
                        .into_iter()
                        .find(|(_, rect)| rect.contains(pos))
                {
                    self.editor.selected = target;
                    if self.editor.activate(prefs) {
                        return Ok(true);
                    }
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state.is_pressed() && !event.repeat => {
                if let PhysicalKey::Code(code) = event.physical_key
                    && self
                        .editor
                        .key(code, event.key_without_modifiers(), self.modifiers, prefs)
                {
                    return Ok(true);
                }
            }
            WindowEvent::RedrawRequested => {
                if let (Some(w), Some(h)) =
                    (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                {
                    self.surface
                        .resize(w, h)
                        .map_err(|e| io::Error::other(e.to_string()))?;
                    let mut buffer = self
                        .surface
                        .buffer_mut()
                        .map_err(|e| io::Error::other(e.to_string()))?;
                    self.editor.draw(&mut buffer, size, prefs.settings);
                    self.window.pre_present_notify();
                    buffer
                        .present()
                        .map_err(|e| io::Error::other(e.to_string()))?;
                }
                return Ok(false);
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {}
            _ => return Ok(false),
        }
        self.window.request_redraw();
        Ok(false)
    }
}

impl Editor {
    pub(super) fn navigate(
        &mut self,
        code: KeyCode,
        mods: ModifiersState,
        prefs: &mut Preferences,
    ) -> bool {
        use KeyCode::*;
        match code {
            Tab | ArrowUp | ArrowDown | ArrowLeft | ArrowRight => {
                let targets = self.targets(PhysicalSize::new(WIDTH as u32, HEIGHT as u32));
                let i = targets
                    .iter()
                    .position(|(t, _)| *t == self.selected)
                    .unwrap_or(0);
                let back = matches!(code, ArrowUp | ArrowLeft) || (code == Tab && mods.shift_key());
                self.selected =
                    targets[(i + if back { targets.len() - 1 } else { 1 }) % targets.len()].0;
                self.error = None;
            }
            Space | Enter | NumpadEnter => return self.activate(prefs),
            _ => {}
        }
        false
    }

    fn targets(&self, size: PhysicalSize<u32>) -> Vec<(Target, Rect)> {
        let layout = Layout::new(size);
        let mut targets = vec![
            (Target::Controls, layout.rect(22, 20, 202, 34)),
            (Target::Shortcuts, layout.rect(224, 20, 202, 34)),
        ];
        let (count, step) = match self.section {
            Section::Controls => (BUTTONS.len(), 38),
            Section::Shortcuts => (ACTIONS.len(), 300 / ACTIONS.len()),
        };
        for i in 0..count {
            targets.push((
                Target::Row(i),
                layout.rect(22, 72 + i * step, 404, step - 2),
            ));
        }
        targets.extend([
            (Target::Focus, layout.rect(22, 389, 404, 42)),
            (Target::Defaults, layout.rect(22, 470, 148, 34)),
            (Target::Done, layout.rect(338, 470, 88, 34)),
        ]);
        targets
    }

    fn draw(&self, pixels: &mut [u32], size: PhysicalSize<u32>, settings: Settings) {
        const INK: u32 = 0x302735;
        const PLUM: u32 = 0x663b55;
        const PEACH: u32 = 0xb96140;
        const PAPER: u32 = 0xfffdfa;
        const TINT: u32 = 0xefe8e3;
        let l = Layout::new(size);
        pixels.fill(0xf6f3ef);
        let mut c = Canvas {
            pixels,
            width: size.width as usize,
        };
        c.rounded_rect(l.rect(20, 18, 408, 38), l.px(10), 0xe7dfda, 255);
        c.rounded_rect(l.rect(20, 70, 408, 307), l.px(12), PAPER, 255);
        c.rounded_rect(l.rect(20, 387, 408, 46), l.px(12), PAPER, 255);

        for (target, rect) in self.targets(size) {
            let selected = self.selected == target;
            let y = rect.y;
            let line = |x, w| Rect {
                x: l.left + l.px(x),
                width: l.px(w),
                ..rect
            };
            if selected {
                c.rounded_rect(rect, l.px(8), PEACH, 255);
            }
            let inside = if selected { l.inset(rect, 2) } else { rect };
            match target {
                Target::Controls | Target::Shortcuts => {
                    let controls = target == Target::Controls;
                    let active = controls == (self.section == Section::Controls);
                    let label = if controls {
                        "Game Boy Controls"
                    } else {
                        "Application Shortcuts"
                    };
                    c.rounded_rect(inside, l.px(7), if active { PLUM } else { 0xe7dfda }, 255);
                    c.text(
                        label,
                        rect,
                        13. * l.scale,
                        if active { PAPER } else { INK },
                        true,
                    );
                }
                Target::Row(i) => {
                    let recording = selected && self.capturing;
                    c.rounded_rect(
                        inside,
                        l.px(7),
                        if selected { 0xffefe3 } else { PAPER },
                        255,
                    );
                    if i > 0 && !selected {
                        c.rounded_rect(
                            Rect {
                                height: l.px(1),
                                ..line(38, 372)
                            },
                            0,
                            TINT,
                            255,
                        );
                    }
                    let (label, key) = match self.section {
                        Section::Controls => (
                            BUTTONS[i],
                            match settings.controls[i] {
                                KeyCode::ArrowUp => "Up Arrow",
                                KeyCode::ArrowDown => "Down Arrow",
                                KeyCode::ArrowLeft => "Left Arrow",
                                KeyCode::ArrowRight => "Right Arrow",
                                code => key_name(code).unwrap(),
                            }
                            .to_string(),
                        ),
                        Section::Shortcuts => {
                            let name = settings.shortcuts[i].name();
                            let name = if cfg!(target_os = "macos") {
                                name.replace("Super", "Cmd").replace("Alt", "Opt")
                            } else {
                                name
                            };
                            (ACTIONS[i].label(), name)
                        }
                    };
                    c.text(label, line(38, 172), 14. * l.scale, INK, false);
                    let width = if self.section == Section::Controls {
                        116
                    } else {
                        194
                    };
                    let cap = Rect {
                        y: y + (rect.height - l.px(26)) / 2,
                        height: l.px(26),
                        ..line(410 - width, width)
                    };
                    c.rounded_rect(cap, l.px(6), if recording { PLUM } else { 0xe6ddda }, 255);
                    if !recording {
                        c.rounded_rect(l.inset(cap, 1), l.px(5), 0xf6f3ef, 255);
                    }
                    c.text(
                        if recording { "Press keys…" } else { &key },
                        cap,
                        13. * l.scale,
                        if recording { PAPER } else { PLUM },
                        true,
                    );
                }
                Target::Focus => {
                    c.rounded_rect(inside, l.px(8), PAPER, 255);
                    c.text(
                        "Pause when the game loses focus",
                        line(38, 314),
                        14. * l.scale,
                        INK,
                        false,
                    );
                    let on = settings.pause_on_focus_loss;
                    c.rounded_rect(
                        l.rect(370, 399, 40, 22),
                        l.px(11),
                        if on { PLUM } else { 0xb8afaa },
                        255,
                    );
                    c.rounded_rect(
                        l.rect(if on { 390 } else { 372 }, 401, 18, 18),
                        l.px(9),
                        PAPER,
                        255,
                    );
                }
                Target::Defaults | Target::Done => {
                    let done = target == Target::Done;
                    c.rounded_rect(inside, l.px(7), if done { PLUM } else { 0xe7dfda }, 255);
                    c.text(
                        if done { "Done" } else { "Restore Defaults" },
                        rect,
                        13. * l.scale,
                        if done { PAPER } else { INK },
                        true,
                    );
                }
            }
        }
        let hint = self.error.unwrap_or(match (self.capturing, self.section) {
            (false, _) => "Select a row to change its binding. Changes save automatically.",
            (true, Section::Controls) => "Press a single key. Esc cancels.",
            (true, Section::Shortcuts) if cfg!(target_os = "macos") => {
                "Use Cmd, Ctrl or Option with a letter, digit or comma. Esc cancels."
            }
            (true, _) => "Use Ctrl or Alt with a letter, digit or comma. Esc cancels.",
        });
        c.text(
            hint,
            l.rect(20, 437, 408, 25),
            12. * l.scale,
            if self.error.is_some() {
                0xa03532
            } else {
                0x706571
            },
            true,
        );
    }
}

struct Layout {
    scale: f32,
    left: usize,
    top: usize,
}

impl Layout {
    fn new(size: PhysicalSize<u32>) -> Self {
        let scale = (size.width as f32 / WIDTH).min(size.height as f32 / HEIGHT);
        Self {
            scale,
            left: (size.width as usize - (WIDTH * scale).round() as usize) / 2,
            top: (size.height as usize - (HEIGHT * scale).round() as usize) / 2,
        }
    }

    fn px(&self, units: usize) -> usize {
        (units as f32 * self.scale).round() as usize
    }

    fn rect(&self, x: usize, y: usize, w: usize, h: usize) -> Rect {
        Rect {
            x: self.left + self.px(x),
            y: self.top + self.px(y),
            width: self.px(w),
            height: self.px(h),
        }
    }

    fn inset(&self, r: Rect, n: usize) -> Rect {
        let d = self.px(n);
        Rect {
            x: r.x + d,
            y: r.y + d,
            width: r.width - 2 * d,
            height: r.height - 2 * d,
        }
    }
}

#[test]
fn targets_scale_with_window_size() {
    let mut editor = Editor::default();
    let prefs = Preferences::read(None, false);
    for section in [Section::Controls, Section::Shortcuts] {
        editor.section = section;
        for width in [224, 448, 896] {
            let size = PhysicalSize::new(width, width * 524 / 448);
            let mut pixels = vec![0; (size.width * size.height) as usize];
            editor.draw(&mut pixels, size, prefs.settings);
            let targets = editor.targets(size);
            let point = PhysicalPosition::new(width as f64 * 0.85, width as f64 * 0.20);
            assert_eq!(
                targets.iter().find(|(_, r)| r.contains(point)).unwrap().0,
                Target::Row(0)
            );
            assert!(pixels.contains(&0x663b55));
        }
    }
}
