#![cfg(any(target_os = "macos", target_os = "linux"))]

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::OFlags;
use rustix::process::{Pid, Signal, kill_process};
use rustix::pty::{grantpt, ptsname, unlockpt};
use rustix::termios::{Winsize, tcsetwinsize};

struct Terminal {
    child: Child,
    master: File,
    pending: Vec<u8>,
}

impl Terminal {
    fn play(program: &[u8]) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let rom_path = directory.path().join("test.gb");
        let mut rom = vec![0; 0x8000];
        rom[0x100..0x103].copy_from_slice(&[0xC3, 0x50, 0x01]); // JP $0150
        rom[0x150..0x150 + program.len()].copy_from_slice(program);
        fs::write(&rom_path, rom).unwrap();

        // OpenOptions opens both ends with close-on-exec set.
        let mut options = OpenOptions::new();
        options
            .read(true)
            .write(true)
            .custom_flags(OFlags::NOCTTY.bits() as i32);
        let master = options.open("/dev/ptmx").unwrap();
        grantpt(&master).unwrap();
        unlockpt(&master).unwrap();
        let name = ptsname(&master, Vec::new()).unwrap();
        let slave = options
            .open(Path::new(std::ffi::OsStr::from_bytes(name.to_bytes())))
            .unwrap();
        tcsetwinsize(&slave, winsize(100, 24)).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_gbterm"))
            .args(["--mute"])
            .arg(rom_path)
            .stdin(slave.try_clone().unwrap())
            .stdout(slave.try_clone().unwrap())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut terminal = Self {
            child,
            master,
            pending: Vec::new(),
        };
        terminal.expect(b"\x1b[?u\x1b[c");
        terminal.send(b"\x1b[?11u\x1b[?1;2c");
        terminal
    }

    fn resize(&self, columns: u16, rows: u16) {
        tcsetwinsize(&self.master, winsize(columns, rows)).unwrap();
        let pid = Pid::from_raw(self.child.id() as i32).unwrap();
        kill_process(pid, Signal::WINCH).unwrap();
    }

    fn send(&mut self, bytes: &[u8]) {
        self.master.write_all(bytes).unwrap();
    }

    fn expect(&mut self, bytes: &[u8]) -> Vec<u8> {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(index) = self.pending.windows(bytes.len()).position(|w| w == bytes) {
                return self.pending.drain(..index + bytes.len()).collect();
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            let timeout = Timespec {
                tv_sec: remaining.as_secs() as _,
                tv_nsec: remaining.subsec_nanos() as _,
            };
            let mut fds = [PollFd::new(&self.master, PollFlags::IN)];
            assert!(
                !remaining.is_zero() && poll(&mut fds, Some(&timeout)).unwrap() > 0,
                "timed out waiting for {:?}; received {:?}",
                String::from_utf8_lossy(bytes),
                String::from_utf8_lossy(&self.pending[..self.pending.len().min(400)])
            );
            let mut buffer = [0; 8192];
            let count = self.master.read(&mut buffer).unwrap();
            assert!(count > 0, "gbterm closed the terminal");
            self.pending.extend_from_slice(&buffer[..count]);
        }
    }

    fn quit(mut self) {
        self.send(b"\x1b[99;5u"); // Ctrl+C
        self.expect(b"\x1b[?1049l");
        assert!(self.child.wait().unwrap().success());
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn winsize(columns: u16, rows: u16) -> Winsize {
    Winsize {
        ws_col: columns,
        ws_row: rows,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

#[test]
fn wide_terminal_shows_game_boy_and_explorer_together() {
    let mut terminal = Terminal::play(&[0x18, 0xFE]); // JR -2
    terminal.expect("╔═ Game Boy ".as_bytes());
    terminal.expect("┌─ Explorer ".as_bytes());
    terminal.expect(b"Arrows D-pad");
    terminal.expect(b"X A");
    terminal.expect(b"Enter Start");
    terminal.expect("╭".as_bytes());
    let output = terminal.expect(b"[Start]");
    let handheld = String::from_utf8_lossy(&output);
    for label in ["▲", "◀", "▶", "▼", "(A)", "(B)", "[Select]"] {
        assert!(
            handheld.contains(label),
            "{label} missing from the Game Boy"
        );
    }
    terminal.expect("▀".as_bytes());
    terminal.quit();
}

#[test]
fn buttons_highlight_and_release_with_game_input() {
    let mut terminal = Terminal::play(&[
        0x3E, 0x10, 0xE0, 0x00, // Select the action buttons in JOYP.
        0xF0, 0x00, 0xE6, 0x01, 0x3D, 0xE0, 0x47, // Set BGP to black while A is held.
        0x18, 0xF7, // Repeat the JOYP read.
    ]);
    terminal.expect(b"\x1b[38;2;255;255;255m");

    terminal.send(b"\x1b[120;1:1u"); // X press
    terminal.expect(b"\x1b[7m(A)\x1b[27m");
    terminal.expect(b"\x1b[38;2;0;0;0m");

    terminal.send(b"\x1b[120;1:3u"); // X release
    terminal.expect(b"(A)");
    terminal.expect(b"\x1b[38;2;255;255;255m");

    terminal.send(b"\x1b[120;1:1u");
    terminal.expect(b"\x1b[7m(A)\x1b[27m");
    terminal.expect(b"\x1b[38;2;0;0;0m");
    terminal.send(b"\x1b[O"); // Terminal focus lost
    terminal.expect(b"(A)");
    terminal.expect(b"\x1b[38;2;255;255;255m");
    terminal.quit();
}

#[test]
fn pane_focus_releases_game_input_and_keeps_the_game_running() {
    let mut terminal = Terminal::play(&[
        0x3E, 0x10, 0xE0, 0x00, // Select the action buttons in JOYP.
        0xF0, 0x00, 0xE6, 0x01, 0x28, 0x0A, // If A is pressed, choose black.
        0xF0, 0x04, 0xE6, 0x20, 0x28, 0x06, // Otherwise use DIV to alternate colors.
        0x3E, 0x55, 0x18, 0x02, // Light gray.
        0x3E, 0xFF, // Black.
        0xE0, 0x47, 0x18, 0xEA, // Write BGP and loop.
    ]);
    terminal.expect("╔═ Game Boy ".as_bytes());
    terminal.send(b"\x1b[120;1:1u"); // X press
    terminal.expect(b"\x1b[7m(A)\x1b[27m");
    terminal.expect(b"\x1b[38;2;0;0;0m");

    terminal.send(b"\x1b[9;1:1u\x1b[9;1:3u"); // Tab press and release
    let output = terminal.expect("╔═ Explorer ".as_bytes());
    let focus = String::from_utf8_lossy(&output);
    assert!(focus.contains("┌─ Game Boy "));
    assert!(!focus.contains("\x1b[2J"));
    assert!(!focus.contains("FOCUSED"));
    terminal.expect(b"(A)");
    terminal.expect(b"\x1b[38;2;170;170;170m");
    terminal.expect(b"\x1b[38;2;255;255;255m");

    // Return with X still held. The keyboard stream processes X before Shift+Tab.
    terminal.send(b"\x1b[120;1:3u\x1b[120;1:1u\x1b[9;2:1u\x1b[9;2:3u");
    let mut output = terminal.expect("╔═ Game Boy ".as_bytes());
    output.extend(terminal.expect(b"\x1b[0m"));
    assert!(!String::from_utf8_lossy(&output).contains("\x1b[7m(A)"));

    // Check a fresh draw after the focus change instead of reusing queued pixels.
    terminal.resize(98, 24);
    terminal.expect(b"\x1b[2J");
    let output = terminal.expect(b"[Start]");
    let redraw = String::from_utf8_lossy(&output);
    assert!(redraw.contains("(A)"));
    assert!(!redraw.contains("\x1b[7m(A)"));
    terminal.expect(b"\x1b[38;2;170;170;170m");
    terminal.expect(b"\x1b[38;2;255;255;255m");
    terminal.send(b"\x1b[Z"); // Legacy Shift+Tab encoding
    terminal.expect("╔═ Explorer ".as_bytes());
    terminal.send(b"\x1b[9;1:1u");
    terminal.expect("╔═ Game Boy ".as_bytes());
    terminal.quit();
}

#[test]
fn a_narrow_terminal_shows_the_focused_pane_and_restores_the_split() {
    let mut terminal = Terminal::play(&[0x18, 0xFE]); // JR -2
    terminal.expect(b"[Start]");

    terminal.resize(100, 15);
    terminal.expect(b"\x1b[2J");
    terminal.expect(b"Enter Start");
    let output = terminal.expect("▀".as_bytes());
    let compact = String::from_utf8_lossy(&output);
    assert!(compact.contains("▲"));
    assert!(!compact.contains("╭"));

    terminal.resize(100, 7);
    terminal.expect(b"\x1b[2J");
    terminal.expect(b"Backspace Select");
    terminal.expect(b"Enter Start");
    terminal.expect("▀".as_bytes());

    terminal.resize(40, 15);
    terminal.expect(b"\x1b[2J");
    terminal.expect(b"Backspace Select");
    terminal.expect(b"Enter Start");
    terminal.expect("▀".as_bytes());

    terminal.resize(40, 24);
    terminal.expect(b"\x1b[2J");
    let output = terminal.expect(b"[Start]");
    let narrow = String::from_utf8_lossy(&output);
    assert!(narrow.contains("Game Boy"));
    assert!(!narrow.contains("Explorer"));

    for (columns, rows) in [(22, 8), (16, 12)] {
        terminal.resize(columns, rows);
        terminal.expect(b"\x1b[2J");
        terminal.expect(b"Start");
        terminal.expect("▀".as_bytes());
    }

    terminal.resize(22, 24);
    terminal.expect(b"\x1b[2J");
    terminal.expect(b"Enter Start");
    let output = terminal.expect(b"Start");
    let compact = String::from_utf8_lossy(&output);
    for label in ["▲", "◀", "▼", "▶", "(A)", "(B)", "Sel"] {
        assert!(
            compact.contains(label),
            "{label} missing from the compact controls"
        );
    }
    terminal.send(b"\x1b[120;1:1u");
    terminal.expect(b"\x1b[7m(A)\x1b[27m");
    terminal.send(b"\x1b[120;1:3u");

    terminal.send(b"\x1b[9;1:1u");
    terminal.expect(b"\x1b[2J");
    let output = terminal.expect(b"Tab/Shift+Tab Focus");
    let narrow = String::from_utf8_lossy(&output);
    assert!(narrow.contains("╔═ Explorer "));
    assert!(!narrow.contains("Game Boy"));

    terminal.resize(100, 24);
    terminal.expect(b"\x1b[2J");
    let output = terminal.expect("╔═ Explorer ".as_bytes());
    assert!(String::from_utf8_lossy(&output).contains("Game Boy"));
    terminal.quit();
}
