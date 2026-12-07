use gb_core::{
    cartridge::Cartridge,
    gameboy::{DmgRevision, GameBoy},
};
use std::{env, fs, path::Path, process::ExitCode};

const PASS: [u8; 6] = [3, 5, 8, 13, 21, 34];
const FAIL: [u8; 6] = [0x42; 6];
const MAX_CYCLES: u32 = 8 * 4_194_304;
const SPRITE_PRIORITY: &str = "manual-only/sprite_priority.gb";
const MATRIX: &str = include_str!("../../../scripts/mooneye-dmg.tsv");

fn run_case(fixtures: &Path, name: &str, revision: DmgRevision) -> Result<(), String> {
    let cartridge =
        Cartridge::from_rom_file(fixtures.join(name)).map_err(|error| format!("ROM: {error}"))?;
    let mut game_boy = GameBoy::with_dmg_revision(cartridge, revision);
    let sprite_priority = name == SPRITE_PRIORITY;
    let mut completed_frame = None;
    let mut elapsed = 0;

    while elapsed < MAX_CYCLES {
        let pc = game_boy.get_cpu().get_registers().pc;
        let (cycles, opcode) = game_boy.step_with_opcode();
        elapsed += u32::from(cycles);
        if sprite_priority && game_boy.take_frame_ready() {
            completed_frame = Some(*game_boy.framebuffer());
        }
        let registers = game_boy.get_cpu().get_registers();

        if opcode != Some(0x40) {
            continue;
        }
        if sprite_priority {
            let bus = game_boy.get_bus();
            if bus.read8(registers.pc) != 0x18 || bus.read8(registers.pc.wrapping_add(1)) != 0xFE {
                continue;
            }
            let actual = completed_frame.ok_or("breakpoint before a complete frame")?;
            let expected = fs::read(fixtures.join("sprite_priority.shades"))
                .map_err(|error| format!("reference frame: {error}"))?;
            if expected.len() != actual.len() {
                return Err(format!("reference frame has {} pixels", expected.len()));
            }
            let mismatches = actual
                .iter()
                .zip(expected)
                .filter(|(a, b)| **a != *b)
                .count();
            return if mismatches == 0 {
                Ok(())
            } else {
                Err(format!("framebuffer differs at {mismatches} pixels"))
            };
        }

        let signature = [
            registers.b,
            registers.c,
            registers.d,
            registers.e,
            registers.h,
            registers.l,
        ];
        match signature {
            PASS => return Ok(()),
            FAIL => return Err(format!("failure signature at PC {pc:#06x}")),
            _ => {}
        }
    }
    let pc = game_boy.get_cpu().get_registers().pc;
    Err(format!("timeout at PC {pc:#06x}"))
}

fn main() -> ExitCode {
    let mut arguments = env::args().skip(1);
    let Some(fixture_directory) = arguments.next() else {
        eprintln!("Run python3 scripts/mooneye.py [ROM name filter].");
        return ExitCode::FAILURE;
    };
    let fixtures = Path::new(&fixture_directory);
    let filter = arguments.next().unwrap_or_default();
    if arguments.next().is_some() {
        eprintln!("Pass at most one ROM name filter.");
        return ExitCode::FAILURE;
    }

    let mut all_passed = true;
    let mut found = false;
    for (profile, revision) in [
        ("dmg-0", DmgRevision::Dmg0),
        ("dmg-abc", DmgRevision::DmgAbc),
    ] {
        let mut passed = 0;
        let mut total = 0;
        for entry in MATRIX.lines() {
            let (applicability, name) = entry.split_once('\t').unwrap();
            if (applicability != "both" && applicability != profile) || !name.contains(&filter) {
                continue;
            }
            total += 1;
            match run_case(fixtures, name, revision) {
                Ok(()) => {
                    println!("PASS {profile} {name}");
                    passed += 1;
                }
                Err(error) => println!("FAIL {profile} {name} ({error})"),
            }
        }
        println!("{profile} {passed}/{total} passed");
        all_passed &= passed == total;
        found |= total > 0;
    }
    if !found {
        eprintln!("No ROMs match {filter:?}.");
    }
    if all_passed && found {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
