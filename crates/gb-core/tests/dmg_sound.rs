use gb_core::{cartridge::Cartridge, gameboy::GameBoy};
use std::path::PathBuf;

#[test]
fn passes_blargg_dmg_sound() {
    let fixtures = std::env::var_os("GBTERM_BLARGG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("../../rom/tests/blargg"));
    let mut failures = Vec::new();
    let mut cases = 0;
    for line in include_str!("../../../scripts/blargg.tsv").lines() {
        let (path, _) = line.split_once('\t').unwrap();
        let Some(name) = path.strip_prefix("dmg_sound/rom_singles/") else {
            continue;
        };
        let rom = Cartridge::from_rom_file(fixtures.join(name)).expect(name);
        let mut game = GameBoy::new(rom);
        let mut cycles = 0;
        let mut passed = false;
        let mut started = false;
        cases += 1;
        while cycles < 4_194_304 * 60 {
            for _ in 0..1024 {
                cycles += u32::from(game.step());
            }
            let bus = game.get_bus();
            if [0xA001, 0xA002, 0xA003].map(|a| bus.read8(a)) != [0xDE, 0xB0, 0x61] {
                continue;
            }
            match bus.read8(0xA000) {
                0x80 => {
                    started = true;
                    continue;
                }
                _ if !started => continue,
                0 => passed = true,
                _ => {}
            }
            break;
        }
        if !passed {
            let bus = game.get_bus();
            let bytes: Vec<_> = (0xA004..0xC000)
                .map(|a| bus.read8(a))
                .take_while(|&b| b != 0)
                .collect();
            failures.push(format!(
                "{name}: status {:02X}\n{}",
                bus.read8(0xA000),
                String::from_utf8_lossy(&bytes)
            ));
        }
    }
    assert_eq!(cases, 12);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
