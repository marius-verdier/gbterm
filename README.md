# gbterm

gbterm runs monochrome Game Boy (DMG) ROMs in a terminal. Build with a Rust toolchain that supports edition 2024, then run a ROM from the repository root.

```sh
cargo run --release -p gbterm -- rom/pokemon_red.gb
```

When you omit the ROM path, both play and `--headless` open `./rom/pokemon_red.gb` from the current working directory.

Play in a Unix terminal that supports the Kitty keyboard protocol with key press and release events. Open a direct session in Kitty or in iTerm2 3.7 with **Settings › Profiles › Keys › General › Apps can change how keys are reported** enabled. iTerm2's tmux integration panes lack these keyboard modes. [Kitty protocol](https://sw.kovidgoyal.net/kitty/keyboard-protocol/) · [iTerm2 keyboard settings](https://iterm2.com/3.7/documentation-preferences-profiles-keys.html) · [iTerm2 terminal modes](https://iterm2.com/3.7/documentation-menu-items.html#session--terminal-state)

The interactive CLI was tested through a pseudo-terminal that reports Kitty key events.

## Controls

| Key | Game Boy button |
| --- | --- |
| Arrow keys | D-pad |
| X | A |
| Z | B |
| Enter | Start |
| Backspace | Select |
| Esc or Ctrl+C | Quit gbterm |

## Save and resume

Use the game's own save menu, then quit with **Esc** or **Ctrl+C**. When the cartridge has battery-backed RAM, gbterm writes it to a `.sav` file beside the ROM on exit. For `rom/pokemon_red.gb`, that is `rom/pokemon_red.sav`. Launch the same ROM again and choose **CONTINUE** in Pokémon Red.

## Export frames

```sh
cargo run --release -p gbterm -- --headless rom/pokemon_red.gb
```

The command writes four 160 × 144 PGM captures at frames 30, 60, 90, and 120 under `output/frames/` in the current working directory. See the [Mooneye test instructions](docs/mooneye.md) for emulator validation.
