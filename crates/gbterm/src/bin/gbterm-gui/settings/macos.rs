//! AppKit owns the controls. Window events and edits still go through the same
//! event loop and binding validation as the other desktop frontend.
use std::io;

use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSBox, NSBoxType, NSButton, NSColor, NSFont, NSSegmentedControl, NSSwitch,
    NSTextField, NSTitlePosition, NSView,
};
use objc2_foundation::{NSObject, NSPoint, NSRect, NSSize, NSString};
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

use super::{Editor, Section, Target};
use crate::bindings::{ACTIONS, BUTTONS, Settings, Shortcut, key_name};
use crate::config::Preferences;
use crate::worker::Event;

const WIDTH: f64 = 448.;
const ROW: f64 = 38.;
const TOP: f64 = 58.;

struct Actions {
    events: EventLoopProxy<Event>,
    id: WindowId,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements. AppKit sends actions
    // on the main thread and the signatures match the controls installed below.
    #[unsafe(super = NSObject)]
    #[name = "GBTermSettingsActions"]
    #[thread_kind = MainThreadOnly]
    #[ivars = Actions]
    struct Handler;

    impl Handler {
        #[unsafe(method(selectSection:))]
        fn select_section(&self, sender: &NSSegmentedControl) {
            self.send(if sender.selectedSegment() == 0 { Target::Controls } else { Target::Shortcuts });
        }

        #[unsafe(method(recordBinding:))]
        fn record(&self, sender: &NSButton) {
            self.send(Target::Row(sender.tag() as usize));
        }

        #[unsafe(method(togglePauseOnFocusLoss:))]
        fn toggle_focus(&self, _: &NSSwitch) { self.send(Target::Focus); }

        #[unsafe(method(restoreDefaults:))]
        fn defaults(&self, _: &NSButton) { self.send(Target::Defaults); }

        #[unsafe(method(finishSettings:))]
        fn done(&self, _: &NSButton) { self.send(Target::Done); }
    }
);

impl Handler {
    fn send(&self, target: Target) {
        let actions = self.ivars();
        let _ = actions
            .events
            .send_event(Event::SettingsTarget(actions.id, target));
    }
}

struct Row {
    label: Retained<NSTextField>,
    button: Retained<NSButton>,
    divider: Retained<NSBox>,
}

pub(crate) struct SettingsWindow {
    pub window: Window,
    editor: Editor,
    keyboard_focus: Option<Target>,
    modifiers: ModifiersState,
    view: Retained<NSView>,
    tabs: Retained<NSSegmentedControl>,
    group: Retained<NSBox>,
    rows: Vec<Row>,
    hint: Retained<NSTextField>,
    focus_label: Retained<NSTextField>,
    focus: Retained<NSSwitch>,
    defaults: Retained<NSButton>,
    done: Retained<NSButton>,
    // NSControl targets are weak.
    _handler: Retained<Handler>,
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

fn button(title: &str, handler: &Handler, action: objc2::runtime::Sel) -> Retained<NSButton> {
    // SAFETY: All call sites pass a Handler method taking a single NSButton.
    unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(title),
            Some(handler),
            Some(action),
            handler.mtm(),
        )
    }
}

impl SettingsWindow {
    pub fn open(
        events: &ActiveEventLoop,
        proxy: EventLoopProxy<Event>,
        settings: Settings,
    ) -> io::Result<Self> {
        let mtm = MainThreadMarker::new().expect("settings open on the main thread");
        let window = events
            .create_window(
                Window::default_attributes()
                    .with_title("Settings")
                    .with_visible(false)
                    .with_resizable(false)
                    .with_inner_size(LogicalSize::new(WIDTH, height(BUTTONS.len()))),
            )
            .map_err(io::Error::other)?;
        let RawWindowHandle::AppKit(handle) =
            window.window_handle().map_err(io::Error::other)?.as_raw()
        else {
            return Err(io::Error::other("expected an AppKit window"));
        };
        // SAFETY: winit supplies a live NSView for the borrowed window. Retain
        // it on the main thread and use its flipped, top-left coordinates.
        let view = unsafe { Retained::retain(handle.ns_view.cast::<NSView>().as_ptr()) }.unwrap();
        let handler = Handler::alloc(mtm).set_ivars(Actions {
            events: proxy,
            id: window.id(),
        });
        // SAFETY: Handler inherits NSObject's designated initializer.
        let handler: Retained<Handler> = unsafe { msg_send![super(handler), init] };

        let tabs = NSSegmentedControl::initWithFrame(
            NSSegmentedControl::alloc(mtm),
            rect(52., 14., 344., 30.),
        );
        tabs.setSegmentCount(2);
        for (i, title) in ["Game Boy Controls", "Application Shortcuts"]
            .iter()
            .enumerate()
        {
            tabs.setLabel_forSegment(&NSString::from_str(title), i as isize);
            tabs.setWidth_forSegment(168., i as isize);
        }
        let focus = NSSwitch::new(mtm);
        // SAFETY: These selectors match the sender types on Handler above.
        unsafe {
            tabs.setTarget(Some(&handler));
            tabs.setAction(Some(sel!(selectSection:)));
            focus.setTarget(Some(&handler));
            focus.setAction(Some(sel!(togglePauseOnFocusLoss:)));
        }
        view.addSubview(&tabs);

        let group = NSBox::new(mtm);
        group.setTitlePosition(NSTitlePosition::NoTitle);
        view.addSubview(&group);
        let mut rows = Vec::new();
        for i in 0..BUTTONS.len() {
            let y = TOP + i as f64 * ROW;
            let divider = NSBox::new(mtm);
            divider.setBoxType(NSBoxType::Separator);
            divider.setFrame(rect(38., y - 1., WIDTH - 76., 2.));
            view.addSubview(&divider);
            let label = NSTextField::labelWithString(&NSString::from_str(""), mtm);
            label.setFrame(rect(36., y + 10., 222., 20.));
            view.addSubview(&label);
            let button = button("", &handler, sel!(recordBinding:));
            button.setTag(i as isize);
            button.setFrame(rect(WIDTH - 150., y + 4., 114., 30.));
            view.addSubview(&button);
            rows.push(Row {
                label,
                button,
                divider,
            });
        }
        let hint = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        hint.setFont(Some(&NSFont::systemFontOfSize(
            NSFont::smallSystemFontSize(),
        )));
        view.addSubview(&hint);
        let focus_text = NSString::from_str("Pause when the game loses focus");
        let focus_label = NSTextField::labelWithString(&focus_text, mtm);
        focus.setAccessibilityLabel(Some(&focus_text));
        view.addSubview(&focus_label);
        view.addSubview(&focus);
        let defaults = button("Restore Defaults", &handler, sel!(restoreDefaults:));
        let done = button("Done", &handler, sel!(finishSettings:));
        view.addSubview(&defaults);
        view.addSubview(&done);

        let panel = Self {
            window,
            editor: Editor::default(),
            keyboard_focus: None,
            modifiers: ModifiersState::empty(),
            view,
            tabs,
            group,
            rows,
            hint,
            focus_label,
            focus,
            defaults,
            done,
            _handler: handler,
        };
        panel.refresh(settings);
        panel.window.set_visible(true);
        panel.window.focus_window();
        Ok(panel)
    }

    pub fn capturing(&self) -> bool {
        self.editor.capturing
    }

    pub fn activate(&mut self, target: Target, prefs: &mut Preferences) -> bool {
        if let Target::Row(i) = target
            && i >= self.row_count()
        {
            return false;
        }
        self.keyboard_focus = None;
        self.editor.selected = target;
        let close = self.editor.activate(prefs);
        self.refresh(prefs.settings);
        close
    }

    pub fn event(&mut self, event: WindowEvent, prefs: &mut Preferences) -> io::Result<bool> {
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => return Ok(true),
            WindowEvent::Focused(false) => {
                self.modifiers = ModifiersState::empty();
                self.editor.capturing = false;
                self.keyboard_focus = None;
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
                return Ok(false);
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state.is_pressed() && !event.repeat => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return Ok(false);
                };
                if self.capturing() || code == KeyCode::Escape {
                    if self
                        .editor
                        .key(code, event.key_without_modifiers(), self.modifiers, prefs)
                    {
                        return Ok(true);
                    }
                } else if self.modifiers.difference(ModifiersState::SHIFT).is_empty() {
                    match code {
                        KeyCode::Tab | KeyCode::ArrowDown | KeyCode::ArrowUp => {
                            self.move_focus(
                                code == KeyCode::ArrowUp
                                    || (code == KeyCode::Tab && self.modifiers.shift_key()),
                            );
                        }
                        KeyCode::ArrowLeft => return Ok(self.activate(Target::Controls, prefs)),
                        KeyCode::ArrowRight => return Ok(self.activate(Target::Shortcuts, prefs)),
                        KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space => {
                            // Keep the current row selected for subsequent Tab presses.
                            self.editor.selected = self.keyboard_focus.unwrap_or(Target::Done);
                            if self.editor.activate(prefs) {
                                return Ok(true);
                            }
                        }
                        _ => return Ok(false),
                    }
                }
            }
            _ => return Ok(false),
        }
        self.refresh(prefs.settings);
        Ok(false)
    }

    // AppKit skips buttons when system-wide Keyboard Navigation is off.
    // Keep the bindings reachable without requiring a system preference change.
    fn move_focus(&mut self, back: bool) {
        let count = self.row_count();
        let targets =
            (0..count)
                .map(Target::Row)
                .chain([Target::Focus, Target::Defaults, Target::Done]);
        let len = count + 3;
        let previous = self.keyboard_focus.unwrap_or(Target::Done);
        let current = targets
            .clone()
            .position(|t| t == previous)
            .unwrap_or(len - 1);
        let step = if back { len - 1 } else { 1 };
        self.keyboard_focus = targets.into_iter().nth((current + step) % len);
        self.editor.error = None;
    }

    fn row_count(&self) -> usize {
        match self.editor.section {
            Section::Controls => BUTTONS.len(),
            Section::Shortcuts => ACTIONS.len(),
        }
    }

    fn refresh(&self, settings: Settings) {
        let count = self.row_count();
        let bottom = TOP + ROW * count as f64;
        self.tabs
            .setSelectedSegment(if self.editor.section == Section::Controls {
                0
            } else {
                1
            });
        self.group
            .setFrame(rect(20., TOP - 2., WIDTH - 40., bottom - TOP + 4.));
        for (i, row) in self.rows.iter().enumerate() {
            row.button.setHidden(i >= count);
            row.label.setHidden(i >= count);
            row.divider.setHidden(i == 0 || i >= count);
            if i >= count {
                continue;
            }
            let (label, key) = match self.editor.section {
                Section::Controls => (BUTTONS[i], key_title(settings.controls[i]).to_owned()),
                Section::Shortcuts => (ACTIONS[i].label(), shortcut_title(settings.shortcuts[i])),
            };
            let active = self.capturing() && self.editor.selected == Target::Row(i);
            let focused = self.keyboard_focus == Some(Target::Row(i));
            row.label.setStringValue(&NSString::from_str(label));
            row.button.setTitle(&NSString::from_str(if active {
                "Press a key…"
            } else {
                &key
            }));
            row.button
                .setAccessibilityLabel(Some(&NSString::from_str(&format!("{label}, {key}"))));
            row.button.setBezelColor(
                (active || focused)
                    .then(NSColor::controlAccentColor)
                    .as_deref(),
            );
        }
        let text = self
            .editor
            .error
            .unwrap_or(match (self.capturing(), self.editor.section) {
                (true, Section::Controls) => "Press a key, or press Esc to cancel.",
                (true, Section::Shortcuts) => {
                    "Use ⌘, ⌃ or ⌥ with a letter, number or comma. Esc cancels."
                }
                (false, Section::Controls) => "Click a key to change the Game Boy control.",
                (false, Section::Shortcuts) => "Click a shortcut to record a new key combination.",
            });
        self.hint.setStringValue(&NSString::from_str(text));
        let color = if self.editor.error.is_some() {
            NSColor::systemRedColor()
        } else {
            NSColor::secondaryLabelColor()
        };
        self.hint.setTextColor(Some(&color));
        self.hint.setFrame(rect(20., bottom + 8., WIDTH - 40., 18.));
        let label_color = if self.keyboard_focus == Some(Target::Focus) {
            NSColor::controlAccentColor()
        } else {
            NSColor::labelColor()
        };
        self.focus_label.setTextColor(Some(&label_color));
        self.focus_label
            .setFrame(rect(20., bottom + 42., 340., 20.));
        self.focus.sizeToFit();
        let switch_size = self.focus.frame().size;
        self.focus.setFrameOrigin(NSPoint::new(
            WIDTH - 20. - switch_size.width,
            bottom + 52. - switch_size.height / 2.,
        ));
        self.focus.setState(settings.pause_on_focus_loss as isize);
        self.defaults.setBezelColor(
            (self.keyboard_focus == Some(Target::Defaults))
                .then(NSColor::controlAccentColor)
                .as_deref(),
        );
        self.defaults.setFrame(rect(20., bottom + 79., 146., 32.));
        self.done
            .setFrame(rect(WIDTH - 106., bottom + 79., 86., 32.));
        self.done.setKeyEquivalent(&NSString::from_str(
            if self.capturing() || self.keyboard_focus.is_some_and(|t| t != Target::Done) {
                ""
            } else {
                "\r"
            },
        ));
        if let Some(window) = self.view.window() {
            // Keep the top edge anchored while changing the number of rows.
            let delta = height(count) - self.view.bounds().size.height;
            if delta.abs() > 0.5 {
                let mut frame = window.frame();
                frame.origin.y -= delta;
                frame.size.height += delta;
                window.setFrame_display(frame, true);
            }
            if self.capturing() {
                window.makeFirstResponder(Some(&self.view));
            }
        }
    }
}

fn height(rows: usize) -> f64 {
    TOP + ROW * rows as f64 + 126.
}

fn key_title(code: KeyCode) -> &'static str {
    match code {
        KeyCode::ArrowUp => "↑",
        KeyCode::ArrowDown => "↓",
        KeyCode::ArrowLeft => "←",
        KeyCode::ArrowRight => "→",
        KeyCode::Enter => "Return",
        KeyCode::Backspace => "Delete",
        KeyCode::Delete => "Forward Delete",
        KeyCode::NumpadEnter => "Keypad Enter",
        _ => key_name(code).unwrap_or("—"),
    }
}

fn shortcut_title(shortcut: Shortcut) -> String {
    shortcut
        .name()
        .replace("Ctrl+", "⌃")
        .replace("Alt+", "⌥")
        .replace("Shift+", "⇧")
        .replace("Super+", "⌘")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_use_mac_key_names_and_menu_symbols() {
        assert_eq!(
            Settings::default().shortcuts.map(shortcut_title),
            ["⌘,", "⌘P", "⇧⌘M", "⌃⌘F", "⌘Q", "⇧⌘O", "⌘O"]
        );
        assert_eq!(key_title(KeyCode::Enter), "Return");
        assert_eq!(key_title(KeyCode::Backspace), "Delete");
        assert_ne!(key_title(KeyCode::Delete), key_title(KeyCode::Backspace));
    }
}
