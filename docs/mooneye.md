# Mooneye DMG tests

Run the pinned suite from the repository root with Python 3 and a Rust toolchain that supports edition 2024.

```sh
python3 scripts/mooneye.py
```

The first run downloads and verifies the archive and sprite-priority reference from Mooneye revision `31510e1`. Later runs reuse the verified downloads under `target/mooneye`. To run a subset, pass a ROM path fragment, such as `python3 scripts/mooneye.py acceptance/ppu`. The command returns a failure status for any failed case, missing fixture, timeout, or filter with zero matches. GitHub Actions runs the same command.

[Pinned release](https://gekkio.fi/files/mooneye-test-suite/mts-20260714-0944-31510e1/) · [Upstream result protocol](https://github.com/Gekkio/mooneye-test-suite/tree/31510e1#passfail-reporting)

The [ROM matrix](../scripts/mooneye-dmg.tsv) covers the applicable acceptance and MBC1/MBC2/MBC5 ROMs plus the sprite-priority framebuffer comparison. The `stat_irq_blocking` ROM applies to DMG-A/B/C, and the startup ROMs each name their applicable revision. The CLI defaults to the DMG-A/B/C profile.

`cargo test --workspace` runs the Rust tests and the existing Blargg ROM tests. Place the Blargg fixtures in `rom/tests/blargg/` using the filenames in the [Blargg runner](../crates/gb-core/src/cpu/mod.rs).

## Results

| Profile | Before emulator changes | After emulator changes |
| --- | ---: | ---: |
| DMG-0 | 25/93 | 93/93 |
| DMG-A/B/C | 26/95 | 95/95 |

Both baseline runs used the core's then-current shared startup state. The [baseline log](mooneye-baseline.txt) records all 188 case results. The sprite-priority framebuffer matched the upstream reference on both profiles before and after the fixes.
