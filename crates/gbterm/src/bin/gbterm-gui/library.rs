use gbterm::slots::{NamedSlot, SaveSlots};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::{LibraryWindow, pick_folder, pick_rom, report_error};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::LibraryWindow;

const USAGE: &str = "Usage: gbterm-gui [--mute] [--rom-dir <folder>] [--] [rom.gb]
Without a ROM, browse .gb files in ./rom or the specified folder.";

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Launch {
    pub directory: PathBuf,
    pub rom: Option<PathBuf>,
    pub mute: bool,
}

impl Launch {
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> io::Result<Option<Self>> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidInput, USAGE);
        let mut args = args.into_iter();
        let mut directory = None;
        let mut rom = None;
        let mut mute = false;
        while let Some(arg) = args.next() {
            if arg == "-h" || arg == "--help" {
                println!("{USAGE}");
                return Ok(None);
            }
            if arg == "--mute" && !mute {
                mute = true;
                continue;
            }
            if arg == "--rom-dir" && directory.is_none() {
                let dir = args
                    .next()
                    .filter(|s| !s.is_empty() && !s.as_encoded_bytes().starts_with(b"-"))
                    .ok_or_else(invalid)?;
                let path = PathBuf::from(dir);
                directory = Some(if let Ok(rest) = path.strip_prefix("~") {
                    std::env::home_dir()
                        .ok_or_else(|| io::Error::other("could not find the home directory"))?
                        .join(rest)
                } else {
                    path
                });
                continue;
            }
            let path = if arg == "--" {
                args.next().ok_or_else(invalid)?
            } else if arg.as_encoded_bytes().starts_with(b"-") {
                return Err(invalid());
            } else {
                arg
            };
            if path.is_empty() || args.next().is_some() {
                return Err(invalid());
            }
            rom = Some(PathBuf::from(path));
        }
        Ok(Some(Self {
            directory: directory.unwrap_or_else(|| "./rom".into()),
            rom,
            mute,
        }))
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Command {
    Play,
    Cancel,
    Refresh,
    #[cfg(target_os = "macos")]
    Folder,
    #[cfg(target_os = "macos")]
    SelectionChanged,
    NewSlot,
}

// Freeze the choice while the previous session flushes. Only read battery
// data once the worker confirms that its last write is complete.
pub(crate) struct Selection {
    pub path: PathBuf,
    pub slot: Option<NamedSlot>,
}

#[derive(Default)]
struct Saves {
    path: Option<PathBuf>,
    slots: Option<SaveSlots>,
    problem: Option<String>,
}

impl Saves {
    fn scan(path: Option<PathBuf>) -> Self {
        let result = path.as_deref().map_or(Ok(None), SaveSlots::for_rom);
        match result {
            Ok(slots) => Self {
                path,
                slots,
                problem: None,
            },
            Err(error) => Self {
                path,
                slots: None,
                problem: Some(format!("Cannot list saves: {error}")),
            },
        }
    }

    // A newly created slot can change the sort order. Preserve the selected
    // slot by identity, never by its old row number.
    fn refresh(&mut self, path: Option<PathBuf>, index: usize) -> usize {
        let old = self.selection(index).and_then(|s| s.slot);
        *self = Self::scan(path);
        let (Some(old), Some(slots)) = (old, &self.slots) else {
            return 0;
        };
        slots.index_of(&old).map_or(0, |index| index + 1)
    }

    fn labels(&self) -> impl Iterator<Item = &str> {
        let first = if self.slots.is_some() || self.problem.is_some() {
            "Default"
        } else {
            "No battery save"
        };
        std::iter::once(first).chain(
            self.slots
                .iter()
                .flat_map(|slots| slots.names().iter().map(String::as_str)),
        )
    }

    fn create(&mut self, name: &str) -> io::Result<usize> {
        let slots = self
            .slots
            .as_mut()
            .ok_or_else(|| io::Error::other("No battery RAM"))?;
        Ok(slots.create(name)? + 1)
    }

    fn selection(&self, index: usize) -> Option<Selection> {
        let slot = if index == 0 {
            None
        } else {
            Some(self.slots.as_ref()?.slot(index - 1)?)
        };
        Some(Selection {
            path: self.path.clone()?,
            slot,
        })
    }
}

pub(crate) struct Catalog {
    pub directory: PathBuf,
    pub files: Vec<PathBuf>,
    pub problem: Option<String>,
}

impl Catalog {
    pub fn scan(directory: &Path) -> Self {
        let (files, problem) = match list(directory) {
            Ok(files) if files.is_empty() => (
                files,
                Some("No games found. Add .gb files here and refresh, or use --rom-dir.".into()),
            ),
            Ok(files) => (files, None),
            Err(error) => {
                eprintln!(
                    "gbterm-gui: could not read {}: {error}",
                    directory.display()
                );
                let reason = match error.kind() {
                    io::ErrorKind::NotFound => "Folder not found",
                    io::ErrorKind::PermissionDenied => "Permission denied",
                    io::ErrorKind::NotADirectory => "Not a folder",
                    _ => "Cannot read folder",
                };
                (
                    Vec::new(),
                    Some(format!(
                        "{reason}. Check the path and permissions or use --rom-dir."
                    )),
                )
            }
        };
        Self {
            directory: directory.to_path_buf(),
            files,
            problem,
        }
    }

    fn name(&self, index: usize) -> String {
        self.files[index]
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }
}

// List names only. Selecting a game is the first time its ROM or save is read.
fn list(directory: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("gb"))
            && path.is_file()
        {
            files.push(path);
        }
    }
    files.sort_by_cached_key(|path| {
        (
            path.file_name().unwrap().to_string_lossy().to_lowercase(),
            path.clone(),
        )
    });
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gbterm::GameFile;

    fn parse(args: &[&str]) -> io::Result<Launch> {
        Launch::parse(args.iter().map(OsString::from)).map(Option::unwrap)
    }

    #[test]
    fn library_is_the_default_and_direct_launch_still_accepts_a_separator() {
        let default = parse(&[]).unwrap();
        assert_eq!(default.directory, Path::new("./rom"));
        assert_eq!(default.rom, None);
        let direct = parse(&["example.gb"]).unwrap();
        assert_eq!(direct.rom.as_deref(), Some(Path::new("example.gb")));
        let named = parse(&["--rom-dir", "~/Game Boy", "--mute", "--", "-rom.gb"]).unwrap();
        assert_eq!(
            named.directory,
            std::env::home_dir().unwrap().join("Game Boy")
        );
        assert!(named.mute);
        assert_eq!(named.rom.as_deref(), Some(Path::new("-rom.gb")));
        for args in [
            &["--rom-dir"][..],
            &["--rom-dir", "--mute"],
            &["--"],
            &["a.gb", "b.gb"],
            &["--typo"],
        ] {
            assert!(parse(args).is_err());
        }
    }

    #[test]
    fn folder_errors_and_bad_files_leave_other_games_available() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert!(Catalog::scan(&dir.join("missing")).problem.is_some());
        assert!(Catalog::scan(dir).problem.unwrap().contains(".gb"));
        fs::write(dir.join("ignore.sav"), b"data").unwrap();
        assert!(Catalog::scan(&dir.join("ignore.sav")).problem.is_some());
        fs::create_dir(dir.join("folder.gb")).unwrap();
        fs::write(dir.join("a.gb"), b"broken").unwrap();
        fs::write(dir.join("B.GB"), vec![0; 32768]).unwrap();
        let catalog = Catalog::scan(dir);
        assert_eq!(catalog.files, vec![dir.join("a.gb"), dir.join("B.GB")]);
        assert!(GameFile::open(&catalog.files[0]).is_err());
        assert!(GameFile::open(&catalog.files[1]).is_ok());
        assert_eq!(fs::read_dir(dir).unwrap().count(), 4);
    }
}
