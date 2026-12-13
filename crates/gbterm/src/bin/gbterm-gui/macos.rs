use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem as Native, Submenu};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn};
use objc2_foundation::NSString;
use winit::event_loop::EventLoopProxy;

use crate::worker::Event;

pub(crate) struct MenuBar {
    _root: Menu,
    pause: MenuItem,
    mute: MenuItem,
    quit: MenuItem,
}

impl MenuBar {
    pub fn install(events: EventLoopProxy<Event>) -> muda::Result<Self> {
        let command = Modifiers::SUPER;
        // Route Quit through the same save acknowledgment as the window close button.
        let quit = MenuItem::with_id(
            "quit",
            "Quit gbterm",
            true,
            Some(Accelerator::new(Some(command), Code::KeyQ)),
        );
        let app = Submenu::with_items(
            "gbterm",
            true,
            &[
                &Native::about(Some("About gbterm"), None),
                &Native::separator(),
                &Native::hide(Some("Hide gbterm")),
                &Native::hide_others(None),
                &Native::show_all(None),
                &Native::separator(),
                &quit,
            ],
        )?;
        let file = Submenu::with_items("File", true, &[&Native::close_window(None)])?;
        let pause = MenuItem::with_id(
            "pause",
            "Pause",
            true,
            Some(Accelerator::new(Some(command), Code::KeyP)),
        );
        let mute = MenuItem::with_id(
            "mute",
            "Mute",
            true,
            Some(Accelerator::new(
                Some(command | Modifiers::SHIFT),
                Code::KeyM,
            )),
        );
        let emulation = Submenu::with_items("Emulation", true, &[&pause, &mute])?;
        let window = Submenu::with_items(
            "Window",
            true,
            &[
                &Native::minimize(None),
                &Native::maximize(None),
                &Native::fullscreen(None),
            ],
        )?;
        let root = Menu::with_items(&[&app, &file, &emulation, &window])?;
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let action = match event.id.0.as_str() {
                "pause" => Event::TogglePause,
                "mute" => Event::ToggleMute,
                "quit" => Event::Quit,
                _ => return,
            };
            let _ = events.send_event(action);
        }));
        root.init_for_nsapp();
        window.set_as_windows_menu_for_nsapp();
        Ok(Self {
            _root: root,
            pause,
            mute,
            quit,
        })
    }

    pub fn update(&self, paused: bool, muted: bool, saving: bool) {
        self.pause.set_text(if paused { "Resume" } else { "Pause" });
        self.mute.set_text(if muted { "Unmute" } else { "Mute" });
        for item in [&self.pause, &self.mute, &self.quit] {
            item.set_enabled(!saving);
        }
    }
}

pub(crate) fn retry_save(error: &str) -> bool {
    let main = MainThreadMarker::new().expect("window events run on the main thread");
    let alert = NSAlert::new(main);
    alert.setMessageText(&NSString::from_str("Couldn’t save your game"));
    alert.setInformativeText(&NSString::from_str(&format!(
        "{error}\n\nCheck the save location and retry, or cancel to keep playing."
    )));
    alert.addButtonWithTitle(&NSString::from_str("Retry"));
    alert.addButtonWithTitle(&NSString::from_str("Cancel"));
    alert.runModal() == NSAlertFirstButtonReturn
}
