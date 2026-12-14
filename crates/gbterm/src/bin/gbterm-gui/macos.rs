use muda::accelerator::Accelerator;
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem as Native, Submenu};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn};
use objc2_foundation::NSString;
use winit::event_loop::EventLoopProxy;

use crate::worker::Event;

use crate::bindings::{ACTIONS, Action, Settings, Shortcut};

pub(crate) enum MenuMode {
    Game,
    Library,
    Settings,
    Disabled,
}

pub(crate) struct MenuBar {
    _root: Menu,
    items: [MenuItem; crate::bindings::ACTION_COUNT],
    return_to_library: MenuItem,
}

fn accelerator(shortcut: Shortcut) -> Accelerator {
    shortcut.name().parse().expect("validated shortcut")
}

impl MenuBar {
    pub fn install(events: EventLoopProxy<Event>, settings: Settings) -> muda::Result<Self> {
        let items = ACTIONS.map(|action| {
            let title = match action {
                Action::Settings => "Settings…",
                Action::Pause => "Pause",
                Action::Mute => "Mute",
                Action::Fullscreen => "Enter Full Screen",
                Action::Quit => "Quit gbterm",
                Action::Library => "ROM Library…",
                Action::Open => "Open ROM…",
            };
            MenuItem::with_id(
                action.id(),
                title,
                true,
                Some(accelerator(settings.shortcuts[action as usize])),
            )
        });
        let [settings, pause, mute, fullscreen, quit, library, open] = &items;
        let return_to_library = MenuItem::with_id("return", "Return to Library", true, None);
        let app = Submenu::with_items(
            "gbterm",
            true,
            &[
                &Native::about(Some("About gbterm"), None),
                &Native::separator(),
                settings,
                &Native::separator(),
                &Native::hide(Some("Hide gbterm")),
                &Native::hide_others(None),
                &Native::show_all(None),
                &Native::separator(),
                quit,
            ],
        )?;
        let file = Submenu::with_items(
            "File",
            true,
            &[
                open,
                library,
                &Native::separator(),
                &return_to_library,
                &Native::close_window(None),
            ],
        )?;
        let emulation = Submenu::with_items("Emulation", true, &[pause, mute])?;
        let window = Submenu::with_items(
            "Window",
            true,
            &[&Native::minimize(None), &Native::maximize(None), fullscreen],
        )?;
        let root = Menu::with_items(&[&app, &file, &emulation, &window])?;
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if event.id.0 == "return" {
                let _ = events.send_event(Event::ReturnToLibrary);
            } else if let Some(action) =
                ACTIONS.into_iter().find(|action| action.id() == event.id.0)
            {
                let _ = events.send_event(Event::Action(action));
            }
        }));
        root.init_for_nsapp();
        window.set_as_windows_menu_for_nsapp();
        Ok(Self {
            _root: root,
            items,
            return_to_library,
        })
    }

    pub fn shortcuts(&self, settings: Settings) -> muda::Result<()> {
        for (item, shortcut) in self.items.iter().zip(settings.shortcuts) {
            item.set_accelerator(Some(accelerator(shortcut)))?;
        }
        Ok(())
    }

    pub fn update(&self, paused: bool, muted: bool, fullscreen: bool, mode: MenuMode) {
        self.items[Action::Pause as usize].set_text(if paused { "Resume" } else { "Pause" });
        self.items[Action::Mute as usize].set_text(if muted { "Unmute" } else { "Mute" });
        self.items[Action::Fullscreen as usize].set_text(if fullscreen {
            "Exit Full Screen"
        } else {
            "Enter Full Screen"
        });
        self.return_to_library
            .set_enabled(matches!(mode, MenuMode::Game));
        for (action, item) in ACTIONS.into_iter().zip(&self.items) {
            item.set_enabled(match mode {
                MenuMode::Game => true,
                MenuMode::Library => {
                    matches!(action, Action::Open | Action::Library | Action::Quit)
                }
                MenuMode::Settings => matches!(action, Action::Settings | Action::Quit),
                MenuMode::Disabled => false,
            });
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
