# gbterm

gbterm runs monochrome Game Boy (DMG) ROMs in a terminal. Build with a Rust toolchain that supports edition 2024, then run a ROM from the repository root.

```sh
cargo run --release -p gbterm -- rom/pokemon_red.gb
```

When you omit the ROM path, both play and `--headless` open `./rom/pokemon_red.gb` from the current working directory.

Play in a Unix terminal that supports the Kitty keyboard protocol with key press and release events. Open a direct session in Kitty or in iTerm2 3.7 with **Settings › Profiles › Keys › General › Apps can change how keys are reported** enabled. iTerm2's tmux integration panes lack these keyboard modes. [Kitty protocol](https://sw.kovidgoyal.net/kitty/keyboard-protocol/) · [iTerm2 keyboard settings](https://iterm2.com/3.7/documentation-preferences-profiles-keys.html) · [iTerm2 terminal modes](https://iterm2.com/3.7/documentation-menu-items.html#session--terminal-state)

The interactive CLI was tested through a pseudo-terminal that reports Kitty key events.

## Sound

Interactive play sends the four DMG channels to the default audio output on macOS and Linux. Use the system volume controls or start with `gbterm --mute game.gb` to play silently. If the output is unavailable or disconnects, a message appears in the terminal and play continues at normal speed.

Linux builds require ALSA development files and pkg-config. On Debian or Ubuntu, install `libasound2-dev` and `pkg-config`. Headless frame export runs at full speed without opening an audio device.

## Controls

The grayscale LCD and shaded controls scale together. Held controls look depressed, and the footer shows the key bindings. At 80 columns by 22 rows or larger, Explorer sits beside the Game Boy. Tab or Shift+Tab switches keyboard focus, and the active pane has a peach border. At smaller sizes the Game Boy takes the full pane and regains focus. Below 28 columns or 14 rows, only the LCD is drawn.

The LCD maps terminal half-cells directly to the 160 × 144 framebuffer with nearest-neighbor scaling. It accounts for the font's cell proportions when the terminal reports pixel dimensions. At native size and above it uses half-blocks and integer scaling where it fits. In smaller viewports it packs more samples into block and Braille characters to retain fine details. Those cells use up to two of the four DMG shades each.

| Key | Action |
| --- | --- |
| Arrow keys | D-pad |
| X | A |
| Z | B |
| Enter | Start |
| Backspace | Select |
| Tab or Shift+Tab | Switch pane focus |
| Esc or Ctrl+C | Quit gbterm |

## Save and resume

Use the game's own save menu, then quit with **Esc** or **Ctrl+C**. When the cartridge has battery-backed RAM, gbterm writes it to a `.sav` file beside the ROM on exit. For `rom/pokemon_red.gb`, that is `rom/pokemon_red.sav`. Launch the same ROM again and choose **CONTINUE** in Pokémon Red.

## Export frames

```sh
cargo run --release -p gbterm -- --headless rom/pokemon_red.gb
```

The command writes four 160 × 144 PGM captures at frames 30, 60, 90, and 120 under `output/frames/` in the current working directory. See the [Mooneye test instructions](docs/mooneye.md) for emulator validation.
