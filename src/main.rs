mod overlay;
mod pet;
mod scanner;

use std::io::{self, IsTerminal, Read, Write};
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossterm::terminal;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};

use overlay::Overlay;
use pet::Pet;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const TICK: Duration = Duration::from_millis(250);
/// How long to keep collecting output once the shell has exited.
const DRAIN: Duration = Duration::from_millis(50);
/// Set for the shell inside, so termimon can tell it is already running.
const MARKER: &str = "TERMIMON";

enum Event {
    Output(Vec<u8>),
    Exited(u8),
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("termimon: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<u8> {
    if std::env::args_os().len() > 1 {
        return Err("no options are supported yet; run it as just `termimon`".into());
    }
    if std::env::var_os(MARKER).is_some() {
        return Err("already running in this terminal (type `exit` to leave)".into());
    }
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("must be run in a terminal".into());
    }

    let (cols, rows) = terminal::size()?;
    let pty = native_pty_system().openpty(pty_size(rows, cols))?;
    let mut child = pty.slave.spawn_command(shell()?)?;
    drop(pty.slave);
    let reader = pty.master.try_clone_reader()?;
    let keyboard = pty.master.take_writer()?;

    let _raw = RawMode::enable()?;
    // Scroll earlier text out of view: we must know everything on the screen
    // to be able to restore what the pet covers.
    let mut start = format!("\x1b[{rows};1H").into_bytes();
    start.extend(std::iter::repeat_n(b'\n', rows.into()));
    start.extend_from_slice(b"\x1b[H");
    show(&start)?;

    // Bounded, so a flood of output slows the program down, not fills memory.
    let (events, inbox) = sync_channel(64);
    let output = events.clone();
    thread::spawn(move || forward_output(reader, output));
    thread::spawn(move || forward_keys(keyboard));
    thread::spawn(move || {
        let code = child
            .wait()
            .map_or(1, |s| u8::try_from(s.exit_code()).unwrap_or(1));
        let _ = events.send(Event::Exited(code));
    });

    play(&inbox, (rows, cols), |rows, cols| {
        Ok(pty.master.resize(pty_size(rows, cols))?)
    })
}

/// The main loop: shows shell output and moves the pet until the shell exits.
fn play(
    inbox: &Receiver<Event>,
    mut size: (u16, u16),
    resize_shell: impl Fn(u16, u16) -> Result<()>,
) -> Result<u8> {
    let mut overlay = Overlay::new(size.0, size.1);
    let mut pet = Pet::new(seed());
    let mut next_tick = Instant::now() + TICK;
    let mut exit_code = None;

    loop {
        let wait = match exit_code {
            Some(_) => DRAIN,
            None => next_tick.saturating_duration_since(Instant::now()),
        };
        let mut out = Vec::new();
        match inbox.recv_timeout(wait) {
            Ok(first) => {
                // Take what is already waiting too, to redraw the pet less often.
                for event in std::iter::once(first).chain(inbox.try_iter().take(16)) {
                    match event {
                        Event::Output(bytes) => overlay.feed(&bytes, &mut out),
                        Event::Exited(code) => exit_code = Some(code),
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) if exit_code.is_none() => {}
            Err(_) => {
                overlay.erase(&mut out);
                show(&out)?;
                return Ok(exit_code.unwrap_or(1));
            }
        }

        if Instant::now() >= next_tick {
            next_tick = Instant::now() + TICK;
            pet.tick(size.1);
            let (cols, rows) = terminal::size()?;
            if (rows, cols) != size {
                size = (rows, cols);
                overlay.resize(rows, cols);
                resize_shell(rows, cols)?;
            }
        }
        match pet.position(size.1) {
            Some(at) if exit_code.is_none() => overlay.draw(&pet.sprite(), at, &mut out),
            _ => overlay.erase(&mut out),
        }
        show(&out)?;
    }
}

fn shell() -> Result<CommandBuilder> {
    let program = CommandBuilder::new_default_prog().get_shell();
    let mut command = CommandBuilder::new(program);
    command.cwd(std::env::current_dir()?);
    command.env(MARKER, "1");
    Ok(command)
}

fn forward_output(mut reader: impl Read, events: SyncSender<Event>) {
    let mut buf = [0; 8192];
    while let Ok(n @ 1..) = reader.read(&mut buf) {
        if events.send(Event::Output(buf[..n].to_vec())).is_err() {
            break;
        }
    }
}

fn forward_keys(mut shell: impl Write) {
    let mut stdin = io::stdin();
    let mut buf = [0; 4096];
    loop {
        let keys = match stdin.read(&mut buf) {
            // On Windows the standard library reports Ctrl-Z as end of input.
            Ok(0) if cfg!(windows) => b"\x1a",
            Ok(n @ 1..) => &buf[..n],
            _ => return,
        };
        if shell.write_all(keys).and_then(|()| shell.flush()).is_err() {
            return;
        }
    }
}

/// Written in one go, so the pet does not flicker.
fn show(out: &[u8]) -> io::Result<()> {
    if out.is_empty() {
        return Ok(());
    }
    let mut stdout = io::stdout().lock();
    stdout.write_all(out)?;
    stdout.flush()
}

fn pty_size(rows: u16, cols: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn seed() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |d| d.subsec_nanos())
}

/// Hands every key straight to us; undone on drop, even after a panic.
struct RawMode {
    #[cfg(windows)]
    input: (crossterm_winapi::ConsoleMode, u32),
}

impl RawMode {
    #[cfg(unix)]
    fn enable() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        Ok(RawMode {})
    }

    #[cfg(windows)]
    fn enable() -> io::Result<Self> {
        use crossterm_winapi::{ConsoleMode, Handle};
        const ENABLE_VIRTUAL_TERMINAL_INPUT: u32 = 0x0200;

        if !crossterm::ansi_support::supports_ansi() {
            return Err(io::Error::other(
                "this console is too old; use Windows Terminal",
            ));
        }
        let console = ConsoleMode::from(Handle::input_handle()?);
        let original = console.mode()?;
        terminal::enable_raw_mode()?;
        let raw = RawMode {
            input: (console, original),
        };
        // Deliver arrow keys and the like as escape sequences.
        raw.input
            .0
            .set_mode(raw.input.0.mode()? | ENABLE_VIRTUAL_TERMINAL_INPUT)?;
        Ok(raw)
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = terminal::disable_raw_mode();
        #[cfg(windows)]
        let _ = self.input.0.set_mode(self.input.1);
    }
}
