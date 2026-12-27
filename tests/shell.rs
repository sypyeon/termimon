//! Runs the real program inside a real pseudo-terminal.
#![cfg(unix)]

use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

const BIN: &str = env!("CARGO_BIN_EXE_termimon");

/// A throwaway home folder, so tests never touch the real one or the network.
struct Home(PathBuf);

impl Home {
    /// As left by an earlier run: names and pictures already downloaded.
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let home = Home(std::env::temp_dir().join(format!("termimon-{}-{n}", std::process::id())));
        let names = "id,language,name,genus\n1,3,이상해씨,x\n25,3,피카츄,x\n25,9,Pikachu,x\n";
        std::fs::create_dir_all(home.cache().join("pokemon-icon")).unwrap();
        std::fs::write(home.cache().join("pokemon.csv"), names).unwrap();
        let species = "id,evolves_from_species_id\n1,\n2,\n25,2\n";
        std::fs::write(home.cache().join("pokemon_species.csv"), species).unwrap();
        let evolutions = "id,evolved_species_id,minimum_level\n1,25,3\n";
        std::fs::write(home.cache().join("pokemon_evolution.csv"), evolutions).unwrap();
        for id in [1, 25] {
            image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 180, 40, 255]))
                .save(home.cache().join(format!("pokemon-icon/{id}.png")))
                .unwrap();
        }
        home
    }

    fn with_partner() -> Self {
        let home = Home::new();
        std::fs::create_dir_all(home.partner().parent().unwrap()).unwrap();
        let row = "[[1,2,3],[1,2,3],[1,2,3],[1,2,3]]";
        let partner = format!(r#"{{"kind":"Pokemon","id":2,"name":"x","sprite":[{row},{row}]}}"#);
        std::fs::write(home.partner(), partner).unwrap();
        image::RgbaImage::from_pixel(4, 2, image::Rgba([1, 2, 3, 255]))
            .save(home.cache().join("pokemon-icon/2.png"))
            .unwrap();
        home
    }

    fn cache(&self) -> PathBuf {
        let mac = cfg!(target_os = "macos");
        self.0
            .join(if mac { "Library/Caches" } else { ".cache" })
            .join("termimon")
    }

    fn partner(&self) -> PathBuf {
        let mac = cfg!(target_os = "macos");
        let data = if mac {
            "Library/Application Support"
        } else {
            ".local/share"
        };
        self.0.join(data).join("termimon/partner.json")
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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
    fn start(home: &Home, args: &[&str], env: &[(&str, &str)]) -> Self {
        Self::run(BIN, home, args, env)
    }

    fn run(program: &str, home: &Home, args: &[&str], env: &[(&str, &str)]) -> Self {
        let pty = native_pty_system().openpty(size(24, 80)).unwrap();
        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        cmd.cwd(env!("CARGO_MANIFEST_DIR"));
        cmd.env("HOME", &home.0);
        for v in ["XDG_CACHE_HOME", "XDG_DATA_HOME"] {
            cmd.env_remove(v);
        }
        cmd.env_remove("TERMIMON");
        cmd.env_remove("TERMIMON_GITHUB_TOKEN");
        cmd.env_remove("TERMIMON_GRAPHICS");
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
    let home = Home::with_partner();
    let mut s = Session::start(&home, &[], &[]);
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
    let home = Home::with_partner();
    let mut s = Session::start(&home, &[], &[]);
    s.type_line("test -f Cargo.toml && echo yes-$((40+2))");
    s.wait_for("marker", |t| t.contains("yes-42"));
}

#[test]
fn passes_window_size_changes_to_the_shell() {
    let home = Home::with_partner();
    let mut s = Session::start(&home, &[], &[]);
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
    let home = Home::with_partner();
    let mut s = Session::start(&home, &[], &[]);
    s.type_line("sleep 30 & exit 0");
    assert_eq!(s.exit_code(), 0);
}

#[test]
fn running_it_inside_itself_opens_the_settings() {
    let home = Home::with_partner();
    let mut s = Session::start(&home, &[], &[("TERMIMON", "1")]);
    s.wait_for("settings", |t| t.contains("크기") && t.contains("도감"));
    write!(s.keyboard, "\x1b").unwrap();
    assert_eq!(s.exit_code(), 0);
}

#[test]
fn refuses_without_a_terminal() {
    let out = std::process::Command::new(BIN)
        .env_remove("TERMIMON")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("터미널"));
}

fn saved_name(home: &Home) -> Option<String> {
    let saved = std::fs::read_to_string(home.partner()).ok()?;
    Some(
        saved
            .split(r#""name":""#)
            .nth(1)?
            .split('"')
            .next()?
            .to_owned(),
    )
}

#[test]
fn select_searches_and_saves_the_choice() {
    let home = Home::new();
    let mut s = Session::start(&home, &["--select"], &[]);
    s.wait_for("gallery", |t| t.contains("이상해씨") && has_pet(t));
    write!(s.keyboard, "pika").unwrap();
    s.wait_for("search result", |t| {
        t.contains("피카츄") && !t.contains("이상해씨") && has_pet(t)
    });
    s.type_line("");
    s.wait_for("confirmation", |t| t.contains("피카츄 선택 완료"));
    assert_eq!(s.exit_code(), 0);
    assert_eq!(saved_name(&home).as_deref(), Some("피카츄"));
}

#[test]
fn first_start_asks_for_a_partner_then_opens_the_shell() {
    let home = Home::new();
    let mut s = Session::start(&home, &[], &[]);
    s.wait_for("gallery", |t| t.contains("이상해씨") && has_pet(t));
    s.type_line("");
    s.wait_for("shell with pet", |t| t.contains('$') && has_pet(t));
    assert_eq!(saved_name(&home).as_deref(), Some("이상해씨"));
}

#[test]
fn closing_the_first_gallery_still_opens_the_shell() {
    let home = Home::new();
    let mut s = Session::start(&home, &[], &[]);
    s.wait_for("gallery", |t| t.contains("이상해씨"));
    write!(s.keyboard, "\x1b").unwrap();
    s.wait_for("shell with pet", |t| t.contains('$') && has_pet(t));
    assert_eq!(saved_name(&home), None);
}

#[test]
fn selecting_inside_the_shell_changes_the_pet() {
    let home = Home::with_partner();
    let mut s = Session::start(&home, &[], &[]);
    s.wait_for("small pet", |t| t.contains('$') && has_pet(t));
    assert!(!s.screen.screen().contents().contains("▀▀▀▀▀▀▀▀"));
    s.type_line(&format!("'{BIN}' -select"));
    s.wait_for("gallery", |t| t.contains("이상해씨") && has_pet(t));
    s.type_line("");
    s.wait_for("bigger pet", |t| {
        t.contains("이상해씨 선택 완료") && t.contains("▀▀▀▀▀▀▀▀")
    });
}

#[test]
fn every_option_has_a_short_form() {
    let home = Home::with_partner();
    for (long, short, shows) in [
        ("--settings", "-s", "나오는 곳"),
        ("--select", "-ch", "검색:"),
        ("--dex", "-d", "검색:"),
        ("--evolve", "-e", "Lv.3부터 진화"),
        ("--game", "-g", "1. 뱀"),
        ("--status", "-st", "Lv.1"),
        ("--help", "-h", "--settings"),
    ] {
        for option in [long, short] {
            let mut s = Session::start(&home, &[option], &[]);
            s.wait_for(option, |t| t.contains(shows));
        }
        let help = std::process::Command::new(BIN).arg("-h").output().unwrap();
        assert!(help.status.success());
        let help = String::from_utf8(help.stdout).unwrap();
        let listed = |l: &str| l.contains(long) && l.split([' ', ',']).any(|w| w == short);
        assert!(help.lines().any(listed), "{long} {short} in {help}");
    }
    for (option, visible) in [("-p", false), ("--pet", true)] {
        let choice = if visible { "on" } else { "off" };
        assert_eq!(Session::start(&home, &[option, choice], &[]).exit_code(), 0);
        let settings = home.partner().with_file_name("settings.json");
        let settings = std::fs::read_to_string(settings).unwrap();
        assert!(settings.contains(&format!(r#""visible":{visible}"#)));
    }
}

#[test]
fn explains_unknown_options() {
    let out = std::process::Command::new(BIN)
        .arg("-what")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("사용법"));
}

#[test]
fn pet_can_be_turned_off_and_on_inside_the_shell() {
    let home = Home::with_partner();
    let mut s = Session::start(&home, &[], &[]);
    s.wait_for("pet", |t| t.contains('$') && has_pet(t));
    s.type_line(&format!("'{BIN}' -pet off"));
    s.wait_for("pet to leave", |t| t.contains("펫을 껐어요") && !has_pet(t));
    // Give it several ticks to wrongly come back.
    std::thread::sleep(Duration::from_millis(800));
    s.type_line("echo still-$((40+2))");
    s.wait_for("shell", |t| t.contains("still-42"));
    assert!(!has_pet(&s.screen.screen().contents()));
    s.type_line(&format!("'{BIN}' -pet on"));
    s.wait_for("pet to return", |t| t.contains("펫을 켰어요") && has_pet(t));
}

#[test]
fn pet_stays_off_the_next_time() {
    let home = Home::with_partner();
    for _ in 0..2 {
        // Turning it off twice is fine.
        assert_eq!(Session::start(&home, &["--pet", "off"], &[]).exit_code(), 0);
    }
    let mut s = Session::start(&home, &[], &[]);
    s.type_line("sleep 1; echo ready-$((40+2))");
    s.wait_for("shell", |t| {
        assert!(!has_pet(t), "{t}");
        t.contains("ready-42")
    });
}

#[test]
fn pet_option_needs_on_or_off() {
    for args in [&["--pet"][..], &["--pet", "maybe"]] {
        let out = std::process::Command::new(BIN).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&out.stderr).contains("--pet on|off"));
    }
}

impl Home {
    fn git(&self, args: &[&str]) {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(self.0.join("project"))
            .args(args)
            .env("HOME", &self.0)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn with_repo() -> Self {
        let home = Home::with_partner();
        std::fs::create_dir_all(home.0.join("project")).unwrap();
        home.git(&["init", "-q"]);
        home.git(&["config", "--global", "user.email", "me@example.com"]);
        home.git(&["config", "--global", "user.name", "me"]);
        home.commit();
        home
    }

    fn commit(&self) {
        self.git(&["commit", "-q", "--allow-empty", "-m", "x"]);
    }
}

#[test]
fn status_counts_commits_once() {
    let home = Home::with_repo();
    for _ in 0..2 {
        let mut s = Session::start(&home, &["--status"], &[]);
        s.wait_for("status", |t| {
            t.contains("Lv.2") && t.contains("10/300") && t.contains("연결 안 됨")
        });
        assert_eq!(s.exit_code(), 0);
    }
}

#[test]
fn committing_while_running_rewards_the_pet() {
    let home = Home::with_repo();
    let mut s = Session::start(&home, &[], &[]);
    s.wait_for("reward for the earlier commit", |t| t.contains("Lv.2"));
    s.wait_for("message to leave", |t| !t.contains("Lv.2") && has_pet(t));
    // Commits are told apart by their time in seconds.
    std::thread::sleep(Duration::from_millis(1100));
    home.commit();
    s.wait_for("reward", |t| t.contains("+10 EXP"));
}

#[test]
fn status_needs_a_partner() {
    let home = Home::new();
    let mut s = Session::start(&home, &["--status"], &[]);
    s.wait_for("hint", |t| t.contains("termimon --settings"));
    assert_eq!(s.exit_code(), 1);
}

#[test]
fn an_outdated_saved_picture_is_redrawn_on_start() {
    let home = Home::with_partner();
    std::fs::copy(
        home.cache().join("pokemon-icon/1.png"),
        home.cache().join("pokemon-icon/2.png"),
    )
    .unwrap();
    for args in [&["--game"][..], &[]] {
        let mut s = Session::start(&home, args, &[]);
        s.wait_for("the eight pixels wide picture", |t| t.contains("▀▀▀▀▀▀▀▀"));
    }
    assert_eq!(saved_name(&home).as_deref(), Some("x"));
}

#[test]
fn typing_game_earns_experience() {
    let home = Home::with_partner();
    let mut s = Session::start(&home, &["--game"], &[]);
    s.wait_for("menu", |t| t.contains("1. 뱀") && has_pet(t));
    write!(s.keyboard, "3").unwrap();
    s.wait_for("game", |t| t.contains("영어 타자") && t.contains('>'));
    for right in 1..=3 {
        // The current word is on the fourth line.
        let word = s.screen.screen().rows(0, 80).nth(3).unwrap();
        write!(s.keyboard, "{} ", word.trim()).unwrap();
        s.wait_for("next word", |t| t.contains(&format!("맞힘 {right}")));
    }
    write!(s.keyboard, "\x1b").unwrap();
    s.wait_for("result", |t| {
        t.contains("맞힌 단어 3개") && t.contains("+6 EXP  (오늘 6/300)")
    });
    write!(s.keyboard, "\x1b").unwrap();
    s.wait_for("menu again", |t| t.contains("1. 뱀"));
    write!(s.keyboard, "\x1b").unwrap();
    assert_eq!(s.exit_code(), 0);
}

#[test]
fn snake_game_ends_at_the_wall() {
    let home = Home::with_partner();
    let mut s = Session::start(&home, &["--game"], &[]);
    s.wait_for("menu", |t| t.contains("1. 뱀"));
    write!(s.keyboard, "\r").unwrap();
    s.wait_for("game", |t| t.contains("먹이 0") && t.contains('┌'));
    s.wait_for("result", |t| t.contains("다시 하기"));
}

#[test]
fn shows_real_pictures_when_the_terminal_can() {
    let home = Home::with_partner();
    std::fs::copy(
        home.cache().join("pokemon-icon/1.png"),
        home.cache().join("pokemon-icon/2.png"),
    )
    .unwrap();
    let mut s = Session::start(&home, &[], &[]);
    let mut received = vec![];
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut wait_for = |s: &mut Session, part: &str| {
        while !String::from_utf8_lossy(&received).contains(part) {
            assert!(Instant::now() < deadline, "no {part:?}");
            if let Ok(bytes) = s.output.recv_timeout(Duration::from_millis(50)) {
                received.extend(bytes);
            }
        }
    };
    wait_for(&mut s, "a=q,");
    // Typed before the answer, and must still reach the shell.
    write!(s.keyboard, "echo early-$((40+2))\r").unwrap();
    write!(s.keyboard, "\x1b_Gi=31;OK\x1b\\\x1b[6;20;10t\x1b[?62;c").unwrap();
    wait_for(&mut s, "early-42");
    wait_for(&mut s, "a=t,f=100");
    wait_for(&mut s, "a=p,");
    s.type_line("exit 5");
    wait_for(&mut s, "a=d,d=I");
    assert_eq!(s.exit_code(), 5);
}

#[test]
#[cfg(target_os = "linux")]
fn desktop_pet_explains_a_missing_desktop() {
    let home = Home::with_partner();
    let mut s = Session::start(&home, &["--desktop"], &[("DISPLAY", "")]);
    s.wait_for("reason", |t| t.contains("화면에 연결할 수 없어요"));
    assert_eq!(s.exit_code(), 1);
}

#[test]
fn dex_lists_raised_monsters_and_brings_one_back() {
    let home = Home::with_partner();
    let growth = r#"{"since":0,"counted":[],"days":{},"exp":{"pokemon-25":160}}"#;
    std::fs::write(home.partner().with_file_name("growth.json"), growth).unwrap();
    let mut s = Session::start(&home, &["--dex"], &[]);
    s.wait_for("dex", |t| {
        t.contains("Lv.5 피카츄") && !t.contains("이상해씨") && has_pet(t)
    });
    s.type_line("");
    s.wait_for("confirmation", |t| t.contains("피카츄 선택 완료"));
    assert_eq!(saved_name(&home).as_deref(), Some("피카츄"));
}

#[test]
fn evolves_once_the_level_is_reached() {
    let home = Home::with_partner();
    let growth = home.partner().with_file_name("growth.json");
    let exp = |n| format!(r#"{{"since":0,"counted":[],"days":{{}},"exp":{{"pokemon-2":{n}}}}}"#);
    std::fs::write(&growth, exp(39)).unwrap();
    let mut early = Session::start(&home, &["--evolve"], &[]);
    early.wait_for("reason", |t| t.contains("Lv.3부터 진화할 수 있어요"));
    assert_eq!(early.exit_code(), 1);

    std::fs::write(&growth, exp(40)).unwrap();
    let mut s = Session::start(&home, &["--evolve"], &[]);
    s.wait_for("choices", |t| {
        t.contains("x의 진화") && t.contains("Lv.3 피카츄") && has_pet(t)
    });
    s.type_line("");
    s.wait_for("confirmation", |t| t.contains("x → 피카츄 진화 완료!"));
    assert_eq!(saved_name(&home).as_deref(), Some("피카츄"));
    let saved = std::fs::read_to_string(&growth).unwrap();
    assert!(saved.contains(r#""pokemon-2":40"#) && saved.contains(r#""pokemon-25":40"#));
}

#[test]
fn settings_change_a_running_pet() {
    let home = Home::with_partner();
    let mut shell = Session::start(&home, &[], &[]);
    shell.wait_for("pet", has_pet);
    let mut settings = Session::start(&home, &["--settings"], &[]);
    settings.wait_for("settings", |t| t.contains("보이기") && t.contains("Lv."));
    // Past the place and the size, to showing or hiding.
    write!(settings.keyboard, "\x1b[B\x1b[B").unwrap();
    write!(settings.keyboard, "\x1b[C").unwrap();
    settings.wait_for("outcome", |t| t.contains("펫을 숨겼어요"));
    shell.wait_for("no pet", |t| !has_pet(t));
    write!(settings.keyboard, "\x1b[D").unwrap();
    shell.wait_for("pet again", has_pet);
}

#[test]
#[cfg(target_os = "linux")]
fn stays_in_the_terminal_without_a_desktop() {
    let home = Home::with_partner();
    let mut s = Session::start(&home, &["--settings"], &[("DISPLAY", "")]);
    s.wait_for("settings", |t| t.contains("나오는 곳"));
    write!(s.keyboard, "\x1b[C").unwrap();
    s.wait_for("reason", |t| t.contains("화면에 연결할 수 없어요"));
    write!(s.keyboard, "\x1b").unwrap();
    assert_eq!(s.exit_code(), 0);
    let mut shell = Session::start(&home, &[], &[("DISPLAY", "")]);
    shell.wait_for("pet", has_pet);
}

/// Enough of a terminal emulator: opens the user's shell.
#[cfg(target_os = "linux")]
fn open_terminal(home: &Home) -> Session {
    let env = [("SHELL", "/bin/bash"), ("PS1", "$ ")];
    Session::run("/bin/bash", home, &[], &env)
}

#[test]
#[cfg(target_os = "linux")]
fn starts_with_every_terminal_only_if_wanted() {
    let home = Home::with_partner();
    let file = home.0.join(".bashrc");
    std::fs::write(&file, "MINE=42\n").unwrap();
    let toggle = |key: &str, answer: &str| {
        let mut s = Session::start(&home, &["--settings"], &[("SHELL", "/bin/bash")]);
        s.wait_for("settings", |t| t.contains("자동 실행"));
        write!(s.keyboard, "\x1b[B\x1b[B\x1b[B{key}").unwrap();
        s.wait_for("outcome", |t| t.contains(answer));
    };

    toggle("\x1b[C", "저절로 시작돼요");
    let mut s = open_terminal(&home);
    s.wait_for("pet", has_pet);
    s.type_line("echo mine-$MINE-$TERMIMON");
    s.wait_for("the user's settings", |t| t.contains("mine-42-1"));
    // One exit closes the terminal.
    s.type_line("exit 3");
    assert_eq!(s.exit_code(), 0);

    // Commands run through the shell are left alone.
    let args = ["-ic", "echo plain-$((40+2))"];
    let mut s = Session::run("/bin/bash", &home, &args, &[]);
    s.wait_for("output", |t| t.contains("plain-42") && !has_pet(t));

    toggle("\x1b[D", "직접 실행할 때만");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "MINE=42\n");
}

#[test]
#[cfg(target_os = "linux")]
fn a_missing_termimon_does_not_break_the_shell() {
    let home = Home::with_partner();
    let mut s = Session::start(&home, &["--settings"], &[("SHELL", "/bin/bash")]);
    s.wait_for("settings", |t| t.contains("자동 실행"));
    write!(s.keyboard, "\x1b[B\x1b[B\x1b[B\x1b[C").unwrap();
    s.wait_for("outcome", |t| t.contains("저절로 시작돼요"));
    let file = home.0.join(".bashrc");
    let text = std::fs::read_to_string(&file).unwrap();
    // Uninstalled, and failing at once.
    for program in ["/nowhere/termimon", "/bin/false"] {
        std::fs::write(&file, text.replace(BIN, program)).unwrap();
        let mut s = open_terminal(&home);
        s.type_line("echo still-$((40+2))");
        s.wait_for("shell", |t| {
            t.contains("still-42") && !t.contains("No such")
        });
    }
}
