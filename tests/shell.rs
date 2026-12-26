//! Runs the real program inside a real pseudo-terminal.
#![cfg(unix)]

use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

const BIN: &str = env!("CARGO_BIN_EXE_termimon");

struct Session {
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    keyboard: Box<dyn Write + Send>,
    output: Receiver<Vec<u8>>,
    screen: vt100::Parser,
}

fn size(rows: u16, cols: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

impl Session {
    fn start(env: &[(&str, &str)]) -> Self {
        let pty = native_pty_system().openpty(size(24, 80)).unwrap();
        let mut cmd = CommandBuilder::new(BIN);
        cmd.cwd(env!("CARGO_MANIFEST_DIR"));
        cmd.env_remove("TERMIMON");
        cmd.env("SHELL", "/bin/sh");
        cmd.env("PS1", "$ ");
        for (k, v) in env {
            cmd.env(k, v);
        }
        let child = pty.slave.spawn_command(cmd).unwrap();
        let mut reader = pty.master.try_clone_reader().unwrap();
        let (tx, output) = channel();
        std::thread::spawn(move || {
            let mut buf = [0; 4096];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                if tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        Session {
            keyboard: pty.master.take_writer().unwrap(),
            master: pty.master,
            child,
            output,
            screen: vt100::Parser::new(
                NonZeroU16::new(24).unwrap(),
                NonZeroU16::new(80).unwrap(),
                0,
            ),
        }
    }

    fn type_line(&mut self, line: &str) {
        write!(self.keyboard, "{line}\r").unwrap();
    }

    fn wait_for(&mut self, what: &str, ready: impl Fn(&str) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready(&self.screen.screen().contents()) {
            if let Ok(bytes) = self.output.recv_timeout(Duration::from_millis(50)) {
                self.screen.process(&bytes);
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}:\n{}",
                self.screen.screen().contents()
            );
        }
    }

    fn exit_code(&mut self) -> u32 {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.exit_code();
            }
            assert!(Instant::now() < deadline, "did not exit");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn has_pet(screen: &str) -> bool {
    screen.contains('▀')
}

#[test]
fn runs_the_shell_with_a_pet_and_returns_its_exit_code() {
    let mut s = Session::start(&[]);
    s.wait_for("prompt", |t| t.contains('$'));
    s.type_line("printf '%s\\n' 안녕 1 2 3 4 5 6");
    s.wait_for("output", |t| t.lines().any(|l| l.starts_with("안녕")));
    s.wait_for("pet", has_pet);
    s.type_line("exit 3");
    assert_eq!(s.exit_code(), 3);
    s.wait_for("pet to leave", |t| !has_pet(t));
}

#[test]
fn starts_in_the_current_directory() {
    let mut s = Session::start(&[]);
    s.type_line("test -f Cargo.toml && echo yes-$((40+2))");
    s.wait_for("marker", |t| t.contains("yes-42"));
}

#[test]
fn passes_window_size_changes_to_the_shell() {
    let mut s = Session::start(&[]);
    s.type_line("stty size");
    s.wait_for("size", |t| t.contains("24 80"));
    s.master.resize(size(30, 100)).unwrap();
    s.screen
        .set_size(NonZeroU16::new(30).unwrap(), NonZeroU16::new(100).unwrap());
    std::thread::sleep(Duration::from_millis(600));
    s.type_line("stty size");
    s.wait_for("new size", |t| t.contains("30 100"));
}

#[test]
fn background_job_does_not_block_exit() {
    let mut s = Session::start(&[]);
    s.type_line("sleep 30 & exit 0");
    assert_eq!(s.exit_code(), 0);
}

#[test]
fn refuses_to_run_inside_itself() {
    let mut s = Session::start(&[("TERMIMON", "1")]);
    s.wait_for("message", |t| t.contains("already running"));
    assert_eq!(s.exit_code(), 1);
}

#[test]
fn refuses_without_a_terminal() {
    let out = std::process::Command::new(BIN)
        .env_remove("TERMIMON")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("terminal"));
}
