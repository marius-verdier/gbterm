use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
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

pub fn load(game: &mut GameBoy, rom: &Path, path: &Path) -> io::Result<()> {
    if game.battery_ram().is_none() {
        return Ok(());
    }

    let save = match fs::File::open(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result,
    };
    let result = save.and_then(|mut save| {
        check_rom_alias(rom, &save.metadata()?)?;
        let mut data = Vec::new();
        save.read_to_end(&mut data)?;
        game.load_battery_ram(&data)
    });
    result.map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("could not load battery save {}: {error}", path.display()),
        )
    })
}

pub fn write(game: &GameBoy, rom: &Path, path: &Path) -> io::Result<()> {
    let Some(data) = game.battery_ram() else {
        return Ok(());
    };

    replace(rom, path, data).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("could not write battery save {}: {error}", path.display()),
        )
    })
}

fn check_rom_alias(rom: &Path, save: &fs::Metadata) -> io::Result<()> {
    let rom_metadata = match fs::metadata(rom) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(io::Error::new(
                error.kind(),
                format!("could not inspect ROM {}: {error}", rom.display()),
            ));
        }
    };
    if (save.dev(), save.ino()) == (rom_metadata.dev(), rom_metadata.ino()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("aliases ROM {}", rom.display()),
        ));
    }
    Ok(())
}

fn replace(rom: &Path, path: &Path, data: &[u8]) -> io::Result<()> {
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
    match fs::metadata(path) {
        Ok(save) => check_rom_alias(rom, &save)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    temporary.persist(path)?;
    Ok(())
}
