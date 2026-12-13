use std::fs;
use std::io;
use std::path::PathBuf;

use toml_edit::DocumentMut;

pub(crate) struct Preferences {
    pub muted: bool,
    pub pause_on_focus_loss: bool,
    #[cfg(any(target_os = "macos", test))]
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

    fn read(path: Option<PathBuf>, mute_override: bool) -> Self {
        let mut prefs = Self {
            muted: mute_override,
            pause_on_focus_loss: true,
            #[cfg(any(target_os = "macos", test))]
            path: None,
        };
        let Some(path) = path else { return prefs };
        match document(&path) {
            Ok(config) => {
                prefs.muted |= config
                    .get("audio")
                    .and_then(|t| t.get("muted"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                prefs.pause_on_focus_loss = config
                    .get("emulation")
                    .and_then(|t| t.get("pause_on_focus_loss"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                #[cfg(any(target_os = "macos", test))]
                if !mute_override {
                    prefs.path = Some(path);
                }
            }
            Err(error) => eprintln!("gbterm-gui: could not read {}: {error}", path.display()),
        }
        prefs
    }

    #[cfg(any(target_os = "macos", test))]
    pub fn toggle_mute(&mut self) -> io::Result<()> {
        use std::io::Write;

        self.muted = !self.muted;
        let Some(path) = &self.path else {
            return Ok(());
        };
        let mut config = document(path)?;
        if config
            .get("audio")
            .is_some_and(|audio| !audio.is_table_like())
        {
            return Err(io::Error::other("expected an [audio] table in config.toml"));
        }
        if !config.contains_key("audio") {
            config["audio"] = toml_edit::table();
        }
        config["audio"]["muted"] = toml_edit::value(self.muted);
        if !config.contains_key("emulation") {
            config["emulation"] = toml_edit::table();
            config["emulation"]["pause_on_focus_loss"] = toml_edit::value(self.pause_on_focus_loss);
        }
        let dir = path.parent().expect("config path has a parent");
        fs::create_dir_all(dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(config.to_string().as_bytes())?;
        temp.persist(path)?;
        Ok(())
    }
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
        assert!(prefs.pause_on_focus_loss);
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
        assert!(!load(false).pause_on_focus_loss);
        assert_eq!(
            document(&path).unwrap()["shortcuts"]["pause"].as_str(),
            Some("Super+P")
        );
    }
}
