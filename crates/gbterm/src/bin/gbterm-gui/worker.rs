use std::io;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use gb_core::joypad::Button;
use gbterm::{Framebuffer, GameFile, playback::Playback};
use winit::event_loop::EventLoopProxy;

pub(crate) enum Event {
    Frame,
    AudioWarning(String),
}

pub(crate) enum Input {
    Button(Button, bool),
    ReleaseAll,
    Quit,
}

pub(crate) struct Worker {
    pub input: Sender<Input>,
    pub frames: Receiver<Box<Framebuffer>>,
    handle: JoinHandle<io::Result<()>>,
}

impl Worker {
    pub fn start(
        mut session: GameFile,
        mute: bool,
        events: EventLoopProxy<Event>,
    ) -> io::Result<Self> {
        let (input, commands) = mpsc::channel();
        let (updates, frames) = mpsc::sync_channel(1);
        let handle = thread::Builder::new()
            .name("gb-emulation".into())
            .spawn(move || {
                let mut playback = Playback::new(&mut session.game, mute);
                report_audio_warning(&playback, &events);
                let mut wait = Duration::ZERO;
                loop {
                    match commands.recv_timeout(wait) {
                        Ok(Input::Button(button, true)) => session.game.press_button(button),
                        Ok(Input::Button(button, false)) => session.game.release_button(button),
                        Ok(Input::ReleaseAll) => {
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
                                session.game.release_button(button);
                            }
                        }
                        Ok(Input::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    let update = playback.advance(&mut session.game);
                    wait = update.wait;
                    if update.warning_changed {
                        report_audio_warning(&playback, &events);
                    }
                    if update.frame_ready {
                        // Bound pending frames so resize and window drawing never stall audio.
                        match updates.try_send(Box::new(*session.game.framebuffer())) {
                            Ok(()) => {
                                if events.send_event(Event::Frame).is_err() {
                                    break;
                                }
                            }
                            Err(TrySendError::Full(_)) => {}
                            Err(TrySendError::Disconnected(_)) => break,
                        }
                    }
                }
                session.save()
            })?;
        Ok(Self {
            input,
            frames,
            handle,
        })
    }

    pub fn finish(self) -> io::Result<()> {
        let _ = self.input.send(Input::Quit);
        self.handle
            .join()
            .map_err(|_| io::Error::other("emulation worker stopped unexpectedly"))?
    }
}

fn report_audio_warning(playback: &Playback, events: &EventLoopProxy<Event>) {
    if let Some(warning) = playback.warning() {
        eprintln!("gbterm-gui: {warning}");
        let _ = events.send_event(Event::AudioWarning(warning.to_string()));
    }
}
