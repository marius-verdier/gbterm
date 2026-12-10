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

const PEACH: &[u8] = b"\x1b[38;2;250;179;135";
const INACTIVE: &[u8] = b"\x1b[38;2;166;173;200";
const A_PRESSED: &[u8] = b"\x1b[38;2;207;110;151";
const A_RELEASED: &[u8] = b"\x1b[38;2;164;70;112";

impl Terminal {
    fn expect_focus(&mut self, title: &str) -> Vec<u8> {
        let output = self.expect(title.as_bytes());
        let last_peach = output
            .windows(PEACH.len())
            .rposition(|bytes| bytes == PEACH);
        let last_inactive = output
            .windows(INACTIVE.len())
            .rposition(|bytes| bytes == INACTIVE);
        assert!(
            last_peach > last_inactive,
            "{title} did not get the peach border"
        );
        output
    }

    fn expect_gray(&mut self, value: u8) {
        self.expect(gray(value).as_bytes());
    }

    fn expect_control_and_gray(&mut self, control_color: &[u8], shade: u8) {
        let marker = gray(shade);
        let output = self.expect(control_color);
        if !output
            .windows(marker.len())
            .any(|bytes| bytes == marker.as_bytes())
        {
            self.expect(marker.as_bytes());
        }
    }
}

fn gray(value: u8) -> String {
    format!("\x1b[38;2;{value};{value};{value}")
}

#[test]
fn split_terminal_shows_the_game_explorer_and_colored_controls() {
    let mut terminal = Terminal::play(&[0x18, 0xFE]); // JR -2
    let game = terminal.expect_focus("Game Boy");
    assert!(String::from_utf8_lossy(&game).contains('╭'));
    let explorer = terminal.expect(b"Explorer");
    assert!(
        explorer
            .windows(INACTIVE.len())
            .any(|bytes| bytes == INACTIVE)
    );
    terminal.expect_gray(255);
    terminal.expect(A_RELEASED);
    terminal.expect(b"Arrows");
    terminal.expect(b" Start");
    terminal.quit();
}

#[test]
fn buttons_change_shading_and_release_with_game_input() {
    let mut terminal = Terminal::play(&[
        0x3E, 0x10, 0xE0, 0x00, // Select the action buttons in JOYP.
        0xF0, 0x00, 0xE6, 0x01, 0x3D, 0xE0, 0x47, // Paint black while A is held.
        0x18, 0xF7,
    ]);
    terminal.expect(b" Start");

    terminal.send(b"\x1b[120;1:1u"); // X press
    terminal.expect_control_and_gray(A_PRESSED, 0);

    terminal.send(b"\x1b[120;1:3u"); // X release
    terminal.expect_control_and_gray(A_RELEASED, 255);

    terminal.send(b"\x1b[120;1:1u");
    terminal.expect_control_and_gray(A_PRESSED, 0);
    terminal.send(b"\x1b[O"); // Terminal focus lost
    terminal.expect_control_and_gray(A_RELEASED, 255);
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
    terminal.expect_focus("Game Boy");
    terminal.expect(b" Start");
    terminal.send(b"\x1b[120;1:1u");
    terminal.expect_control_and_gray(A_PRESSED, 0);

    terminal.send(b"\x1b[9;1:1u\x1b[9;1:3u");
    let output = terminal.expect_focus("Explorer");
    assert!(!String::from_utf8_lossy(&output).contains("\x1b[2J"));
    terminal.expect(A_RELEASED);
    terminal.expect_gray(170);
    terminal.expect_gray(255);

    // X stays physically held when focus returns. Explorer must have ignored it.
    terminal.send(b"\x1b[120;1:3u\x1b[120;1:1u\x1b[9;2:1u\x1b[9;2:3u");
    terminal.expect_focus("Game Boy");
    terminal.resize(98, 24);
    terminal.expect(b"\x1b[2J");
    let output = terminal.expect(b" Start");
    assert!(
        !output
            .windows(A_PRESSED.len())
            .any(|bytes| bytes == A_PRESSED)
    );
    terminal.expect_gray(170);
    terminal.expect_gray(255);

    terminal.send(b"\x1b[Z"); // Legacy Shift+Tab.
    terminal.expect_focus("Explorer");
    terminal.send(b"\x1b[9;1:1u");
    terminal.expect_focus("Game Boy");
    terminal.quit();
}

#[test]
fn shrinking_from_explorer_restores_game_input() {
    let mut terminal = Terminal::play(&[
        0x3E, 0x10, 0xE0, 0x00, // Select the action buttons in JOYP.
        0xF0, 0x00, 0xE6, 0x01, 0x3D, 0xE0, 0x47, // Paint black while A is held.
        0x18, 0xF7,
    ]);
    terminal.expect(b" Start");
    terminal.send(b"\x1b[9;1:1u"); // Focus Explorer.
    terminal.expect_focus("Explorer");

    terminal.resize(44, 20);
    terminal.expect(b"\x1b[2J");
    terminal.expect_focus("Game Boy");
    terminal.expect(b" Start");
    terminal.send(b"\x1b[9;1:1u"); // Hidden Explorer cannot take focus.
    terminal.send(b"\x1b[120;1:1u");
    terminal.expect_gray(0);
    terminal.send(b"\x1b[120;1:3u");
    terminal.expect_gray(255);

    terminal.resize(22, 8);
    terminal.expect(b"\x1b[2J");
    let small = terminal.expect("▀".as_bytes());
    assert!(!String::from_utf8_lossy(&small).contains("Game Boy"));
    terminal.send(b"\x1b[120;1:1u"); // Game input works in the LCD-only view.
    terminal.expect_gray(0);
    terminal.send(b"\x1b[120;1:3u");
    terminal.expect_gray(255);

    terminal.resize(100, 24);
    terminal.expect(b"\x1b[2J");
    terminal.expect_focus("Game Boy");
    terminal.expect(b"Explorer");
    terminal.send(b"\x1b[120;1:1u");
    terminal.expect_gray(0);
    terminal.quit();
}
