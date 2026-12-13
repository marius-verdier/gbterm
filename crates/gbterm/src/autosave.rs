use std::io;
use std::path::Path;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gb_core::gameboy::GameBoy;

use crate::{GameFile, battery_save};

const QUIET: Duration = Duration::from_secs(2);
const MAX_DELAY: Duration = Duration::from_secs(30);
const CHECK_WRITER: Duration = Duration::from_millis(20);

struct Pending {
    first: Instant,
    last: Instant,
}

pub(super) struct Autosave {
    saved: Vec<u8>,
    observed: Vec<u8>,
    pending: Option<Pending>,
    writer: Option<JoinHandle<io::Result<Vec<u8>>>>,
}

impl Autosave {
    pub(super) fn new(game: &GameBoy) -> Self {
        let saved = game.battery_ram().unwrap_or_default().to_vec();
        Self {
            observed: saved.clone(),
            saved,
            pending: None,
            writer: None,
        }
    }

    fn observe(&mut self, ram: &[u8], now: Instant) {
        if ram == self.observed {
            return;
        }
        self.observed.copy_from_slice(ram);
        // Even a return to the old baseline matters while its replacement is in flight.
        if self.writer.is_none() && ram == self.saved {
            self.pending = None;
        } else {
            self.pending
                .get_or_insert(Pending {
                    first: now,
                    last: now,
                })
                .last = now;
        }
    }

    fn complete(&mut self) -> io::Result<()> {
        if let Some(writer) = self.writer.take() {
            self.saved = writer
                .join()
                .map_err(|_| io::Error::other("battery save worker stopped unexpectedly"))??;
            if self.saved == self.observed {
                self.pending = None;
            }
        }
        Ok(())
    }

    fn start(&mut self, rom: &Path, path: &Path) -> io::Result<()> {
        let data = self.observed.clone();
        let (rom, path) = (rom.to_owned(), path.to_owned());
        self.writer = Some(
            thread::Builder::new()
                .name("gb-battery-save".into())
                .spawn(move || {
                    battery_save::write(&data, &rom, &path)?;
                    Ok(data)
                })?,
        );
        Ok(())
    }
}

impl GameFile {
    /// Observe cartridge RAM after emulation and return the next wakeup when paused.
    pub fn poll_autosave(&mut self, now: Instant) -> io::Result<Option<Duration>> {
        let Some(ram) = self.game.battery_ram() else {
            return Ok(None);
        };
        let state = &mut self.autosave;
        state.observe(ram, now);
        if let Some(writer) = &state.writer {
            if !writer.is_finished() {
                return Ok(Some(CHECK_WRITER));
            }
            if let Err(error) = state.complete() {
                // Wait for an explicit retry, a further change or a clean exit.
                state.pending = None;
                if ram != state.saved {
                    return Err(error);
                }
            }
        }
        let Some(pending) = &state.pending else {
            return Ok(None);
        };
        let deadline = (pending.last + QUIET).min(pending.first + MAX_DELAY);
        if now < deadline {
            return Ok(Some(deadline - now));
        }
        state.pending = None;
        state.start(&self.rom, &self.save)?;
        Ok(Some(CHECK_WRITER))
    }

    /// Retry a failed autosave without waiting for another RAM change.
    pub fn retry_autosave(&mut self) -> io::Result<()> {
        let Some(ram) = self.game.battery_ram() else {
            return Ok(());
        };
        let state = &mut self.autosave;
        if state.writer.is_none() && ram != state.saved {
            state.observed.copy_from_slice(ram);
            state.pending = None;
            state.start(&self.rom, &self.save)?;
        }
        Ok(())
    }

    /// Drain background work and persist the latest changes before leaving a session.
    pub fn flush_changes(&mut self) -> io::Result<()> {
        self.flush(false)
    }

    /// Explicit saves (terminal play) also create an untouched battery file.
    pub fn save(&mut self) -> io::Result<()> {
        self.flush(true)
    }

    fn flush(&mut self, force: bool) -> io::Result<()> {
        let Some(ram) = self.game.battery_ram() else {
            return Ok(());
        };
        let state = &mut self.autosave;
        state.pending = None;
        state.observed.copy_from_slice(ram);
        // Serialize the final write with the earlier snapshot. If that write
        // failed but RAM reverted, the previous file already has the right data.
        let previous = state.complete();
        if !force && ram == state.saved {
            return Ok(());
        }
        previous?;
        battery_save::write(ram, &self.rom, &self.save)?;
        state.saved.copy_from_slice(ram);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::MetadataExt;

    fn session(kind: u8) -> (tempfile::TempDir, GameFile) {
        let dir = tempfile::tempdir().unwrap();
        let rom = dir.path().join("game.gb");
        let mut bytes = vec![0; 0x8000];
        bytes[0x147] = kind;
        bytes[0x149] = 2;
        fs::write(&rom, bytes).unwrap();
        (dir, GameFile::open(&rom).unwrap())
    }

    fn change(file: &mut GameFile, value: u8) {
        file.game.load_battery_ram(&[value; 8192]).unwrap();
    }

    #[test]
    fn untouched_volatile_and_reverted_ram_create_no_files() {
        for kind in [0x02, 0x03] {
            let (dir, mut file) = session(kind);
            let now = Instant::now();
            assert_eq!(file.poll_autosave(now).unwrap(), None);
            if let Some(ram) = file.game.battery_ram() {
                let initial = ram.to_vec();
                change(&mut file, 42);
                assert_eq!(file.poll_autosave(now).unwrap(), Some(QUIET));
                file.game.load_battery_ram(&initial).unwrap();
                assert_eq!(file.poll_autosave(now + QUIET).unwrap(), None);
            }
            file.flush_changes().unwrap();
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn quiet_period_restarts_and_reloading_does_not_rewrite_the_save() {
        let (dir, mut file) = session(3);
        let now = Instant::now();
        change(&mut file, 1);
        file.poll_autosave(now).unwrap();
        change(&mut file, 2);
        file.poll_autosave(now + Duration::from_secs(1)).unwrap();
        assert_eq!(
            file.poll_autosave(now + Duration::from_millis(2999))
                .unwrap(),
            Some(Duration::from_millis(1))
        );
        assert!(!file.save.exists());
        file.poll_autosave(now + Duration::from_secs(3)).unwrap();
        file.autosave.complete().unwrap();
        let original = fs::metadata(&file.save).unwrap().ino();
        file.flush_changes().unwrap();
        let mut reopened = GameFile::open(&file.rom).unwrap();
        assert_eq!(reopened.game.battery_ram().unwrap(), &[2; 8192]);
        assert_eq!(reopened.poll_autosave(now).unwrap(), None);
        reopened.flush_changes().unwrap();
        assert_eq!(fs::metadata(&file.save).unwrap().ino(), original);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn continuous_changes_write_at_thirty_seconds_and_replace_one_save() {
        let (dir, mut file) = session(3);
        let now = Instant::now();
        for second in 0..=30 {
            change(&mut file, second as u8 + 1);
            file.poll_autosave(now + Duration::from_secs(second))
                .unwrap();
            assert_eq!(file.autosave.writer.is_some(), second == 30);
        }
        file.autosave.complete().unwrap();
        assert_eq!(fs::read(&file.save).unwrap(), vec![31; 8192]);
        change(&mut file, 32);
        file.flush_changes().unwrap();
        assert_eq!(fs::read(&file.save).unwrap(), vec![32; 8192]);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn returning_to_the_old_baseline_during_a_write_needs_another_save() {
        let (_dir, mut file) = session(3);
        let initial = file.game.battery_ram().unwrap().to_vec();
        let now = Instant::now();
        change(&mut file, 42);
        file.poll_autosave(now).unwrap();
        file.poll_autosave(now + QUIET).unwrap();
        file.game.load_battery_ram(&initial).unwrap();
        file.poll_autosave(now + QUIET).unwrap();
        file.autosave.complete().unwrap();
        assert_eq!(fs::read(&file.save).unwrap(), vec![42; 8192]);
        assert_eq!(file.poll_autosave(now + QUIET).unwrap(), Some(QUIET));
        file.poll_autosave(now + QUIET * 2).unwrap();
        file.autosave.complete().unwrap();
        assert_eq!(fs::read(&file.save).unwrap(), initial);
    }

    #[test]
    fn slow_storage_does_not_block_polling_or_reset_a_new_change_deadline() {
        let (_dir, mut file) = session(3);
        let now = Instant::now();
        let (release, blocked) = std::sync::mpsc::channel();
        let snapshot = file.game.battery_ram().unwrap().to_vec();
        file.autosave.writer = Some(thread::spawn(move || {
            blocked.recv_timeout(Duration::from_secs(5)).unwrap();
            Ok(snapshot)
        }));
        change(&mut file, 10);
        assert_eq!(file.poll_autosave(now).unwrap(), Some(CHECK_WRITER));
        change(&mut file, 11);
        assert_eq!(file.poll_autosave(now + QUIET).unwrap(), Some(CHECK_WRITER));
        release.send(()).unwrap();
        file.autosave.complete().unwrap();
        file.poll_autosave(now + QUIET * 2).unwrap();
        file.autosave.complete().unwrap();
        assert_eq!(fs::read(&file.save).unwrap(), vec![11; 8192]);
    }

    #[test]
    fn exit_waits_for_the_snapshot_then_writes_the_latest_ram() {
        let (_dir, mut file) = session(3);
        let now = Instant::now();
        change(&mut file, 1);
        file.poll_autosave(now).unwrap();
        file.poll_autosave(now + QUIET).unwrap();
        change(&mut file, 2);
        file.flush_changes().unwrap();
        assert_eq!(fs::read(&file.save).unwrap(), vec![2; 8192]);
        assert_eq!(file.poll_autosave(now + QUIET).unwrap(), None);
    }
}
