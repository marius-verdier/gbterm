use crate::bindings::{Settings, Shortcut};
use crate::config::Preferences;
use winit::keyboard::{Key, KeyCode, ModifiersState};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::SettingsWindow;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::SettingsWindow;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Section {
    #[default]
    Controls,
    Shortcuts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Target {
    #[default]
    Controls,
    Shortcuts,
    Row(usize),
    Focus,
    Defaults,
    Done,
}

#[derive(Default)]
struct Editor {
    section: Section,
    selected: Target,
    capturing: bool,
    error: Option<&'static str>,
}

impl Editor {
    fn activate(&mut self, prefs: &mut Preferences) -> bool {
        self.capturing = false;
        self.error = None;
        let mut next = prefs.settings;
        match self.selected {
            Target::Done => return true,
            Target::Controls => self.section = Section::Controls,
            Target::Shortcuts => self.section = Section::Shortcuts,
            Target::Row(_) => self.capturing = true,
            Target::Focus => {
                next.pause_on_focus_loss = !next.pause_on_focus_loss;
                self.error = prefs.apply(next).err();
            }
            Target::Defaults => {
                match self.section {
                    Section::Controls => next.controls = Settings::default().controls,
                    Section::Shortcuts => next.shortcuts = Settings::default().shortcuts,
                }
                self.error = prefs.apply(next).err();
            }
        }
        false
    }

    fn key(
        &mut self,
        code: KeyCode,
        logical: Key,
        mods: ModifiersState,
        prefs: &mut Preferences,
    ) -> bool {
        use KeyCode::*;
        if code == Escape {
            if !self.capturing {
                return true;
            }
            self.capturing = false;
            self.error = None;
            return false;
        }
        if self.capturing
            && let Target::Row(index) = self.selected
        {
            if matches!(
                code,
                ShiftLeft
                    | ShiftRight
                    | ControlLeft
                    | ControlRight
                    | AltLeft
                    | AltRight
                    | SuperLeft
                    | SuperRight
            ) {
                return false;
            }
            let mut next = prefs.settings;
            self.capturing = false;
            match self.section {
                Section::Controls if mods.is_empty() => next.controls[index] = code,
                Section::Controls => {
                    self.error = Some("Choose a single key without modifiers.");
                    return false;
                }
                Section::Shortcuts => {
                    let Some(shortcut) = Shortcut::capture(mods, &logical) else {
                        self.error = Some("Use a modifier with a letter, number or comma.");
                        return false;
                    };
                    next.shortcuts[index] = shortcut;
                }
            }
            self.error = prefs.apply(next).err();
            return false;
        }
        #[cfg(target_os = "linux")]
        return self.navigate(code, mods, prefs);
        #[cfg(target_os = "macos")]
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyCode::*;
    use std::fs;

    #[test]
    fn editing_saves_immediately_and_reset_only_affects_the_active_section() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(
            &path,
            "[audio]\nmuted = false\n[other]\nzoom = 3\n[shortcuts]\nlibrary = 'Super+O'\n",
        )
        .unwrap();
        let mut prefs = Preferences::read(Some(path.clone()), true);
        let mut editor = Editor {
            selected: Target::Row(4),
            ..Editor::default()
        };
        assert!(!editor.activate(&mut prefs));
        editor.key(
            KeyJ,
            Key::Character("j".into()),
            ModifiersState::empty(),
            &mut prefs,
        );
        assert_eq!(prefs.settings.controls[4], KeyJ);
        editor.selected = Target::Shortcuts;
        editor.activate(&mut prefs);
        editor.selected = Target::Row(1);
        editor.activate(&mut prefs);
        editor.key(
            KeyJ,
            Key::Character("j".into()),
            ModifiersState::CONTROL,
            &mut prefs,
        );
        assert_eq!(prefs.settings.shortcuts[1].name(), "Ctrl+J");
        editor.selected = Target::Focus;
        editor.activate(&mut prefs);
        let reloaded = Preferences::read(Some(path.clone()), false);
        assert_eq!(reloaded.settings, prefs.settings);
        assert!(!reloaded.settings.pause_on_focus_loss);
        assert!(!reloaded.muted);
        assert!(prefs.muted);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("zoom = 3") && text.contains("library = 'Super+O'"));

        editor.selected = Target::Defaults;
        editor.activate(&mut prefs);
        assert_eq!(prefs.settings.shortcuts, Settings::default().shortcuts);
        assert_eq!(prefs.settings.controls[4], KeyJ);
        editor.section = Section::Controls;
        editor.activate(&mut prefs);
        assert_eq!(prefs.settings.controls, Settings::default().controls);
        assert!(!prefs.settings.pause_on_focus_loss);
    }

    #[test]
    fn invalid_or_unsaved_edits_preserve_the_active_mapping_and_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let original = "[controls]\na = 'J'\n";
        fs::write(&path, original).unwrap();
        let mut prefs = Preferences::read(Some(path.clone()), false);
        let before = prefs.settings;
        let mut next = before;
        next.controls[4] = KeyZ;
        assert!(prefs.apply(next).is_err());
        next = before;
        next.shortcuts[0] = next.shortcuts[1];
        assert!(prefs.apply(next).is_err());
        for reserved in ["Super+W", "Shift+J", "Q"] {
            next.shortcuts[0] = Shortcut::parse(reserved).unwrap();
            assert!(prefs.apply(next).is_err());
        }
        assert_eq!(prefs.settings, before);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        fs::write(&path, "controls = 7").unwrap();
        assert!(prefs.apply(Settings::default()).is_err());
        assert_eq!(prefs.settings, before);
        assert_eq!(fs::read_to_string(&path).unwrap(), "controls = 7");
    }

    #[test]
    fn escape_cancels_recording_before_dismissing() {
        let mut prefs = Preferences::read(None, false);
        let mut editor = Editor {
            selected: Target::Row(0),
            ..Editor::default()
        };
        editor.activate(&mut prefs);
        let esc = Key::Named(winit::keyboard::NamedKey::Escape);
        assert!(!editor.key(Escape, esc.clone(), ModifiersState::empty(), &mut prefs));
        assert!(!editor.capturing);
        assert!(editor.key(Escape, esc, ModifiersState::empty(), &mut prefs));
    }
}
