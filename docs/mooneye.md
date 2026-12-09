# DMG verification

From a clean checkout with the [build prerequisites](../README.md#sound) and Python 3, run the same command as CI.

```sh
python3 scripts/verify_dmg.py
```

The first run downloads pinned public test fixtures and verifies their SHA-256 hashes.
Verified downloads are reused under `target/`. The suite runs the workspace tests,
including 15 Blargg CPU and timing ROMs, all 12 Blargg DMG sound ROMs on DMG-A/B/C, the Mooneye matrix on both DMG profiles,
the Mealybug DMG reference images, and `dmg-acid2` v1.0 on DMG-A/B/C. The Acid2 check compares all 23,040 pixels at the
30th completed frame with the upstream DMG image. If frame 30 never arrives,
the runner stops after 33,554,432 T-cycles and reports the ROM and the last PC.

## Mooneye only

Run the pinned suite from the repository root with Python 3 and a Rust toolchain that supports edition 2024.

```sh
python3 scripts/mooneye.py
```

The first run downloads and verifies the archive and sprite-priority reference from Mooneye revision `31510e1`. Later runs reuse the verified downloads under `target/mooneye`. To run a subset, pass a ROM path fragment, such as `python3 scripts/mooneye.py acceptance/ppu`. The command returns a failure status for any failed case, missing fixture, timeout, or filter with zero matches. The full CI command includes this Mooneye run.

[Pinned release](https://gekkio.fi/files/mooneye-test-suite/mts-20260714-0944-31510e1/) · [Upstream result protocol](https://github.com/Gekkio/mooneye-test-suite/tree/31510e1#passfail-reporting)

The [ROM matrix](../scripts/mooneye-dmg.tsv) covers the applicable acceptance and MBC1/MBC2/MBC5 ROMs plus the sprite-priority framebuffer comparison. The `stat_irq_blocking` ROM applies to DMG-A/B/C, and the startup ROMs each name their applicable revision. The CLI defaults to the DMG-A/B/C profile.

`cargo test --workspace` runs the Rust tests and the existing Blargg ROM tests. Place the Blargg fixtures in `rom/tests/blargg/` using the base filenames in the [fixture manifest](../scripts/blargg.tsv). The sound runner checks the cartridge RAM signature and final status of each ROM. Separate PCM tests cover pitch, duty, wave RAM playback, noise, stereo routing and sample rate.

## Results

| Profile | Before emulator changes | After emulator changes |
| --- | ---: | ---: |
| DMG-0 | 25/93 | 93/93 |
| DMG-A/B/C | 26/95 | 95/95 |

Both baseline runs used the core's then-current shared startup state. The [baseline log](mooneye-baseline.txt) records all 188 case results. The sprite-priority framebuffer matched the upstream reference on both profiles before and after the fixes.

## Mealybug Tearoom

All **26/26** pinned hardware images match exactly. The initial run matched
1/26 on core `1b79120`. [Initial baseline](mealybug-baseline.txt)

The suite contains 24 ROMs with DMG-blob images. Two ROMs also have DMG-CPU B
images. Each comparison boots a fresh emulator with DMG-A/B/C startup state
and the display timing of the photographed unit. The manifest pins a SHA-256
hash for each ROM and reference PNG. [Manifest](../scripts/mealybug-dmg.tsv) · [Hardware images](https://github.com/mattcurrie/mealybug-tearoom-tests/tree/70e88fb90b59d19dfbb9c3ac36c64105202bb1f4/expected)

| ROM with two references | Pixels that differ between the hardware images |
| --- | ---: |
| `m3_lcdc_bg_en_change` | 228 |
| `m3_lcdc_win_en_change_multiple_wx` | 3 |

The runner captures the screen at the ROM's `LD B,B` breakpoint and compares
all 23,040 pixels. A mismatch, an unavailable or invalid fixture, or a timeout
at the 33,554,432 T-cycle budget fails the command. The matrix reports every
reference result even after an individual failure.

Run the matrix or isolate a ROM from the repository root.

```sh
python3 scripts/verify_dmg.py --mealybug
python3 scripts/verify_dmg.py --mealybug m3_lcdc_bg_en_change
```

To trace a scanline, choose a ROM, a line from 0 to 143, and optionally its
hardware target. The trace defaults to DMG-CPU B when available.

```sh
python3 scripts/verify_dmg.py --trace-mealybug m3_lcdc_bg_en_change 54 'DMG-CPU B'
```

On line 54, STAT requests an interrupt two dots before Mode 2 starts. The CPU
reaches the STAT vector at dot 16 and clears LCDC bit 0 at dot 102. The first
blanked pixel is x=4 in both captures. The hardware references differ on
background restoration. The trace reports each emitted pixel beside its expected
shade and returns the exit status of the full image comparison.
