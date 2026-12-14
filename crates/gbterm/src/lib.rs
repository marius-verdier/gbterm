use std::io;
use std::path::Path;

use gb_core::cartridge::Cartridge;
use gb_core::gameboy::GameBoy;

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod audio;
#[cfg(unix)]
mod autosave;
#[cfg(unix)]
mod battery_save;
#[cfg(unix)]
pub mod playback;
#[cfg(unix)]
pub mod slots;

pub const SCREEN_WIDTH: usize = 160;
pub const SCREEN_HEIGHT: usize = 144;
pub type Framebuffer = [u8; SCREEN_WIDTH * SCREEN_HEIGHT];

pub fn dmg_luminance(shade: u8) -> u8 {
    match shade {
        0 => 255,
        1 => 170,
        2 => 85,
        3 => 0,
        _ => unreachable!("Invalid DMG shade: {shade}"),
    }
}

pub fn load_game(path: &Path) -> io::Result<(GameBoy, String)> {
    let cartridge = Cartridge::from_rom_file(path).map_err(|error| {
        let message = if error.kind() == io::ErrorKind::InvalidData {
            format!("invalid or unsupported Game Boy ROM {}", path.display())
        } else {
            format!("could not read ROM {}: {error}", path.display())
        };
        io::Error::new(error.kind(), message)
    })?;
    let title = cartridge.header().title.clone();
    Ok((GameBoy::new(cartridge), title))
}

#[cfg(unix)]
pub struct GameFile {
    pub game: GameBoy,
    pub title: String,
    rom: std::path::PathBuf,
    save: std::path::PathBuf,
    autosave: autosave::Autosave,
}

#[cfg(unix)]
impl GameFile {
    pub fn open(rom: &Path) -> io::Result<Self> {
        let (game, title) = load_game(rom)?;
        Self::with_save(rom, game, title, battery_save::path_for(rom))
    }

    fn with_save(
        rom: &Path,
        mut game: GameBoy,
        title: String,
        save: std::path::PathBuf,
    ) -> io::Result<Self> {
        battery_save::load(&mut game, rom, &save)?;
        Ok(Self {
            autosave: autosave::Autosave::new(&game),
            game,
            title,
            rom: rom.to_owned(),
            save,
        })
    }
}
