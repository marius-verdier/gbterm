use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};

use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
    sel,
};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSButton, NSColor, NSControlTextEditingDelegate, NSFont,
    NSModalResponseOK, NSOpenPanel, NSPopUpButton, NSScrollView, NSTableColumn, NSTableView,
    NSTableViewDataSource, NSTableViewDelegate, NSTextField, NSView,
};
use objc2_foundation::{
    NSArray, NSIndexSet, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize,
    NSString, NSURL,
};
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

use super::{Catalog, Command, Saves, Selection};
use crate::worker::Event;

struct Model {
    events: EventLoopProxy<Event>,
    id: WindowId,
    catalog: RefCell<Catalog>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements. All callbacks are on
    // the main thread and only queue work for the owning winit window.
    #[unsafe(super = NSObject)]
    #[name = "GBTermLibraryController"]
    #[thread_kind = MainThreadOnly]
    #[ivars = Model]
    struct Controller;

    unsafe impl NSObjectProtocol for Controller {}
    unsafe impl NSControlTextEditingDelegate for Controller {}
    unsafe impl NSTableViewDelegate for Controller {
        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_changed(&self, _: &NSNotification) {
            self.send(Command::SelectionChanged);
        }
    }
    unsafe impl NSTableViewDataSource for Controller {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn rows(&self,_:&NSTableView)->isize {
            self.ivars().catalog.borrow().files.len() as isize
        }

        #[unsafe(method_id(tableView:objectValueForTableColumn:row:))]
        fn value(&self,_:&NSTableView,_:Option<&NSTableColumn>,row:isize)->Option<Retained<AnyObject>> {
            let catalog=self.ivars().catalog.borrow();
            catalog.files.get(row as usize).map(|_| NSString::from_str(&catalog.name(row as usize)).into_super().into_super())
        }
    }
    impl Controller {
        #[unsafe(method(createSlot:))]
        fn new_slot(&self,_:&NSButton){ self.send(Command::NewSlot); }
        #[unsafe(method(play:))]
        fn play(&self,_:&AnyObject){self.send(Command::Play);}
        #[unsafe(method(cancelLibrary:))]
        fn cancel(&self,_:&NSButton){self.send(Command::Cancel);}
        #[unsafe(method(refreshLibrary:))]
        fn refresh(&self,_:&NSButton){self.send(Command::Refresh);}
        #[unsafe(method(changeFolder:))]
        fn folder(&self,_:&NSButton){self.send(Command::Folder);}
    }
);

impl Controller {
    fn send(&self, command: Command) {
        let model = self.ivars();
        let _ = model.events.send_event(Event::Library(model.id, command));
    }
}

pub(crate) struct LibraryWindow {
    pub window: Window,
    table: Retained<NSTableView>,
    folder: Retained<NSTextField>,
    status: Retained<NSTextField>,
    play: Retained<NSButton>,
    popup: Retained<NSPopUpButton>,
    create: Retained<NSButton>,
    saves: Saves,
    // AppKit holds weak references to its targets and table data source.
    controller: Retained<Controller>,
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

impl LibraryWindow {
    pub fn open(
        events: &ActiveEventLoop,
        proxy: EventLoopProxy<Event>,
        dir: &Path,
        active: bool,
    ) -> io::Result<Self> {
        let mtm = MainThreadMarker::new().expect("library opens on main thread");
        let window = events
            .create_window(
                Window::default_attributes()
                    .with_title("ROM Library")
                    .with_visible(false)
                    .with_resizable(false)
                    .with_inner_size(LogicalSize::new(510., 450.)),
            )
            .map_err(io::Error::other)?;
        let RawWindowHandle::AppKit(handle) =
            window.window_handle().map_err(io::Error::other)?.as_raw()
        else {
            return Err(io::Error::other("expected an AppKit window"));
        };
        // SAFETY: winit guarantees a live NSView while the window is borrowed.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let controller = Controller::alloc(mtm).set_ivars(Model {
            events: proxy,
            id: window.id(),
            catalog: RefCell::new(Catalog::scan(dir)),
        });
        // SAFETY: Controller inherits NSObject's init.
        let controller: Retained<Controller> = unsafe { msg_send![super(controller), init] };

        let button = |text: &str, frame: NSRect, action| {
            // SAFETY: Each selector below accepts the sending NSButton.
            let button = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(text),
                    Some(&controller),
                    Some(action),
                    mtm,
                )
            };
            button.setFrame(frame);
            view.addSubview(&button);
            button
        };
        let label = |frame| {
            let field = NSTextField::labelWithString(&NSString::from_str(""), mtm);
            field.setFrame(frame);
            view.addSubview(&field);
            field
        };
        let folder = label(rect(20., 20., 318., 22.));
        folder.setFont(Some(&NSFont::boldSystemFontOfSize(14.)));
        button(
            "Choose Folder…",
            rect(342., 14., 148., 32.),
            sel!(changeFolder:),
        );

        let scroll =
            NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(20., 56., 470., 262.));
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        let table = NSTableView::initWithFrame(NSTableView::alloc(mtm), rect(0., 0., 470., 262.));
        table.setHeaderView(None);
        table.setRowHeight(26.);
        table.setUsesAlternatingRowBackgroundColors(false);
        table.setAllowsEmptySelection(false);
        let column = NSTableColumn::new(mtm);
        column.setEditable(false);
        column.setWidth(446.);
        table.addTableColumn(&column);
        // SAFETY: Controller implements the data source protocol and play:
        // accepts both a table double-click and a button press.
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(&*controller)));
            table.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
            table.setTarget(Some(&controller));
            table.setDoubleAction(Some(sel!(play:)));
        }
        scroll.setDocumentView(Some(&table));
        view.addSubview(&scroll);
        let save = label(rect(20., 337., 52., 22.));
        save.setStringValue(&NSString::from_str("Save"));
        let popup = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            rect(72., 329., 306., 32.),
            false,
        );
        view.addSubview(&popup);
        let create = button("New…", rect(390., 329., 100., 32.), sel!(createSlot:));
        let status = label(rect(20., 368., 470., 22.));
        status.setFont(Some(&NSFont::systemFontOfSize(12.)));
        status.setTextColor(Some(&NSColor::secondaryLabelColor()));
        button("Refresh", rect(20., 398., 88., 32.), sel!(refreshLibrary:));
        let cancel = button(
            if active { "Cancel" } else { "Quit" },
            rect(286., 398., 92., 32.),
            sel!(cancelLibrary:),
        );
        cancel.setKeyEquivalent(&NSString::from_str("\x1b"));
        let play = button("Play", rect(390., 398., 100., 32.), sel!(play:));
        play.setKeyEquivalent(&NSString::from_str("\r"));
        let mut library = Self {
            window,
            table,
            folder,
            status,
            play,
            popup,
            create,
            saves: Saves::default(),
            controller,
        };
        library.update(None);
        library.window.set_visible(true);
        library.window.focus_window();
        if let Some(native) = view.window() {
            native.makeFirstResponder(Some(&library.table));
        }
        Ok(library)
    }

    fn selected(&self) -> Option<PathBuf> {
        self.controller
            .ivars()
            .catalog
            .borrow()
            .files
            .get(self.table.selectedRow() as usize)
            .cloned()
    }

    pub fn refresh(&mut self, dir: &Path) {
        let previous = self.selected();
        self.controller.ivars().catalog.replace(Catalog::scan(dir));
        self.update(previous);
    }

    fn update(&mut self, previous: Option<PathBuf>) {
        let catalog = self.controller.ivars().catalog.borrow();
        let path = catalog
            .directory
            .canonicalize()
            .unwrap_or_else(|_| catalog.directory.clone());
        let title = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        self.folder.setStringValue(&NSString::from_str(&title));
        self.folder
            .setToolTip(Some(&NSString::from_str(&path.to_string_lossy())));
        self.table.reloadData();
        let count = catalog.files.len();
        self.play.setEnabled(count > 0);
        if count > 0 {
            let index = catalog
                .files
                .iter()
                .position(|path| Some(path) == previous.as_ref())
                .unwrap_or(0);
            self.table.selectRowIndexes_byExtendingSelection(
                &NSIndexSet::indexSetWithIndex(index),
                false,
            );
            self.table.scrollRowToVisible(index as isize);
        }
        drop(catalog);
        let index = self
            .saves
            .refresh(self.selected(), self.popup.indexOfSelectedItem() as usize);
        self.show_slots(index);
    }

    pub fn sync_slots(&mut self) {
        let path = self.selected();
        if self.saves.path != path {
            self.saves = Saves::scan(path);
            self.show_slots(0);
        }
    }

    fn show_slots(&self, index: usize) {
        self.popup.removeAllItems();
        for name in self.saves.labels() {
            self.popup.addItemWithTitle(&NSString::from_str(name));
        }
        self.popup.selectItemAtIndex(index as isize);
        self.popup.setEnabled(self.saves.slots.is_some());
        self.create.setEnabled(self.saves.slots.is_some());
        let catalog = self.controller.ivars().catalog.borrow();
        let count = catalog.files.len();
        let summary = match catalog.problem.as_ref().or(self.saves.problem.as_ref()) {
            Some(issue) => issue.replace("use --rom-dir", "choose another folder"),
            None => format!(
                "{} {}   ·   Double-click or press Return to play.",
                count,
                if count == 1 { "game" } else { "games" }
            ),
        };
        self.status.setStringValue(&NSString::from_str(&summary));
    }

    pub fn selection(&mut self) -> Option<Selection> {
        self.sync_slots();
        self.saves
            .selection(self.popup.indexOfSelectedItem() as usize)
    }

    pub fn new_slot(&mut self) {
        self.sync_slots();
        if self.saves.slots.is_none() {
            return;
        }
        let mtm = MainThreadMarker::new().unwrap();
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str("New Save"));
        alert.setInformativeText(&NSString::from_str(
            "Name a new playthrough. Save in the game to record progress.",
        ));
        let field = NSTextField::textFieldWithString(&NSString::from_str(""), mtm);
        field.setFrame(rect(0., 0., 260., 24.));
        field.setPlaceholderString(Some(&NSString::from_str("Save name")));
        alert.setAccessoryView(Some(&field));
        alert.window().setInitialFirstResponder(Some(&field));
        alert.addButtonWithTitle(&NSString::from_str("Create"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        while alert.runModal() == NSAlertFirstButtonReturn {
            match self.saves.create(&field.stringValue().to_string()) {
                Ok(index) => {
                    self.show_slots(index);
                    break;
                }
                Err(error) => {
                    alert.setInformativeText(&NSString::from_str(&error.to_string()));
                    alert.window().setInitialFirstResponder(Some(&field));
                }
            }
        }
    }

    pub fn event(&mut self, event: WindowEvent) -> io::Result<Option<Command>> {
        Ok(match event {
            WindowEvent::Focused(true) => {
                if let Some(window) = self.table.window() {
                    window.makeFirstResponder(Some(&self.table));
                }
                None
            }
            WindowEvent::CloseRequested => Some(Command::Cancel),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state.is_pressed() && !event.repeat => {
                use winit::keyboard::{KeyCode::*, PhysicalKey::Code};
                match event.physical_key {
                    Code(Enter | NumpadEnter) => Some(Command::Play),
                    Code(Escape) => Some(Command::Cancel),
                    // winit can receive the first key before the table takes focus.
                    Code(key @ (ArrowUp | ArrowDown)) => {
                        let count = self.table.numberOfRows();
                        if count > 0 {
                            let row = (self.table.selectedRow()
                                + if key == ArrowUp { -1 } else { 1 })
                            .clamp(0, count - 1);
                            self.table.selectRowIndexes_byExtendingSelection(
                                &NSIndexSet::indexSetWithIndex(row as usize),
                                false,
                            );
                            self.table.scrollRowToVisible(row);
                        }
                        None
                    }
                    _ => None,
                }
            }
            _ => None,
        })
    }
}

pub(crate) fn report_error(error: &io::Error) {
    let alert = NSAlert::new(MainThreadMarker::new().unwrap());
    alert.setMessageText(&NSString::from_str("Couldn’t open ROM"));
    alert.setInformativeText(&NSString::from_str(&error.to_string()));
    alert.runModal();
}

pub(crate) fn pick_rom(dir: &Path) -> Option<PathBuf> {
    choose(dir, false)
}
pub(crate) fn pick_folder(dir: &Path) -> Option<PathBuf> {
    choose(dir, true)
}

fn choose(dir: &Path, folder: bool) -> Option<PathBuf> {
    let panel = NSOpenPanel::openPanel(MainThreadMarker::new().unwrap());
    panel.setCanChooseDirectories(folder);
    panel.setCanChooseFiles(!folder);
    panel.setAllowsMultipleSelection(false);
    if dir.is_dir() {
        panel.setDirectoryURL(NSURL::from_directory_path(dir).as_deref());
    }
    if !folder {
        // Match the extensions used by library discovery.
        #[allow(deprecated)]
        panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&[NSString::from_str(
            "gb",
        )])));
    }
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    panel.URL()?.to_file_path()
}
