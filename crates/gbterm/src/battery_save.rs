use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use gb_core::gameboy::GameBoy;

pub fn path_for(rom: &Path) -> PathBuf {
    if rom
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("sav"))
    {
        // Never use the ROM itself as the save file, even on a case-insensitive filesystem.
        let mut path = rom.as_os_str().to_os_string();
        path.push(".sav");
        return path.into();
    }
    rom.with_extension("sav")
}

pub fn load(game: &mut GameBoy, path: &Path) -> io::Result<()> {
    if game.battery_ram().is_none() {
        return Ok(());
    }

    let result = match fs::read(path) {
        Ok(data) => game.load_battery_ram(&data),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => Err(error),
    };
    result.map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("could not load battery save {}: {error}", path.display()),
        )
    })
}

pub fn write(game: &GameBoy, path: &Path) -> io::Result<()> {
    let Some(data) = game.battery_ram() else {
        return Ok(());
    };

    replace(path, data).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("could not write battery save {}: {error}", path.display()),
        )
    })
}

fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::Builder::new()
        .prefix(".gbterm-")
        .suffix(".tmp")
        .tempfile_in(directory)?;
    temporary.write_all(data)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}
