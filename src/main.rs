mod commits;
mod desktop;
mod evolution;
mod friends;
mod gallery;
mod games;
mod github;
mod graphics;
mod growth;
mod http;
mod look;
mod monsters;
mod overlay;
mod partner;
mod pet;
mod random;
mod scanner;
mod screen;
mod settings;
mod sprite;
mod startup;

use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crossterm::terminal;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};

use gallery::Gallery;
use graphics::Support;
use look::Frames;
use monsters::{Kind, Store};
use overlay::Overlay;
use partner::Partner;
use pet::Pet;
use random::Random;
use settings::{Page, Place, Settings, Size};
use sprite::Colours;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const TICK: Duration = Duration::from_millis(250);
/// How many ticks a message stays.
const MESSAGE_TICKS: u32 = 16;
/// How long to keep collecting output once the shell has exited.
const DRAIN: Duration = Duration::from_millis(50);
/// Set for the shell inside, so termimon can tell it is already running.
const MARKER: &str = "TERMIMON";

const NO_PARTNER: &str = "아직 파트너가 없어요. 먼저 골라 주세요: termimon --settings";
const HELP: &str = "\
사용법: termimon [옵션]

옵션 없이 실행하면 펫이 나와요.

  -s,  --settings    설정
  -ch, --select      파트너 고르기
  -e,  --evolve      진화하기
  -d,  --dex         도감
  -g,  --game        게임하기
  -st, --status      레벨과 경험치 보기
  -p,  --pet on|off  펫 켜고 끄기
  -h,  --help        이 도움말";
const NOT_A_TERMINAL: &str = "터미널에서 실행해 주세요";

enum Event {
    Output(Vec<u8>),
    Exited(u8),
    /// Something for the pet to say.
    Announce(String),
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
    // The old picture still works if this fails.
    let _ = refresh_picture();
    let options: Vec<_> = std::env::args().skip(1).collect();
    // The long names with a single dash are from earlier versions.
    match options.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => start(),
        ["-s" | "--settings" | "-settings"] => change_settings(),
        ["-ch" | "--select" | "-select"] => Ok(report(select()?)),
        ["-d" | "--dex" | "-dex"] => Ok(report(dex()?)),
        ["-e" | "--evolve" | "-evolve"] => evolve(),
        ["-p" | "--pet" | "-pet", choice @ ("on" | "off")] => {
            let visible = choice == "on";
            settings::apply(Settings {
                visible,
                ..settings::load()
            })?;
            println!(
                "{}",
                if visible {
                    "펫을 켰어요."
                } else {
                    "펫을 껐어요. 다시 켜려면: termimon --pet on"
                }
            );
            Ok(0)
        }
        ["-desktop" | "--desktop"] => {
            settings::apply(Settings {
                place: Place::Desktop,
                visible: true,
                ..settings::load()
            })?;
            start()
        }
        [startup::OPTION] => terminal_opened(),
        ["--desktop-pet"] => desktop::run(&partner::path()?),
        ["-g" | "--game" | "-game"] => games::run().map(|()| 0),
        ["-st" | "--status" | "-status"] => {
            println!("{}", growth::status()?);
            Ok(0)
        }
        ["-h" | "--help"] => {
            println!("{HELP}");
            Ok(0)
        }
        _ => Err(format!("모르는 옵션이에요.\n\n{HELP}").into()),
    }
}

/// Brings the pet out wherever the settings say.
fn start() -> Result<u8> {
    let settings = settings::load();
    // Nothing more to start here, so the user must want something else.
    if settings.place == Place::Terminal && std::env::var_os(MARKER).is_some() {
        return change_settings();
    }
    if partner::load(&partner::path()?).is_none() {
        select()?;
    }
    if settings.place == Place::Terminal {
        return run_shell();
    }
    desktop::start().map_err(|e| format!("{e}\n터미널에 나오게 하려면: termimon --settings"))?;
    println!(
        "{}",
        if settings.visible {
            "데스크톱에 나왔어요. 바꾸려면: termimon --settings"
        } else {
            "펫을 숨겨 두었어요. 보이게 하려면: termimon --settings"
        }
    );
    Ok(0)
}

/// Runs in each new terminal if the user wants that. Succeeds once the shell
/// inside has ended, so that the one around it ends too. Fails to let that
/// one go on as usual.
fn terminal_opened() -> Result<u8> {
    const GO_ON: u8 = 1;
    let settings = settings::load();
    let ready = partner::load(&partner::path()?).is_some();
    if std::env::var_os(MARKER).is_some() || !settings.visible || !ready {
        return Ok(GO_ON);
    }
    match settings.place {
        Place::Terminal => run_shell().map(|_| 0),
        Place::Desktop => desktop::start().map(|()| GO_ON),
    }
}

fn change_settings() -> Result<u8> {
    settings::run(|page| match page {
        Page::Partner => select().map(drop),
        Page::Dex => dex().map(drop),
        Page::Evolution => evolve().map(drop),
        Page::Games => games::run(),
    })?;
    Ok(0)
}

fn report(chosen: Option<Partner>) -> u8 {
    match chosen {
        Some(partner) => println!("{} 선택 완료!", partner.name),
        None => println!("선택하지 않고 닫았어요."),
    }
    0
}

/// Lets the user pick any monster as partner.
fn select() -> Result<Option<Partner>> {
    pick(Gallery::new(current_kind()?))
}

/// Lets the user pick a partner raised before.
fn dex() -> Result<Option<Partner>> {
    pick(Gallery::dex(current_kind()?, growth::levels()?))
}

/// Lets the user pick what the partner becomes, if it is ready.
fn evolve() -> Result<u8> {
    let partner = partner::load(&partner::path()?).ok_or(NO_PARTNER)?;
    let choices = evolution::choices(partner.kind, partner.id);
    let choices = choices.map_err(|e| format!("{}: {e}", partner.name))?;
    let Some(evolved) = gallery::choose(Gallery::evolution(&partner, choices))? else {
        println!("진화하지 않고 닫았어요.");
        return Ok(0);
    };
    growth::evolve(&partner.key(), &evolved.key())?;
    partner::save(&partner::path()?, &evolved)?;
    println!("{} → {} 진화 완료!", partner.name, evolved.name);
    Ok(0)
}

/// Lets the user pick a partner from a gallery and saves it.
fn pick(gallery: Gallery) -> Result<Option<Partner>> {
    let chosen = gallery::choose(gallery)?;
    if let Some(partner) = &chosen {
        partner::save(&partner::path()?, partner)?;
    }
    Ok(chosen)
}

fn current_kind() -> Result<Kind> {
    let current = partner::load(&partner::path()?);
    Ok(current.map_or(Kind::Pokemon, |p| p.kind))
}

/// Redraws the saved picture, in case a newer version draws it better.
fn refresh_picture() -> Result<()> {
    let file = partner::path()?;
    let Some(partner) = partner::load(&file) else {
        return Ok(());
    };
    let picture = Store::new()?.saved_picture(partner.kind, partner.id);
    if let Some(picture) = picture {
        let new = Partner::new(partner.kind, partner.id, partner.name.clone(), &picture);
        if new != partner {
            partner::save(&file, &new)?;
        }
    }
    Ok(())
}

fn run_shell() -> Result<u8> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(NOT_A_TERMINAL.into());
    }
    let partner_file = partner::path()?;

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
    start.extend_from_slice(graphics::QUESTION);
    show(&start)?;

    let (typed, keys) = channel();
    thread::spawn(move || read_keys(typed));
    let (support, typed_early) = graphics::listen(|wait| keys.recv_timeout(wait).ok());
    // Some terminals print questions they do not understand.
    show(b"\x1b[m\x1b[H\x1b[J")?;

    // Bounded, so a flood of output slows the program down, not fills memory.
    let (events, inbox) = sync_channel(64);
    let output = events.clone();
    let announcements = events.clone();
    thread::spawn(move || forward_output(reader, output));
    thread::spawn(move || forward_keys(typed_early, &keys, keyboard));
    // Failing to count commits is no reason to disturb the shell; the same
    // problem is reported by `termimon --status`.
    thread::spawn(move || growth::watch(|m| announcements.send(Event::Announce(m)).is_ok()));
    thread::spawn(partner::renew);
    thread::spawn(move || {
        let code = child
            .wait()
            .map_or(1, |s| u8::try_from(s.exit_code()).unwrap_or(1));
        let _ = events.send(Event::Exited(code));
    });

    play(
        &inbox,
        (rows, cols),
        support,
        &partner_file,
        |rows, cols| Ok(pty.master.resize(pty_size(rows, cols))?),
    )
}

/// The main loop: shows shell output and moves the pet until the shell exits.
fn play(
    inbox: &Receiver<Event>,
    mut size: (u16, u16),
    mut support: Support,
    partner_file: &Path,
    resize_shell: impl Fn(u16, u16) -> Result<()>,
) -> Result<u8> {
    let mut overlay = Overlay::new(size.0, size.1, Colours::detect());
    let mut pet = Pet::new(Random::from_clock(), Frames::text(pet::placeholder()));
    let mut watch = PartnerWatch::new(partner_file);
    let mut partner = None;
    support.cell = support.cell.or_else(cell_size);
    let mut next_tick = Instant::now();
    let mut settings = settings::load();
    let mut message: Option<(String, u32)> = None;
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
                        Event::Announce(text) => message = Some((text, MESSAGE_TICKS)),
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) if exit_code.is_none() => {}
            Err(_) => {
                overlay.close(&mut out);
                show(&out)?;
                return Ok(exit_code.unwrap_or(1));
            }
        }

        if Instant::now() >= next_tick {
            next_tick = Instant::now() + TICK;
            let before = std::mem::replace(&mut settings, settings::load());
            let chosen = watch.changed();
            let changed = chosen.is_some() || settings.size != before.size;
            partner = chosen.or(partner);
            if let Some(partner) = partner.as_ref().filter(|_| changed) {
                pet.set_frames(frames(partner, settings.size, support));
            }
            pet.tick(size.1);
            message = message.and_then(|(text, left)| Some((text, left.checked_sub(1)?)));
            let (cols, rows) = terminal::size()?;
            if (rows, cols) != size {
                size = (rows, cols);
                overlay.resize(rows, cols);
                resize_shell(rows, cols)?;
                // Zooming changes both the number of cells and their size.
                let cell = cell_size().or(support.cell);
                if cell != support.cell
                    && let Some(partner) = &partner
                {
                    support.cell = cell;
                    pet.set_frames(frames(partner, settings.size, support));
                }
            }
        }
        let here = settings.visible && settings.place == Place::Terminal;
        match pet.position(size.1) {
            Some(at) if exit_code.is_none() && here => {
                let label = message.as_ref().map(|(text, _)| text.as_str());
                overlay.draw(pet.look(), at, label, &mut out);
            }
            _ => overlay.erase(&mut out),
        }
        show(&out)?;
    }
}

/// Shows the original picture if possible, and text blocks otherwise.
fn frames(partner: &Partner, size: Size, support: Support) -> Frames {
    let store = Store::new().ok();
    let saved = store.and_then(|s| s.saved_picture(partner.kind, partner.id));
    let images = || {
        support.protocol?;
        Frames::images(saved.as_ref()?, size.cells(), support)
    };
    let blocks = || Some(sprite::shrink(saved.as_ref()?, size.blocks()));
    images().unwrap_or_else(|| Frames::text(blocks().unwrap_or_else(|| partner.sprite.clone())))
}

/// Height and width of a cell in pixels, if the system knows.
fn cell_size() -> Option<(u32, u32)> {
    let window = terminal::window_size().ok()?;
    let height = window.height.checked_div(window.rows)?;
    let width = window.width.checked_div(window.columns)?;
    (height > 0 && width > 0).then_some((height.into(), width.into()))
}

/// Notices when `termimon --select` picks someone else, even in another window.
struct PartnerWatch {
    file: PathBuf,
    seen: Option<SystemTime>,
}

impl PartnerWatch {
    fn new(file: &Path) -> Self {
        PartnerWatch {
            file: file.to_owned(),
            seen: None,
        }
    }

    fn changed(&mut self) -> Option<Partner> {
        let modified = std::fs::metadata(&self.file)
            .and_then(|m| m.modified())
            .ok();
        if modified == self.seen {
            return None;
        }
        self.seen = modified;
        partner::load(&self.file)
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

fn read_keys(typed: Sender<Vec<u8>>) {
    let mut stdin = io::stdin();
    let mut buf = [0; 4096];
    loop {
        let keys = match stdin.read(&mut buf) {
            // On Windows the standard library reports Ctrl-Z as end of input.
            Ok(0) if cfg!(windows) => b"\x1a",
            Ok(n @ 1..) => &buf[..n],
            _ => return,
        };
        if typed.send(keys.to_vec()).is_err() {
            return;
        }
    }
}

fn forward_keys(typed_early: Vec<u8>, keys: &Receiver<Vec<u8>>, mut shell: impl Write) {
    for keys in std::iter::once(typed_early).chain(keys) {
        if shell.write_all(&keys).and_then(|()| shell.flush()).is_err() {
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
