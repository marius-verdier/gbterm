use std::io;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gb_core::{gameboy::GameBoy, joypad::Button};
use gbterm::{Framebuffer, GameFile, playback::Playback};
use winit::event_loop::EventLoopProxy;

pub(crate) enum Event {
    Frame,
    AudioWarning(Option<String>),
    #[cfg(target_os = "macos")]
    Action(crate::bindings::Action),
    #[cfg(target_os = "macos")]
    SettingsTarget(winit::window::WindowId, crate::settings::Target),
    #[cfg(target_os = "macos")]
    Library(winit::window::WindowId, crate::library::Command),
    #[cfg(target_os = "macos")]
    ReturnToLibrary,
    Saved,
    SaveFailed(String),
    AutosaveFailed(String),
}

pub(crate) enum Input {
    Button(Button, bool),
    ReleaseAll,
    Pause,
    Resume,
    Mute(bool),
    Flush,
    RetrySave,
    Shutdown,
}

pub(crate) struct Worker {
    pub input: Sender<Input>,
    pub frames: Receiver<Box<Framebuffer>>,
    handle: JoinHandle<io::Result<()>>,
}

impl Worker {
    pub fn start(file: GameFile, mute: bool, events: EventLoopProxy<Event>) -> io::Result<Self> {
        let (input, commands) = mpsc::channel();
        let (updates, frames) = mpsc::sync_channel(1);
        let handle = thread::Builder::new()
            .name("gb-emulation".into())
            .spawn(move || {
                run(file, mute, commands, updates, |event| {
                    events.send_event(event).is_ok()
                })
            })?;
        Ok(Self {
            input,
            frames,
            handle,
        })
    }

    pub fn finish(self) -> io::Result<()> {
        let _ = self.input.send(Input::Shutdown);
        self.handle
            .join()
            .map_err(|_| io::Error::other("emulation worker stopped unexpectedly"))?
    }
}

fn run(
    mut file: GameFile,
    mute: bool,
    commands: Receiver<Input>,
    updates: SyncSender<Box<Framebuffer>>,
    mut notify: impl FnMut(Event) -> bool,
) -> io::Result<()> {
    let mut playback = Playback::new(&mut file.game, mute);
    if playback.warning().is_some() {
        report_audio_warning(&playback, &mut notify);
    }
    let mut paused = false;
    let mut wait = Duration::ZERO;

    loop {
        let wakeup = match file.poll_autosave(Instant::now()) {
            Ok(wakeup) => wakeup,
            Err(error) => {
                if !notify(Event::AutosaveFailed(error.to_string())) {
                    return Err(error);
                }
                None
            }
        };
        let command = match (paused, wakeup) {
            (true, None) => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
            (true, Some(delay)) => commands.recv_timeout(delay),
            (false, _) => commands.recv_timeout(wakeup.map_or(wait, |delay| delay.min(wait))),
        };
        match command {
            Ok(Input::Button(button, pressed)) if !paused => {
                if pressed {
                    file.game.press_button(button);
                } else {
                    file.game.release_button(button);
                }
            }
            Ok(Input::ReleaseAll) => release_buttons(&mut file.game),
            Ok(Input::Pause) => {
                release_buttons(&mut file.game);
                playback.pause();
                paused = true;
            }
            Ok(Input::Resume) if paused => {
                playback.resume();
                paused = false;
            }
            Ok(Input::Mute(muted)) => {
                drop(playback);
                file.game.set_audio_sample_rate(0);
                playback = Playback::new(&mut file.game, muted);
                report_audio_warning(&playback, &mut notify);
            }
            Ok(Input::RetrySave) => {
                if let Err(error) = file.retry_autosave()
                    && !notify(Event::AutosaveFailed(error.to_string()))
                {
                    return Err(error);
                }
            }
            Ok(Input::Flush) => {
                release_buttons(&mut file.game);
                playback.pause();
                paused = true;
                match file.flush_changes() {
                    Ok(()) => {
                        // Stay paused until the UI confirms the next ROM loaded.
                        if !notify(Event::Saved) {
                            return Ok(());
                        }
                    }
                    Err(error) => {
                        if !notify(Event::SaveFailed(error.to_string())) {
                            return Err(error);
                        }
                    }
                }
            }
            Ok(Input::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Input::Button(..) | Input::Resume) | Err(RecvTimeoutError::Timeout) => {}
        }
        if paused {
            continue;
        }

        let update = playback.advance(&mut file.game);
        wait = update.wait;
        if update.warning_changed {
            report_audio_warning(&playback, &mut notify);
        }
        if update.frame_ready {
            // Bound pending frames so resize and window drawing never stall audio.
            match updates.try_send(Box::new(*file.game.framebuffer())) {
                Ok(()) => {
                    if !notify(Event::Frame) {
                        break;
                    }
                }
                Err(TrySendError::Full(_)) => {}
                Err(TrySendError::Disconnected(_)) => break,
            }
        }
    }
    file.flush_changes()
}

fn release_buttons(game: &mut GameBoy) {
    for button in [
        Button::Up,
        Button::Down,
        Button::Left,
        Button::Right,
        Button::A,
        Button::B,
        Button::Select,
        Button::Start,
    ] {
        game.release_button(button);
    }
}

fn report_audio_warning(playback: &Playback, notify: &mut impl FnMut(Event) -> bool) {
    if let Some(warning) = playback.warning() {
        eprintln!("gbterm-gui: {warning}");
    }
    notify(Event::AudioWarning(
        playback.warning().map(|warning| warning.to_string()),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn session() -> (tempfile::TempDir, GameFile) {
        let dir = tempfile::tempdir().unwrap();
        let rom = dir.path().join("test.gb");
        let mut rom_bytes = vec![0; 0x8000];
        rom_bytes[0x100..0x102].copy_from_slice(&[0x18, 0xfe]); // JR -2
        rom_bytes[0x147] = 0x03; // MBC1 + RAM + battery
        rom_bytes[0x149] = 0x02; // 8 KiB RAM
        fs::write(&rom, rom_bytes).unwrap();
        (dir, GameFile::open(&rom).unwrap())
    }

    #[test]
    fn library_flush_allows_reload_or_resuming_after_a_bad_selection() {
        let (dir, mut file) = session();
        let rom = dir.path().join("test.gb");
        let bad = dir.path().join("broken.gb");
        fs::write(&bad, b"invalid").unwrap();
        file.game.load_battery_ram(&[0x52; 8192]).unwrap();
        let (input, commands) = mpsc::channel();
        let (updates, _frames) = mpsc::sync_channel(1);
        let (notify, events) = mpsc::channel();
        input.send(Input::Pause).unwrap();
        input.send(Input::Flush).unwrap();
        let worker = thread::spawn(move || {
            run(file, true, commands, updates, |event| {
                notify.send(event).is_ok()
            })
        });
        let timeout = Duration::from_secs(2);
        assert!(matches!(events.recv_timeout(timeout), Ok(Event::Saved)));
        let library = crate::library::Catalog::scan(dir.path());
        assert_eq!(library.files, vec![bad, rom]);
        assert!(GameFile::open(&library.files[0]).is_err());
        let reopened = GameFile::open(&library.files[1]).unwrap();
        assert_eq!(reopened.game.battery_ram().unwrap(), &[0x52; 8192]);
        input.send(Input::Resume).unwrap();
        assert!(matches!(events.recv_timeout(timeout), Ok(Event::Frame)));
        input.send(Input::Shutdown).unwrap();
        worker.join().unwrap().unwrap();
    }

    #[test]
    fn paused_autosave_can_fail_and_retry_without_quitting() {
        let (dir, mut file) = session();
        let save = dir.path().join("test.sav");
        fs::create_dir(&save).unwrap();
        file.game.load_battery_ram(&[0x11; 8192]).unwrap();

        let (input, commands) = mpsc::channel();
        let (updates, _frames) = mpsc::sync_channel(1);
        let (notify, events) = mpsc::channel();
        input.send(Input::Pause).unwrap();
        let worker = thread::spawn(move || {
            run(file, true, commands, updates, |event| {
                notify.send(event).is_ok()
            })
        });
        let deadline = Duration::from_secs(5);
        let Ok(Event::AutosaveFailed(message)) = events.recv_timeout(deadline) else {
            panic!("expected an autosave failure while paused");
        };
        assert!(message.contains("test.sav"));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        fs::remove_dir(&save).unwrap();
        input.send(Input::RetrySave).unwrap();
        let start = Instant::now();
        while !save.exists() && start.elapsed() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read(save).unwrap(), vec![0x11; 8192]);
        input.send(Input::Resume).unwrap();
        assert!(matches!(events.recv_timeout(deadline), Ok(Event::Frame)));
        input.send(Input::Shutdown).unwrap();
        worker.join().unwrap().unwrap();
    }

    #[test]
    fn muted_pause_stops_frames_and_save_failure_allows_retry_with_live_ram() {
        let (dir, mut file) = session();
        let save = dir.path().join("test.sav");
        let ram = vec![0x42; 8192];
        file.game.load_battery_ram(&ram).unwrap();

        let (input, commands) = mpsc::channel();
        let (updates, frames) = mpsc::sync_channel(1);
        let (notify, events) = mpsc::channel();
        input.send(Input::Pause).unwrap();
        let worker = thread::spawn(move || {
            run(file, true, commands, updates, |event| {
                notify.send(event).is_ok()
            })
        });

        let frame_window = Duration::from_millis(75);
        let deadline = Duration::from_secs(2);
        assert_eq!(
            events.recv_timeout(frame_window).err(),
            Some(RecvTimeoutError::Timeout)
        );
        input.send(Input::Resume).unwrap();
        assert!(matches!(events.recv_timeout(deadline), Ok(Event::Frame)));
        // Leave the last frame queued so Frame cannot race ahead of the save acknowledgment.

        fs::create_dir(&save).unwrap();
        input.send(Input::Flush).unwrap();
        let Ok(Event::SaveFailed(message)) = events.recv_timeout(deadline) else {
            panic!("expected a recoverable save failure");
        };
        assert!(message.contains("test.sav"));
        frames.try_recv().unwrap();
        assert_eq!(
            events.recv_timeout(frame_window).err(),
            Some(RecvTimeoutError::Timeout)
        );

        fs::remove_dir(&save).unwrap();
        input.send(Input::Flush).unwrap();
        assert!(matches!(events.recv_timeout(deadline), Ok(Event::Saved)));
        input.send(Input::Shutdown).unwrap();
        worker.join().unwrap().unwrap();
        assert_eq!(fs::read(save).unwrap(), ram);
    }
}
