use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

use crate::bindings::{ACTIONS, BUTTONS, Settings, Shortcut, key_code, key_name};
use toml_edit::DocumentMut;

pub(crate) struct Preferences {
    pub muted: bool,
    pub settings: Settings,
    mute_override: bool,
    path: Option<PathBuf>,
}

impl Preferences {
    pub fn load(mute_override: bool) -> Self {
        let path = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| std::env::home_dir().map(|home| home.join(".config")))
            .map(|base| base.join("gbterm/config.toml"));
        Self::read(path, mute_override)
    }

    pub(crate) fn read(path: Option<PathBuf>, mute_override: bool) -> Self {
        let mut prefs = Self {
            muted: mute_override,
            settings: Settings::default(),
            mute_override,
            path,
        };
        let Some(path) = &prefs.path else {
            return prefs;
        };
        match document(path) {
            Ok(config) => {
                prefs.muted |= config
                    .get("audio")
                    .and_then(|t| t.get("muted"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                prefs.settings.pause_on_focus_loss = config
                    .get("emulation")
                    .and_then(|t| t.get("pause_on_focus_loss"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let mut candidate = prefs.settings;
                for (i, button) in BUTTONS.iter().enumerate() {
                    if let Some(code) = config
                        .get("controls")
                        .and_then(|v| v.get(button.to_lowercase()))
                        .and_then(|v| v.as_str())
                        .and_then(key_code)
                    {
                        candidate.controls[i] = code;
                    }
                }
                if candidate.validate().is_ok() {
                    prefs.settings = candidate;
                }
                candidate = prefs.settings;
                for action in ACTIONS {
                    if let Some(shortcut) = config
                        .get("shortcuts")
                        .and_then(|v| v.get(action.id()))
                        .and_then(|v| v.as_str())
                        .and_then(Shortcut::parse)
                    {
                        candidate.shortcuts[action as usize] = shortcut;
                    }
                }
                if candidate.validate().is_ok() {
                    prefs.settings = candidate;
                }
            }
            Err(error) => eprintln!("gbterm-gui: could not read {}: {error}", path.display()),
        }
        prefs
    }

    pub fn toggle_mute(&mut self) -> io::Result<()> {
        self.muted = !self.muted;
        if self.mute_override {
            return Ok(());
        }
        self.write(|config| {
            table(config, "audio")?["muted"] = toml_edit::value(self.muted);
            if !config.contains_key("emulation") {
                table(config, "emulation")?["pause_on_focus_loss"] =
                    toml_edit::value(self.settings.pause_on_focus_loss);
            }
            Ok(())
        })
    }

    pub fn apply(&mut self, settings: Settings) -> Result<(), &'static str> {
        settings.validate()?;
        self.write(|config| {
            let controls = table(config, "controls")?;
            for (button, code) in BUTTONS.iter().zip(settings.controls) {
                controls[&button.to_lowercase()] = toml_edit::value(key_name(code).unwrap());
            }
            let shortcuts = table(config, "shortcuts")?;
            for action in ACTIONS {
                shortcuts[action.id()] =
                    toml_edit::value(settings.shortcuts[action as usize].name());
            }
            table(config, "emulation")?["pause_on_focus_loss"] =
                toml_edit::value(settings.pause_on_focus_loss);
            Ok(())
        })
        .map_err(|error| {
            eprintln!("gbterm-gui: could not save settings: {error}");
            "Could not write config.toml. Changes were not applied."
        })?;
        self.settings = settings;
        Ok(())
    }

    fn write(&self, edit: impl FnOnce(&mut DocumentMut) -> io::Result<()>) -> io::Result<()> {
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| io::Error::other("no configuration directory"))?;
        let mut config = document(path)?;
        edit(&mut config)?;
        let dir = path.parent().expect("config path has a parent");
        fs::create_dir_all(dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(config.to_string().as_bytes())?;
        temp.persist(path)?;
        Ok(())
    }
}

fn table<'a>(config: &'a mut DocumentMut, name: &str) -> io::Result<&'a mut toml_edit::Item> {
    if !config.contains_key(name) {
        config[name] = toml_edit::table();
    }
    if !config[name].is_table_like() {
        return Err(io::Error::other(format!(
            "expected a [{name}] table in config.toml"
        )));
    }
    Ok(&mut config[name])
}

fn document(path: &std::path::Path) -> io::Result<DocumentMut> {
    match fs::read_to_string(path) {
        Ok(text) => text
            .parse()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(DocumentMut::new()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_restart_and_session_overrides_never_overwrite_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gbterm/config.toml");
        let load = |flag| Preferences::read(Some(path.clone()), flag);
        let mut prefs = load(false);
        assert!(prefs.settings.pause_on_focus_loss);
        assert!(!prefs.muted);
        prefs.toggle_mute().unwrap();
        assert!(load(false).muted);
        let original = "[emulation]\npause_on_focus_loss = false\n[shortcuts]\npause = 'Super+P'\n";
        fs::write(&path, original).unwrap();
        let mut temporary = load(true);
        assert!(temporary.muted);
        temporary.toggle_mute().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        load(false).toggle_mute().unwrap();
        assert!(load(false).muted);
        assert!(!load(false).settings.pause_on_focus_loss);
        assert_eq!(
            document(&path).unwrap()["shortcuts"]["pause"].as_str(),
            Some("Super+P")
        );
    }
}
