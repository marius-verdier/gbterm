# gbterm

gbterm runs monochrome Game Boy (DMG) ROMs. Build with a Rust toolchain that supports edition 2024, then run a ROM from the repository root.

## Desktop play

Start the ROM Library with no arguments, choose a different folder with `--rom-dir`, or pass a ROM path to play it directly.

```sh
cargo run --release -p gbterm --bin gbterm-gui
cargo run --release -p gbterm --bin gbterm-gui -- --rom-dir "$HOME/Games/Game Boy"
cargo run --release -p gbterm --bin gbterm-gui -- rom/pokemon_red.gb
```

The library lists local `.gb` files directly inside `./rom` by default. Select a file and press **Enter** or click **Play**. **Refresh** rescans the folder. On macOS, **Choose Folder** changes the library for this session.

Opening a ROM picker pauses play. **Cancel** restores your previous pause state. To end a session and browse again, use **File → Return to Library** on macOS or **Return to Library** in the Linux pause menu. Returning and switching games both flush pending battery saves. If a write fails, you can retry or go back to the current game.

The desktop window opens at 3× where it fits. Resize it to choose a whole-number scale of the original 160 × 144 image. The image stays centered and sharp, and the window keeps enough space for the native resolution. Pass `--mute` before the ROM path for silent play.

On **macOS**, use the menu bar or these shortcuts.

| Action | Shortcut |
|---|---|
| Open ROM | ⌘O |
| ROM Library | ⇧⌘O |
| Settings | ⌘, |
| Pause or resume | ⌘P |
| Mute or unmute | ⇧⌘M |
| Toggle full screen | ⌃⌘F |
| Leave full screen | Esc |
| Close the game or quit | ⌘W or ⌘Q |

The **Emulation** menu shows the available actions. A paused game stays visible with **Paused** in the window title. If saving fails on exit, correct the problem and choose **Retry**, or choose **Cancel** to keep the session open.

On **Linux**, press **Esc** to open the pause menu. Choose **Settings**, **Return to Library**, **Resume** or **Quit** with the mouse, or use the arrow keys or **Tab** and **Enter**. **Esc** also resumes play. The default shortcuts are **Ctrl+Shift+O** for the ROM Library, **Ctrl+,** for Settings, **Ctrl+P** for pause, **Ctrl+Shift+M** for mute, **Ctrl+F** for full screen and **Ctrl+Q** for quit. If saving fails, check the path in the window title or terminal, then choose **Retry** or **Resume**.

### Desktop preferences

Open **Settings** from the macOS application menu or the Linux pause menu. Opening Settings pauses the game and releases held buttons. Closing it preserves a manual pause.

- **Game Boy Controls** maps the eight buttons to individual physical keys. Defaults appear in the [controls table](#controls).
- **Application Shortcuts** accepts a letter, digit or comma with Command, Control or Option on macOS, or Ctrl or Alt on Linux. You can include Shift. Standard window commands such as ⌘W stay reserved.

Click a binding and press the new key combination. You can also use **Tab** and **Enter** to select a binding. In the native macOS Settings window, use **←** and **→** to switch sections. **Esc** cancels recording or closes Settings. Valid changes take effect immediately. Duplicate or reserved bindings leave the previous mapping in place. **Restore Defaults** resets only the selected section.

Switching away releases held buttons and pauses the game by default. Turn off **Pause when the game loses focus** to keep playing in the background. Returning resumes an automatic pause. A manual pause lasts until you resume.

All ROMs share `~/.config/gbterm/config.toml` (or `$XDG_CONFIG_HOME/gbterm/config.toml` when set to an absolute path). Bindings live in `[controls]` and `[shortcuts]`. Launching with `--mute` keeps audio changes local to that session. Changes to controls, shortcuts and focus behavior still persist.

```toml
[audio]
muted = false

[emulation]
pause_on_focus_loss = true
```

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

These defaults apply to desktop and terminal play. Remapping affects only the desktop app.

| Key | Game Boy button |
| --- | --- |
| Arrow keys | D-pad |
| X | A |
| Z | B |
| Enter | Start |
| Backspace | Select |
| Esc or Ctrl+C | Quit terminal play |

## Save and resume

Use the game's own save menu to record progress in battery-backed cartridge RAM. To continue, launch the same game and save slot, then use the game's **Continue** option.

In the ROM Library, select a game and choose a **Save** or click **New…** to name a fresh playthrough. Choose **Play** to launch it. On Linux, **Tab** switches between the game and save lists, **N** starts a new save name, and **Enter** confirms. Games without battery RAM launch with no slot.

- **Default** uses the original `.sav` beside the ROM, such as `rom/pokemon_red.sav`. Terminal play, direct launches and **File → Open ROM** always use Default.
- **Named saves** start with empty RAM and leave Default untouched. Renamed, moved and identical copies of a ROM share named saves. A different ROM revision has its own list.

Named slots live under `~/Library/Application Support/gbterm/saves` on macOS or `~/.local/share/gbterm/saves` on Linux. An absolute `XDG_DATA_HOME` overrides the base directory on either platform. Each slot starts as an empty `<ROM SHA-256>/<name>.slot/` directory and keeps a single `battery.sav` once RAM changes.

The desktop app writes changed RAM in the background after two seconds without changes, or every 30 seconds during continuous changes. The timer keeps running while paused. Quitting flushes any remaining changes. If a write fails, you can fix the save location and retry or keep playing with your progress in memory. Untouched games create no save file.

Terminal play writes battery RAM on exit with **Esc** or **Ctrl+C**.

## Export frames

```sh
cargo run --release -p gbterm -- --headless rom/pokemon_red.gb
```

The command writes four 160 × 144 PGM captures at frames 30, 60, 90, and 120 under `output/frames/` in the current working directory. See the [Mooneye test instructions](docs/mooneye.md) for emulator validation.
