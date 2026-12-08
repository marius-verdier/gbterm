# DMG verification

From a clean checkout with Python 3 and a Rust toolchain that supports edition 2024, run the same command as CI.

```sh
python3 scripts/verify_dmg.py
```

The first run downloads pinned public test fixtures and verifies their SHA-256 hashes.
Verified downloads are reused under `target/`. The suite runs the workspace tests,
including 15 Blargg CPU and timing ROMs, the Mooneye matrix on both DMG profiles, and
`dmg-acid2` v1.0 on DMG-A/B/C. The Acid2 check compares all 23,040 pixels at the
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

`cargo test --workspace` runs the Rust tests and the existing Blargg ROM tests. Place the Blargg fixtures in `rom/tests/blargg/` using the filenames in the [Blargg runner](../crates/gb-core/src/cpu/mod.rs).

## Results

| Profile | Before emulator changes | After emulator changes |
| --- | ---: | ---: |
| DMG-0 | 25/93 | 93/93 |
| DMG-A/B/C | 26/95 | 95/95 |

Both baseline runs used the core's then-current shared startup state. The [baseline log](mooneye-baseline.txt) records all 188 case results. The sprite-priority framebuffer matched the upstream reference on both profiles before and after the fixes.

## Mealybug Tearoom

The full command runs 24 ROMs on DMG-A/B/C and compares 26 images from the
[pinned upstream references](https://github.com/mattcurrie/mealybug-tearoom-tests/tree/70e88fb90b59d19dfbb9c3ac36c64105202bb1f4/expected).
Each ROM runs to its `LD B,B` breakpoint within the same cycle budget.
The runner compares that capture against its DMG-blob image and, for two
ROMs, also its DMG-CPU B image. Upstream published different images for
those two hardware targets. The [manifest](../scripts/mealybug-dmg.tsv)
lists the ROM name, ROM SHA-256, DMG-blob PNG SHA-256 and optional DMG-CPU B
PNG SHA-256 in that order.

Every comparison requires all 23,040 pixels to match. Any difference, timeout
or fixture error fails verification. The runner reports every comparison.
The [initial full baseline](mealybug-baseline.txt) recorded **1/26 exact**
on core `1b79120`. Run just this matrix, or one ROM, with:

```sh
python3 scripts/verify_dmg.py --mealybug
python3 scripts/verify_dmg.py --mealybug m3_lcdc_bg_en_change
```

To trace a failing scanline using the pinned ROM and reference image, run:

```sh
python3 scripts/verify_dmg.py --trace-mealybug m3_lcdc_bg_en_change 54
```

Tracing defaults to DMG-CPU B when available. Pass `DMG-blob` or
`'DMG-CPU B'` after the scanline to select a reference.
The trace includes the STAT request, the CPU's arrival at the STAT vector,
changes to LCDC bit 0, and each emitted pixel with its reference shade.
The command returns the framebuffer comparison's exit status.

On line 54, gbterm starts emitting pixels at dot 98 and clears LCDC bit 0 at
dot 106. Pixel 8 is the first to use the disabled background. The DMG-CPU B
image has its first blanked pixel at x=4. [Missingno](https://github.com/ajoneil/missingno/tree/5e5b8d7dad46355e9bf48b53978d7d91d2ec9e23)
matches this row, with its first visible pixel observed at dot 102 and its
LCDC bit 0 change at dot 105. Those are emulator observations. The
[die-derived pixel clock notes](https://raw.githubusercontent.com/ajoneil/dmg-timing-spec/85c6580e851ae7311e87c5636ba2a4f1b2ac9642/src/bg-pipeline/pixel-clock.md)
describe the eight pipeline clocks before the first LCD pixel.

A startup experiment that modeled those clocks reduced the mismatch counts
to 11 and 173 pixels. It failed seven Mooneye cases on each profile,
including `intr_2_0_timing` and the LCD-on timing cases.
