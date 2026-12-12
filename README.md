# gbterm

gbterm runs monochrome Game Boy (DMG) ROMs. Build with a Rust toolchain that supports edition 2024, then run a ROM from the repository root.

## Desktop play

```sh
cargo run --release -p gbterm --bin gbterm-gui -- rom/pokemon_red.gb
```

The desktop window opens at 3× where it fits. Resize it to choose a whole-number scale of the original 160 × 144 image. The image stays centered and sharp, and the window keeps enough space for the native resolution. Pass `--mute` before the ROM path for silent play.

Press **Esc** to pause. Click **Resume** or **Quit**, or use the arrow keys or **Tab** to select an action and **Enter** to activate it. **Esc** also resumes play. The window close button saves and quits through the same flow. If a save fails, check the path reported in the window title or terminal, then choose **Retry quit**. You can also resume the running session.

## Terminal play

```sh
cargo run --release -p gbterm -- rom/pokemon_red.gb
```

When you omit the ROM path, both play and `--headless` open `./rom/pokemon_red.gb` from the current working directory.

Play in a Unix terminal that supports the Kitty keyboard protocol with key press and release events. Open a direct session in Kitty or in iTerm2 3.7 with **Settings › Profiles › Keys › General › Apps can change how keys are reported** enabled. iTerm2's tmux integration panes lack these keyboard modes. [Kitty protocol](https://sw.kovidgoyal.net/kitty/keyboard-protocol/) · [iTerm2 keyboard settings](https://iterm2.com/3.7/documentation-preferences-profiles-keys.html) · [iTerm2 terminal modes](https://iterm2.com/3.7/documentation-menu-items.html#session--terminal-state)

The interactive CLI was tested through a pseudo-terminal that reports Kitty key events.

## Sound

Interactive play sends the four DMG channels to the default audio output on macOS and Linux. Use the system volume controls or start with `gbterm --mute game.gb` to play silently. If the output is unavailable or disconnects, the frontend reports the problem and play continues at normal speed.

Linux builds require ALSA development files and pkg-config. On Debian or Ubuntu, install `libasound2-dev` and `pkg-config`. Headless frame export runs at full speed without opening an audio device.

## Controls

| Key | Game Boy button |
| --- | --- |
| Arrow keys | D-pad |
| X | A |
| Z | B |
| Enter | Start |
| Backspace | Select |
| Esc or Ctrl+C | Quit terminal play |

## Save and resume

Use the game's own save menu, then choose **Quit** in the desktop pause menu, close the desktop window, or quit terminal play with **Esc** or **Ctrl+C**. When the cartridge has battery-backed RAM, both frontends write it to a `.sav` file beside the ROM on exit. For `rom/pokemon_red.gb`, that is `rom/pokemon_red.sav`. Launch the same ROM again and choose **CONTINUE** in Pokémon Red.

## Export frames

```sh
cargo run --release -p gbterm -- --headless rom/pokemon_red.gb
```

The command writes four 160 × 144 PGM captures at frames 30, 60, 90, and 120 under `output/frames/` in the current working directory. See the [Mooneye test instructions](docs/mooneye.md) for emulator validation.
