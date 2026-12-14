use KeyCode::*;
use gb_core::joypad::Button;
use winit::keyboard::{Key, KeyCode, ModifiersState};

pub(crate) const BUTTONS: [&str; 8] = ["Up", "Down", "Left", "Right", "A", "B", "Start", "Select"];
const DEFAULT_KEYS: [KeyCode; 8] = [
    ArrowUp, ArrowDown, ArrowLeft, ArrowRight, KeyX, KeyZ, Enter, Backspace,
];

const KEYS: &[(KeyCode, &str)] = &[
    (KeyA, "A"),
    (KeyB, "B"),
    (KeyC, "C"),
    (KeyD, "D"),
    (KeyE, "E"),
    (KeyF, "F"),
    (KeyG, "G"),
    (KeyH, "H"),
    (KeyI, "I"),
    (KeyJ, "J"),
    (KeyK, "K"),
    (KeyL, "L"),
    (KeyM, "M"),
    (KeyN, "N"),
    (KeyO, "O"),
    (KeyP, "P"),
    (KeyQ, "Q"),
    (KeyR, "R"),
    (KeyS, "S"),
    (KeyT, "T"),
    (KeyU, "U"),
    (KeyV, "V"),
    (KeyW, "W"),
    (KeyX, "X"),
    (KeyY, "Y"),
    (KeyZ, "Z"),
    (Digit0, "0"),
    (Digit1, "1"),
    (Digit2, "2"),
    (Digit3, "3"),
    (Digit4, "4"),
    (Digit5, "5"),
    (Digit6, "6"),
    (Digit7, "7"),
    (Digit8, "8"),
    (Digit9, "9"),
    (ArrowUp, "ArrowUp"),
    (ArrowDown, "ArrowDown"),
    (ArrowLeft, "ArrowLeft"),
    (ArrowRight, "ArrowRight"),
    (Enter, "Enter"),
    (Backspace, "Backspace"),
    (Space, "Space"),
    (NumpadEnter, "NumpadEnter"),
    (Comma, ","),
    (Period, "."),
    (Slash, "/"),
    (Semicolon, ";"),
    (Quote, "'"),
    (Minus, "-"),
    (Equal, "="),
    (BracketLeft, "["),
    (BracketRight, "]"),
    (Backslash, "\\"),
    (Backquote, "`"),
    (Home, "Home"),
    (End, "End"),
    (PageUp, "PageUp"),
    (PageDown, "PageDown"),
    (Delete, "Delete"),
    (Insert, "Insert"),
    (Numpad0, "Numpad0"),
    (Numpad1, "Numpad1"),
    (Numpad2, "Numpad2"),
    (Numpad3, "Numpad3"),
    (Numpad4, "Numpad4"),
    (Numpad5, "Numpad5"),
    (Numpad6, "Numpad6"),
    (Numpad7, "Numpad7"),
    (Numpad8, "Numpad8"),
    (Numpad9, "Numpad9"),
];

pub(crate) fn key_name(code: KeyCode) -> Option<&'static str> {
    KEYS.iter()
        .find(|(key, _)| *key == code)
        .map(|(_, name)| *name)
}

pub(crate) fn key_code(name: &str) -> Option<KeyCode> {
    KEYS.iter()
        .find(|(_, key)| key.eq_ignore_ascii_case(name))
        .map(|(code, _)| *code)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Settings,
    Pause,
    Mute,
    Fullscreen,
    Quit,
    Library,
    #[cfg(target_os = "macos")]
    Open,
}
pub(crate) const ACTION_COUNT: usize = if cfg!(target_os = "macos") { 7 } else { 6 };
pub(crate) const ACTIONS: [Action; ACTION_COUNT] = [
    Action::Settings,
    Action::Pause,
    Action::Mute,
    Action::Fullscreen,
    Action::Quit,
    Action::Library,
    #[cfg(target_os = "macos")]
    Action::Open,
];

impl Action {
    pub fn id(self) -> &'static str {
        match self {
            Self::Settings => "settings",
            Self::Pause => "pause",
            Self::Mute => "mute",
            Self::Fullscreen => "fullscreen",
            Self::Quit => "quit",
            Self::Library => "library",
            #[cfg(target_os = "macos")]
            Self::Open => "open",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Settings => "Settings",
            Self::Pause => "Pause or resume",
            Self::Mute => "Mute or unmute",
            Self::Fullscreen => "Toggle full screen",
            Self::Quit => "Quit gbterm",
            Self::Library => "ROM Library",
            #[cfg(target_os = "macos")]
            Self::Open => "Open ROM",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shortcut {
    modifiers: ModifiersState,
    key: char,
}

impl Shortcut {
    pub fn capture(modifiers: ModifiersState, key: &Key) -> Option<Self> {
        let Key::Character(text) = key else {
            return None;
        };
        Self::new(modifiers, text)
    }

    fn new(modifiers: ModifiersState, text: &str) -> Option<Self> {
        let key = text.chars().next()?.to_ascii_uppercase();
        (text.len() == 1 && (key.is_ascii_alphanumeric() || key == ','))
            .then_some(Self { modifiers, key })
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('+');
        let key = parts.next_back()?;
        let mut mods = ModifiersState::empty();
        for part in parts {
            let flag = match part {
                "Super" | "Cmd" => ModifiersState::SUPER,
                "Control" | "Ctrl" => ModifiersState::CONTROL,
                "Alt" | "Option" => ModifiersState::ALT,
                "Shift" => ModifiersState::SHIFT,
                _ => return None,
            };
            if mods.contains(flag) {
                return None;
            }
            mods.insert(flag);
        }
        Self::new(mods, key)
    }

    pub fn name(self) -> String {
        let mut name = String::new();
        for (flag, label) in [
            (ModifiersState::CONTROL, "Ctrl+"),
            (ModifiersState::ALT, "Alt+"),
            (ModifiersState::SHIFT, "Shift+"),
            (ModifiersState::SUPER, "Super+"),
        ] {
            if self.modifiers.contains(flag) {
                name.push_str(label);
            }
        }
        name.push(self.key);
        name
    }

    fn validate(self) -> Result<(), &'static str> {
        let mods = self.modifiers;
        if !mods.intersects(ModifiersState::CONTROL | ModifiersState::SUPER | ModifiersState::ALT) {
            return Err("Include a command, control or alt modifier.");
        }
        #[cfg(target_os = "macos")]
        let reserved = matches!(
            self.name().as_str(),
            "Super+W"
                | "Super+M"
                | "Super+H"
                | "Alt+Super+H"
                | "Alt+Super+M"
                | "Super+X"
                | "Super+C"
                | "Super+V"
                | "Super+Z"
                | "Super+A"
                | "Super+F"
                | "Ctrl+Super+Q"
                | "Shift+Super+3"
                | "Shift+Super+4"
                | "Shift+Super+5"
        );
        #[cfg(target_os = "linux")]
        let reserved = mods.super_key()
            || matches!(self.name().as_str(), "Ctrl+W" | "Ctrl+Alt+L" | "Ctrl+Alt+T");
        if reserved {
            return Err("That shortcut is reserved by the desktop.");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Settings {
    pub controls: [KeyCode; 8],
    pub shortcuts: [Shortcut; ACTION_COUNT],
    pub pause_on_focus_loss: bool,
}

impl Default for Settings {
    fn default() -> Self {
        #[cfg(target_os = "macos")]
        let defaults = [
            "Super+,",
            "Super+P",
            "Shift+Super+M",
            "Ctrl+Super+F",
            "Super+Q",
            "Shift+Super+O",
            "Super+O",
        ];
        #[cfg(target_os = "linux")]
        let defaults = [
            "Ctrl+,",
            "Ctrl+P",
            "Ctrl+Shift+M",
            "Ctrl+F",
            "Ctrl+Q",
            "Ctrl+Shift+O",
        ];
        Self {
            controls: DEFAULT_KEYS,
            shortcuts: defaults.map(|s| Shortcut::parse(s).unwrap()),
            pause_on_focus_loss: true,
        }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<(), &'static str> {
        for (i, key) in self.controls.iter().enumerate() {
            if key_name(*key).is_none() {
                return Err("Choose a letter, digit, arrow or standard key.");
            }
            if self.controls[..i].contains(key) {
                return Err("Another Game Boy button already uses this key.");
            }
        }
        for (i, shortcut) in self.shortcuts.iter().enumerate() {
            shortcut.validate()?;
            if self.shortcuts[..i].contains(shortcut) {
                return Err("Another action already uses this shortcut.");
            }
        }
        Ok(())
    }
}

/// Only release a button that this window actually pressed. A shortcut's key-up
/// can arrive after its modifiers have been released.
#[derive(Default)]
pub(crate) struct HeldButtons([bool; 8]);

impl HeldButtons {
    pub fn change(
        &mut self,
        settings: &Settings,
        key: KeyCode,
        mods: ModifiersState,
        pressed: bool,
    ) -> Option<Button> {
        let index = settings.controls.iter().position(|&code| code == key)?;
        if self.0[index] == pressed || (pressed && !mods.is_empty()) {
            return None;
        }
        self.0[index] = pressed;
        [
            Button::Up,
            Button::Down,
            Button::Left,
            Button::Right,
            Button::A,
            Button::B,
            Button::Start,
            Button::Select,
        ]
        .into_iter()
        .nth(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bindings_round_trip_and_native_accelerators_match() {
        let defaults = Settings::default();
        defaults.validate().unwrap();
        for &(code, name) in KEYS {
            assert_eq!(key_code(name), Some(code));
            assert_eq!(key_name(code), Some(name));
        }
        for shortcut in defaults.shortcuts {
            assert_eq!(Shortcut::parse(&shortcut.name()), Some(shortcut));
        }
        #[cfg(target_os = "macos")]
        {
            use muda::accelerator::{Accelerator, Code, Modifiers};
            let accelerators = defaults
                .shortcuts
                .map(|s| s.name().parse::<Accelerator>().unwrap());
            let cmd = Modifiers::SUPER;
            for (a, (mods, key)) in accelerators.into_iter().zip([
                (cmd, Code::Comma),
                (cmd, Code::KeyP),
                (cmd | Modifiers::SHIFT, Code::KeyM),
                (cmd | Modifiers::CONTROL, Code::KeyF),
                (cmd, Code::KeyQ),
                (cmd | Modifiers::SHIFT, Code::KeyO),
                (cmd, Code::KeyO),
            ]) {
                assert!(a.matches(mods, key));
            }
        }
    }

    #[test]
    fn a_remapped_key_releases_with_modifiers_and_shortcuts_do_not_press_buttons() {
        let mut settings = Settings::default();
        settings.controls[4] = KeyP;
        let mut held = HeldButtons::default();
        let plain = ModifiersState::empty();
        let modified = settings.shortcuts[Action::Pause as usize].modifiers;
        assert!(held.change(&settings, KeyX, plain, true).is_none());
        assert!(held.change(&settings, KeyP, modified, true).is_none());
        assert!(held.change(&settings, KeyP, plain, false).is_none());
        assert!(matches!(
            held.change(&settings, KeyP, plain, true),
            Some(Button::A)
        ));
        assert!(matches!(
            held.change(&settings, KeyP, modified, false),
            Some(Button::A)
        ));
        assert!(held.change(&settings, KeyP, plain, false).is_none());
    }
}
