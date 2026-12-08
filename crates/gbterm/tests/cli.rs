use std::{fs, process::Command};

#[test]
fn headless_rom_still_exports_four_pgm_frames() {
    let dir = tempfile::tempdir().unwrap();
    let rom_path = dir.path().join("headless.gb");
    let mut rom = vec![0; 0x8000];
    rom[0x100..0x103].copy_from_slice(&[0xC3, 0x50, 0x01]); // JP 0150
    // Set every background shade to white, then loop on the test frame.
    rom[0x150..0x155].copy_from_slice(&[0xAF, 0xE0, 0x47, 0x18, 0xFE]);
    rom[0x147] = 0x03; // MBC1 + RAM + battery
    rom[0x149] = 0x02; // 8 KiB RAM
    fs::write(&rom_path, rom).unwrap();
    let save_path = dir.path().join("headless.sav");
    let save = b"wrong-size save";
    fs::write(&save_path, save).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_gbterm"))
        .current_dir(dir.path())
        .args(["--headless", "headless.gb"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let frames = dir.path().join("output/frames");
    let mut names: Vec<_> = fs::read_dir(&frames)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "frame_0030.pgm",
            "frame_0060.pgm",
            "frame_0090.pgm",
            "frame_0120.pgm",
        ]
    );
    let image = fs::read(frames.join("frame_0120.pgm")).unwrap();
    let pixels = image.strip_prefix(b"P5\n160 144\n255\n").unwrap();
    assert_eq!(pixels, vec![255; 160 * 144]);
    assert_eq!(fs::read(save_path).unwrap(), save);
}

#[test]
fn headless_with_no_rom_argument_exports_the_default_rom() {
    let dir = tempfile::tempdir().unwrap();
    let rom_dir = dir.path().join("rom");
    fs::create_dir(&rom_dir).unwrap();
    let mut rom = vec![0; 0x8000];
    rom[0x100..0x102].copy_from_slice(&[0x18, 0xFE]); // JR -2
    fs::write(rom_dir.join("pokemon_red.gb"), rom).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_gbterm"))
        .current_dir(dir.path())
        .arg("--headless")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(dir.path().join("output/frames/frame_0120.pgm").is_file());
}

#[test]
fn play_with_no_rom_argument_loads_the_default_rom_and_requires_a_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let rom_dir = dir.path().join("rom");
    fs::create_dir(&rom_dir).unwrap();
    fs::write(rom_dir.join("pokemon_red.gb"), vec![0; 0x8000]).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_gbterm"))
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("play requires"), "{error}");
    assert!(error.contains("--headless"), "{error}");
    assert!(output.stdout.is_empty());
    assert!(!dir.path().join("output").exists());
}

#[cfg(unix)]
#[test]
fn play_rejects_a_battery_save_that_aliases_the_rom() {
    let dir = tempfile::tempdir().unwrap();
    let rom_path = dir.path().join("game.gb");
    let save_path = dir.path().join("game.sav");
    let mut rom = vec![0; 0x8000];
    rom[0x147] = 0x03; // MBC1 + RAM + battery
    rom[0x149] = 0x03; // 32 KiB RAM, the same size as this ROM
    fs::write(&save_path, &rom).unwrap();
    std::os::unix::fs::symlink(&save_path, &rom_path).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_gbterm"))
        .current_dir(dir.path())
        .arg("game.gb")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("could not load battery save game.sav")
            && error.contains("aliases ROM game.gb"),
        "{error}"
    );
    assert_eq!(fs::read(save_path).unwrap(), rom);
    assert_eq!(fs::read(rom_path).unwrap(), rom);
}
