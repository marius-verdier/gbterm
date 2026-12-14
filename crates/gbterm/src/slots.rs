//! Named battery saves live independently of ROM paths. An empty slot directory
//! is the entire record until the existing autosave writer observes a change.
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use gb_core::{cartridge::Cartridge, gameboy::GameBoy};
use sha2::{Digest, Sha256};

use crate::GameFile;

pub struct SaveSlots {
    directory: PathBuf,
    names: Vec<String>,
}

pub struct NamedSlot {
    directory: PathBuf,
    name: String,
}

fn storage() -> io::Result<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::home_dir().map(|home| {
                if cfg!(target_os = "macos") {
                    home.join("Library/Application Support")
                } else {
                    home.join(".local/share")
                }
            })
        })
        .map(|base| base.join("gbterm/saves"))
        .ok_or_else(|| io::Error::other("Cannot locate the save folder. Set XDG_DATA_HOME."))
}

fn fingerprint(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut hash = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(hash, "{byte:02x}").unwrap();
    }
    hash
}

fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && name.chars().count() <= 40
        && !name.eq_ignore_ascii_case("Default")
        && !matches!(name, "." | "..")
        && !name.contains(['/', '\\', ':'])
        && !name.contains(char::is_control)
}

impl SaveSlots {
    /// Only inspect the selected ROM. Do not load Default or create anything on disk.
    pub fn for_rom(rom: &Path) -> io::Result<Option<Self>> {
        Self::read(rom, &storage()?)
    }

    fn read(rom: &Path, root: &Path) -> io::Result<Option<Self>> {
        let bytes = fs::read(rom)?;
        let directory = root.join(fingerprint(&bytes));
        let cartridge = Cartridge::new(bytes)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid Game Boy ROM"))?;
        if GameBoy::new(cartridge).battery_ram().is_none() {
            return Ok(None);
        }
        let mut names = Vec::new();
        match fs::read_dir(&directory) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry?;
                    let filename = entry.file_name();
                    if let Some(name) = filename.to_str().and_then(|s| s.strip_suffix(".slot"))
                        && valid(name)
                        && entry.file_type()?.is_dir()
                    {
                        names.push(name.to_owned());
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        names.sort_by_cached_key(|s| s.to_lowercase());
        Ok(Some(Self { directory, names }))
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    pub fn index_of(&self, slot: &NamedSlot) -> Option<usize> {
        if self.directory != slot.directory {
            return None;
        }
        self.names.iter().position(|name| name == slot.name())
    }

    pub fn slot(&self, index: usize) -> Option<NamedSlot> {
        Some(NamedSlot {
            directory: self.directory.clone(),
            name: self.names.get(index)?.clone(),
        })
    }

    pub fn create(&mut self, name: &str) -> io::Result<usize> {
        let name = name.trim();
        if !valid(name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Use 1–40 characters. Avoid Default, path separators and control characters.",
            ));
        }
        let key = name.to_lowercase();
        let index = self
            .names
            .binary_search_by_key(&key, |s| s.to_lowercase())
            .err()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "This save name is already in use.",
                )
            })?;
        fs::create_dir_all(&self.directory)?;
        // Exclusive creation also protects slots created since the last refresh.
        fs::create_dir(self.directory.join(format!("{name}.slot")))?;
        self.names.insert(index, name.to_owned());
        Ok(index)
    }
}

impl NamedSlot {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn open(&self, rom: &Path) -> io::Result<GameFile> {
        // Check the exact bytes passed to the emulator, even if the file was
        // replaced between selecting the row and finishing the previous save.
        let bytes = fs::read(rom)?;
        if self.directory.file_name() != Some(fingerprint(&bytes).as_ref()) {
            return Err(io::Error::other(
                "The ROM changed. Refresh the library and select it again.",
            ));
        }
        let slot = self.directory.join(format!("{}.slot", self.name));
        if !fs::symlink_metadata(&slot)?.is_dir() {
            return Err(io::Error::other("Invalid save slot. Refresh the library."));
        }
        let cartridge =
            Cartridge::new(bytes).ok_or_else(|| io::Error::other("Invalid Game Boy ROM"))?;
        let title = cartridge.header().title.clone();
        GameFile::with_save(
            rom,
            GameBoy::new(cartridge),
            title,
            slot.join("battery.sav"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let rom = dir.path().join("game.gb");
        let data = dir.path().join("saves");
        let mut bytes = vec![0; 32768];
        bytes[0x147] = 3;
        bytes[0x149] = 2;
        fs::write(&rom, bytes).unwrap();
        (dir, rom, data)
    }

    #[test]
    fn named_saves_start_empty_and_keep_only_the_latest_change() {
        let (_dir, rom, data) = fixture();
        let default = rom.with_extension("sav");
        fs::write(&default, [9; 8192]).unwrap();
        let mut slots = SaveSlots::read(&rom, &data).unwrap().unwrap();
        assert!(!data.exists());
        for (name, value) in [("Zoé", 1), ("Road trip", 2)] {
            let index = slots.create(name).unwrap();
            let slot = slots.slot(index).unwrap();
            let mut file = slot.open(&rom).unwrap();
            assert_eq!(file.game.battery_ram().unwrap(), &[0; 8192]);
            file.flush_changes().unwrap();
            assert_eq!(
                fs::read_dir(file.save.parent().unwrap()).unwrap().count(),
                0
            );
            let reread = SaveSlots::read(&rom, &data).unwrap().unwrap();
            assert_eq!(reread.slot(index).unwrap().name(), name);
            for byte in [4, value] {
                file.game.load_battery_ram(&[byte; 8192]).unwrap();
                file.flush_changes().unwrap();
            }
            let saved = fs::metadata(&file.save).unwrap();
            file.flush_changes().unwrap();
            assert_eq!(fs::metadata(&file.save).unwrap().ino(), saved.ino());
            assert_eq!(
                fs::read_dir(file.save.parent().unwrap()).unwrap().count(),
                1
            );
        }
        let slots = SaveSlots::read(&rom, &data).unwrap().unwrap();
        assert_eq!(slots.names(), ["Road trip", "Zoé"]);
        for (idx, byte) in [(0, 2), (1, 1)] {
            let file = slots.slot(idx).unwrap().open(&rom).unwrap();
            assert_eq!(file.game.battery_ram().unwrap(), &[byte; 8192]);
        }
        assert_eq!(
            GameFile::open(&rom).unwrap().game.battery_ram().unwrap(),
            &[9; 8192]
        );
        assert_eq!(fs::read(default).unwrap(), [9; 8192]);
    }

    #[test]
    fn identical_copies_and_moves_share_slots_but_revisions_do_not() {
        let (dir, rom, data) = fixture();
        let mut slots = SaveSlots::read(&rom, &data).unwrap().unwrap();
        slots.create("First").unwrap();
        let slot = slots.slot(0).unwrap();
        let mut file = slot.open(&rom).unwrap();
        file.game.load_battery_ram(&[7; 8192]).unwrap();
        file.flush_changes().unwrap();
        let moved = dir.path().join("renamed.gb");
        fs::rename(&rom, &moved).unwrap();
        fs::copy(&moved, &rom).unwrap();
        for path in [&moved, &rom] {
            let slots = SaveSlots::read(path, &data).unwrap().unwrap();
            assert_eq!(slots.names(), ["First"]);
            assert_eq!(
                slots
                    .slot(0)
                    .unwrap()
                    .open(path)
                    .unwrap()
                    .game
                    .battery_ram()
                    .unwrap(),
                &[7; 8192]
            );
        }
        let mut bytes = fs::read(&rom).unwrap();
        bytes[32000] = 1;
        fs::write(&rom, bytes).unwrap();
        assert!(slot.open(&rom).is_err());
        assert!(
            SaveSlots::read(&rom, &data)
                .unwrap()
                .unwrap()
                .names()
                .is_empty()
        );
    }

    #[test]
    fn names_are_unique_safe_and_do_not_overwrite_existing_slots() {
        let (_dir, rom, data) = fixture();
        let mut slots = SaveSlots::read(&rom, &data).unwrap().unwrap();
        let mut stale = SaveSlots::read(&rom, &data).unwrap().unwrap();
        for bad in [
            "",
            "  ",
            "Default",
            "DEFAULT",
            ".",
            "..",
            "../extra",
            "a/b",
            "a\nb",
            &"x".repeat(41),
        ] {
            assert!(slots.create(bad).is_err());
        }
        assert!(!data.exists());
        slots.create("  Blue  ").unwrap();
        assert!(slots.create("blue").is_err());
        assert!(stale.create("Blue").is_err());
        assert_eq!(slots.names(), ["Blue"]);
        let slot = slots.slot(0).unwrap();
        let save = slot.open(&rom).unwrap().save;
        fs::write(&save, b"bad").unwrap();
        assert!(slot.open(&rom).is_err());
        assert_eq!(fs::read(&save).unwrap(), b"bad");
        fs::remove_file(&save).unwrap();
        fs::hard_link(&rom, &save).unwrap();
        assert!(slot.open(&rom).is_err());
    }

    #[test]
    fn refresh_tracks_a_slot_across_reordering_and_background_writes() {
        use std::time::{Duration, Instant};
        let (_dir, rom, data) = fixture();
        let mut slots = SaveSlots::read(&rom, &data).unwrap().unwrap();
        slots.create("Second").unwrap();
        let selected = slots.slot(0).unwrap();
        slots.create("First").unwrap();
        let refreshed = SaveSlots::read(&rom, &data).unwrap().unwrap();
        assert_eq!(refreshed.index_of(&selected), Some(1));
        let mut file = selected.open(&rom).unwrap();
        file.game.load_battery_ram(&[8; 8192]).unwrap();
        let now = Instant::now();
        file.poll_autosave(now).unwrap();
        file.poll_autosave(now + Duration::from_secs(3)).unwrap();
        file.flush_changes().unwrap();
        assert_eq!(
            selected.open(&rom).unwrap().game.battery_ram().unwrap(),
            &[8; 8192]
        );
        assert!(!rom.with_extension("sav").exists());
        assert!(!refreshed.slot(0).unwrap().open(&rom).unwrap().save.exists());
    }

    #[test]
    fn no_battery_still_plays_without_storage() {
        let (_dir, rom, data) = fixture();
        fs::write(&rom, [0; 32768]).unwrap();
        assert!(SaveSlots::read(&rom, &data).unwrap().is_none());
        GameFile::open(&rom).unwrap().flush_changes().unwrap();
        assert!(!data.exists());
        assert!(!rom.with_extension("sav").exists());
    }
}
