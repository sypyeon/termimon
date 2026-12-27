//! Runs the real desktop pet. Needs a desktop, so on Linux and the like it is
//! skipped unless there is a display. On Windows the settings cannot be kept
//! apart from the user's own.
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_termimon");

#[test]
fn one_pet_comes_out_and_leaves_when_told() {
    if !cfg!(target_os = "macos") && std::env::var_os("DISPLAY").is_none_or(|d| d.is_empty()) {
        eprintln!("skipped: no display");
        return;
    }
    let home = std::env::temp_dir().join(format!("termimon-desktop-{}", std::process::id()));
    let mac = cfg!(target_os = "macos");
    let data = home.join(if mac {
        "Library/Application Support/termimon"
    } else {
        ".local/share/termimon"
    });
    fs::create_dir_all(&data).unwrap();
    let partner = r#"{"kind":"Pokemon","id":25,"name":"피카츄","sprite":[[[255,220,0],null,[255,220,0]],[[255,220,0],[255,220,0],[255,220,0]]]}"#;
    fs::write(data.join("partner.json"), partner).unwrap();
    let place = |place: &str| {
        let text = format!(r#"{{"place":"{place}","size":"Medium","visible":true}}"#);
        fs::write(data.join("settings.json"), text).unwrap();
    };
    let start = || {
        let mut pet = Command::new(BIN)
            .arg("--desktop-pet")
            .env("HOME", &home)
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_CACHE_HOME")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let output = pet.stdout.take().unwrap();
        BufReader::new(output).read_line(&mut line).unwrap();
        (pet, line)
    };

    place("Desktop");
    let (mut first, line) = start();
    assert_eq!(line, "ready\n");
    let (second, line) = start();
    assert_eq!(line, "already out\n");
    assert_eq!(exit_code(second), 0);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(first.try_wait().unwrap(), None, "still out");
    place("Terminal");
    assert_eq!(exit_code(first), 0);
    fs::remove_dir_all(&home).unwrap();
}

fn exit_code(mut pet: Child) -> i32 {
    let started = Instant::now();
    loop {
        if let Some(status) = pet.try_wait().unwrap() {
            return status.code().unwrap();
        }
        if started.elapsed() > Duration::from_secs(10) {
            pet.kill().unwrap();
            panic!("the pet did not leave");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
