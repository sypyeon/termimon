//! Experience, earned with commits, issues and pull requests.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

use crate::github::{self, GitHub};
use crate::monsters::write_file;
use crate::partner::{self, Partner};
use crate::{NO_PARTNER, Result, commits, evolution, settings};

const COMMIT_EXP: u64 = 10;
pub const ISSUE_EXP: u64 = 100;
pub const PR_EXP: u64 = 50;
/// Extra for a pull request merged without anyone asking for changes.
pub const FIRST_TRY_BONUS: u64 = 50;
const DAILY_LIMIT: u64 = 300;
const MAX_LEVEL: u32 = 100;
/// Work from this long before the first run counts too.
const HEAD_START: u64 = 7 * 24 * 60 * 60;
/// How far back to look for commits written while termimon was not running.
const RECENT: u64 = 90 * 24 * 60 * 60;
const CHECK_COMMITS: Duration = Duration::from_secs(3);
const CHECK_GITHUB: Duration = Duration::from_secs(5 * 60);
const FIND_REPOS: Duration = Duration::from_secs(10 * 60);

/// Something worth experience.
pub struct Deed {
    /// Tells deeds apart, so that each counts once.
    pub key: String,
    /// When it was done, in Unix seconds.
    pub time: u64,
    pub exp: u64,
}

impl Deed {
    /// Told apart by the second it was written. Unlike the hash, that
    /// survives amending and rebasing.
    fn commit(time: u64) -> Self {
        Deed {
            key: format!("commit-{time}"),
            time,
            exp: COMMIT_EXP,
        }
    }
}

/// Everything that is remembered between runs.
#[derive(Serialize, Deserialize)]
pub struct Growth {
    /// Deeds before this moment do not count.
    since: u64,
    /// Keys of deeds already counted.
    counted: BTreeSet<String>,
    /// Experience earned on each day at normal speed, for the daily limit.
    days: BTreeMap<String, u64>,
    /// Experience of each monster, by `Partner::key`.
    exp: BTreeMap<String, u64>,
}

impl Growth {
    fn new(since: u64) -> Self {
        Growth {
            since,
            counted: BTreeSet::new(),
            days: BTreeMap::new(),
            exp: BTreeMap::new(),
        }
    }

    fn exp(&self, monster: &str) -> u64 {
        self.exp.get(monster).copied().unwrap_or(0)
    }

    fn earned_on(&self, day: &str) -> u64 {
        self.days.get(day).copied().unwrap_or(0)
    }

    /// Hands experience on to what a monster becomes. It keeps its own, so
    /// that it stays in the dex and can become something else later.
    fn evolve(&mut self, from: &str, to: &str) {
        let exp = self.exp(from).max(self.exp(to));
        if exp > 0 {
            self.exp.insert(to.to_owned(), exp);
        }
    }

    /// Moves a monster to the start of a level this far away.
    fn change_level(&mut self, monster: &str, by: i32) {
        let new = level(self.exp(monster)).saturating_add_signed(by);
        let exp = exp_for(new.clamp(1, MAX_LEVEL));
        self.exp.insert(monster.to_owned(), exp);
    }

    /// Rewards a monster for new deeds, up to the limit of the day each was
    /// done. Anything beyond the limit is lost.
    fn reward(&mut self, monster: &str, deeds: impl IntoIterator<Item = Deed>, percent: u64) {
        for deed in deeds {
            if deed.time < self.since || !self.counted.insert(deed.key) {
                continue;
            }
            let today = self.days.entry(day_of(deed.time)).or_default();
            let exp = deed.exp.min(DAILY_LIMIT - *today);
            *today += exp;
            *self.exp.entry(monster.to_owned()).or_default() += exp * percent / 100;
        }
    }
}

/// The date in the user's time zone.
fn day_of(time: u64) -> String {
    let time = i64::try_from(time).ok();
    time.and_then(|t| DateTime::from_timestamp(t, 0))
        .map(|t| t.with_timezone(&Local).format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// Changes the saved state, taking turns with other running termimons.
fn update(file: &Path, now: u64, change: impl FnOnce(&mut Growth)) -> Result<Growth> {
    fs::create_dir_all(file.parent().ok_or("file has no folder")?)?;
    // A separate file, because the real one is replaced on every save.
    let lock = fs::File::create(file.with_extension("lock"))?;
    lock.lock()?;
    let old = match fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => vec![],
        Err(e) => return Err(e.into()),
    };
    let mut growth = if old.is_empty() {
        Growth::new(now)
    } else {
        serde_json::from_slice(&old)
            .map_err(|e| format!("성장 기록이 손상됐어요 ({}): {e}", file.display()))?
    };
    change(&mut growth);
    let new = serde_json::to_vec(&growth)?;
    if new != old {
        write_file(file, &new)?;
    }
    Ok(growth)
}

fn level(exp: u64) -> u32 {
    let level = 1 + (exp / 10).isqrt();
    level.min(MAX_LEVEL.into()) as u32
}

/// Total experience needed to reach a level.
fn exp_for(level: u32) -> u64 {
    10 * u64::from(level - 1).pow(2)
}

/// What the pet says after growing, if it did.
fn announcement(before: u64, after: u64) -> Option<String> {
    let gained = after.checked_sub(before).filter(|&n| n > 0)?;
    let level_now = level(after);
    Some(if level_now > level(before) {
        format!("레벨 업! Lv.{level_now}")
    } else {
        format!("+{gained} EXP")
    })
}

fn describe(name: &str, exp: u64, today: u64, percent: u64) -> String {
    let level = level(exp);
    let progress = if level == MAX_LEVEL {
        "최고 레벨!".to_owned()
    } else {
        let done = exp - exp_for(level);
        let needed = exp_for(level + 1) - exp_for(level);
        format!("{} {done}/{needed}", bar(done, needed))
    };
    format!(
        "{name}  Lv.{level}\n경험치  {progress}\n오늘    {}",
        today_line(today, percent)
    )
}

/// Today's experience and its limit, as they are at a speed.
fn today_line(today: u64, percent: u64) -> String {
    let scaled = |exp| exp * percent / 100;
    format!("{}/{}", scaled(today), scaled(DAILY_LIMIT))
}

fn bar(done: u64, total: u64) -> String {
    const WIDTH: u64 = 20;
    let filled = done * WIDTH / total;
    (0..WIDTH)
        .map(|i| if i < filled { '█' } else { '░' })
        .collect()
}

/// The level of every monster that earned anything, by `Partner::key`.
pub fn levels() -> Result<HashMap<String, u32>> {
    let growth = update(&growth_file()?, now().saturating_sub(HEAD_START), |_| {})?;
    let earned = growth.exp.into_iter().filter(|(_, exp)| *exp > 0);
    Ok(earned.map(|(key, exp)| (key, level(exp))).collect())
}

/// Hands the experience of one monster on to what it becomes.
pub fn evolve(from: &str, to: &str) -> Result<()> {
    let since = now().saturating_sub(HEAD_START);
    update(&growth_file()?, since, |g| g.evolve(from, to)).map(drop)
}

/// Raises or lowers the partner's level, for trying things out.
pub fn change_level(partner: &Partner, by: i32) -> Result<()> {
    let since = now().saturating_sub(HEAD_START);
    update(&growth_file()?, since, |g| {
        g.change_level(&partner.key(), by)
    })
    .map(drop)
}

/// Counts new work everywhere, then describes the partner.
pub fn status() -> Result<String> {
    let partner = partner::load(&partner::path()?).ok_or(NO_PARTNER)?;
    let mut growth = reward(&partner, commit_deeds(&all_repos()))?;
    let github = match GitHub::from_env() {
        None => format!("연결 안 됨 ({}을 설정하면 이슈와 PR도 세요)", github::TOKEN),
        Some(github) => match github.deeds(growth.since, |k| growth.counted.contains(k)) {
            Ok(deeds) => {
                growth = reward(&partner, deeds)?;
                "연결됨".to_owned()
            }
            Err(e) => format!("확인하지 못했어요: {e}"),
        },
    };
    let today = growth.earned_on(&day_of(now()));
    let summary = describe(&partner.name, growth.exp(&partner.key()), today, percent());
    let evolution = match evolution::choices(partner.kind, partner.id) {
        Ok(_) => "지금 할 수 있어요: termimon --evolve".to_owned(),
        Err(e) => e.to_string(),
    };
    Ok(format!("{summary}\n진화    {evolution}\nGitHub  {github}"))
}

/// The partner's level and progress in a few short lines.
pub fn brief(partner: &Partner) -> Result<Vec<String>> {
    let growth = reward(partner, [])?;
    let exp = growth.exp(&partner.key());
    let today = growth.earned_on(&day_of(now()));
    Ok(brief_lines(&partner.name, exp, today, percent()))
}

fn brief_lines(name: &str, exp: u64, today: u64, percent: u64) -> Vec<String> {
    let level = level(exp);
    let progress = if level == MAX_LEVEL {
        "최고 레벨!".to_owned()
    } else {
        let start = exp_for(level);
        format!("경험치 {}/{}", exp - start, exp_for(level + 1) - start)
    };
    vec![
        format!("{name} Lv.{level}"),
        progress,
        format!("오늘 {}", today_line(today, percent)),
    ]
}

/// What a single deed came to.
pub struct Earned {
    exp: u64,
    today: String,
    level: u32,
    level_up: bool,
}

impl Earned {
    pub fn describe(&self) -> String {
        let mut text = format!("+{} EXP  (오늘 {})", self.exp, self.today);
        if self.level_up {
            text += &format!("  레벨 업! Lv.{}", self.level);
        }
        text
    }
}

/// Rewards a finished game, within the daily limit.
pub fn reward_game(partner: &Partner, exp: u64) -> Result<Earned> {
    let clock = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let game = Deed {
        key: format!("game-{}", clock.as_nanos()),
        time: clock.as_secs(),
        exp,
    };
    let key = partner.key();
    let mut before = 0;
    let since = now().saturating_sub(HEAD_START);
    let growth = update(&growth_file()?, since, |g| {
        before = g.exp(&key);
        // A game without points is not worth remembering.
        g.reward(&key, (exp > 0).then_some(game), percent());
    })?;
    let after = growth.exp(&key);
    Ok(Earned {
        exp: after - before,
        today: today_line(growth.earned_on(&day_of(now())), percent()),
        level: level(after),
        level_up: level(after) > level(before),
    })
}

/// Keeps rewarding the partner for new work, calling `announce` with what to
/// say each time. Returns when `announce` does not want any more.
pub fn watch(mut announce: impl FnMut(String) -> bool) -> Result<()> {
    let partner_file = partner::path()?;
    let github = GitHub::from_env();
    let mut repos = vec![];
    let mut next_search = Instant::now();
    let mut next_github = Instant::now();
    let mut seen = HashMap::<PathBuf, Option<SystemTime>>::new();
    let mut last: Option<(String, u64)> = None;
    loop {
        // Without a partner, deeds wait until there is one to reward.
        if let Some(partner) = partner::load(&partner_file) {
            let key = partner.key();
            let growth = reward(&partner, [])?;
            let before = match last.take() {
                Some((k, exp)) if k == key => exp,
                _ => growth.exp(&key),
            };
            if Instant::now() >= next_search {
                next_search = Instant::now() + FIND_REPOS;
                repos = all_repos();
            }
            let active: Vec<_> = repos
                .iter()
                .filter(|r| {
                    let activity = commits::last_activity(r);
                    seen.insert(r.to_path_buf(), activity) != Some(activity)
                })
                .cloned()
                .collect();
            let mut deeds = commit_deeds(&active);
            if let Some(github) = &github
                && Instant::now() >= next_github
            {
                next_github = Instant::now() + CHECK_GITHUB;
                // When offline, the next check will find the same ones.
                let found = github.deeds(growth.since, |k| growth.counted.contains(k));
                deeds.extend(found.unwrap_or_default());
            }
            // Read again even without deeds: another window may have counted.
            let after = reward(&partner, deeds)?.exp(&key);
            last = Some((key, after));
            if let Some(mut message) = announcement(before, after) {
                if evolution::unlocked((partner.kind, partner.id), level(before), level(after)) {
                    message += " 진화할 수 있어요!";
                }
                if !announce(message) {
                    return Ok(());
                }
            }
        }
        thread::sleep(CHECK_COMMITS);
    }
}

fn reward(partner: &Partner, deeds: impl IntoIterator<Item = Deed>) -> Result<Growth> {
    let since = now().saturating_sub(HEAD_START);
    update(&growth_file()?, since, |g| {
        g.reward(&partner.key(), deeds, percent())
    })
}

fn commit_deeds(repos: &[PathBuf]) -> Vec<Deed> {
    // Generous; `Growth` knows exactly how far back to count.
    let times = repos
        .iter()
        .flat_map(|r| commits::own_commit_times(r, now().saturating_sub(RECENT)));
    times.map(Deed::commit).collect()
}

/// Everything under the home folder, plus wherever the user is now.
fn all_repos() -> Vec<PathBuf> {
    let mut repos = dirs::home_dir().map_or(vec![], |home| commits::find_repos(&home));
    let here = std::env::current_dir().ok();
    if let Some(repo) = here.and_then(|h| commits::containing_repo(&h))
        && !repos.contains(&repo)
    {
        repos.push(repo);
    }
    repos
}

/// How much of the usual experience the user wants.
fn percent() -> u64 {
    settings::load().speed.percent()
}

fn growth_file() -> Result<PathBuf> {
    Ok(partner::folder()?.join("growth.json"))
}

fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_shows_progress_until_the_last_level() {
        let lines = brief_lines("피카츄", 100, 30, 100);
        assert_eq!(lines, ["피카츄 Lv.4", "경험치 10/70", "오늘 30/300"]);
        assert_eq!(brief_lines("뮤", 1_000_000, 0, 100)[1], "최고 레벨!");
    }

    /// 15 minutes past an hour, so nearby seconds share a day in any time zone.
    const T: u64 = 1_700_000_100;
    const DAY: u64 = 24 * 60 * 60;

    fn commits(times: impl IntoIterator<Item = u64>) -> Vec<Deed> {
        times.into_iter().map(Deed::commit).collect()
    }

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("termimon-{name}-{}", std::process::id()))
    }

    #[test]
    fn levels_get_steadily_harder() {
        let levels = [
            (0, 1),
            (9, 1),
            (10, 2),
            (39, 2),
            (40, 3),
            (810, 10),
            (98_010, 100),
            (u64::MAX, 100),
        ];
        for (exp, expected) in levels {
            assert_eq!(level(exp), expected, "{exp}");
        }
        for l in 1..=MAX_LEVEL {
            assert_eq!(level(exp_for(l)), l);
        }
    }

    #[test]
    fn each_deed_counts_once() {
        let mut g = Growth::new(T);
        g.reward("a", commits([T, T + 1, T + 1, T - 1]), 100);
        assert_eq!(g.exp("a"), 20);
        // Switching partners must not count old work again.
        g.reward("b", commits([T, T + 1, T + 2]), 100);
        assert_eq!((g.exp("a"), g.exp("b")), (20, 10));
    }

    #[test]
    fn speed_changes_both_experience_and_the_limit() {
        for (percent, one, most) in [(50, 5, 150), (100, 10, 300), (300, 30, 900)] {
            let mut g = Growth::new(0);
            g.reward("a", commits([T]), percent);
            assert_eq!(g.exp("a"), one);
            g.reward("a", commits(T..T + 40), percent);
            assert_eq!(g.exp("a"), most);
            let today = brief_lines("x", 0, g.earned_on(&day_of(T)), percent).pop();
            assert_eq!(today, Some(format!("오늘 {most}/{most}")));
        }
    }

    #[test]
    fn a_new_speed_does_not_reopen_a_finished_day() {
        let mut g = Growth::new(0);
        g.reward("a", commits(T..T + 30), 50);
        g.reward("a", commits([T + 50]), 300);
        assert_eq!(g.exp("a"), 150);
    }

    #[test]
    fn developers_move_through_the_levels() {
        let mut g = Growth::new(0);
        g.reward("a", commits([T]), 100);
        assert_eq!(level(g.exp("a")), 2);
        g.change_level("a", 1);
        assert_eq!(g.exp("a"), exp_for(3));
        g.change_level("a", -1);
        assert_eq!(g.exp("a"), exp_for(2));
        for _ in 0..200 {
            g.change_level("a", 1);
        }
        assert_eq!(level(g.exp("a")), MAX_LEVEL);
        g.change_level("a", -1);
        assert_eq!(level(g.exp("a")), MAX_LEVEL - 1);
        g.change_level("new", -1);
        assert_eq!(g.exp("new"), 0);
    }

    #[test]
    fn evolving_hands_on_experience() {
        let mut g = Growth::new(T);
        g.reward("a", commits([T, T + 1]), 100);
        g.evolve("a", "b");
        assert_eq!((g.exp("a"), g.exp("b")), (20, 20));
        g.reward("b", commits([T + 2]), 100);
        g.evolve("a", "b");
        assert_eq!(g.exp("b"), 30, "never loses any");
        g.evolve("new", "c");
        assert_eq!(g.exp("c"), 0);
    }

    #[test]
    fn a_day_has_a_limit_shared_by_all_monsters() {
        let mut g = Growth::new(0);
        g.reward("a", commits(T..T + 29), 100);
        let issue = || Deed {
            key: "issue-1".into(),
            time: T,
            exp: ISSUE_EXP,
        };
        g.reward("b", [issue()], 100);
        assert_eq!((g.exp("a"), g.exp("b")), (290, 10));
        g.reward("a", commits([T + 30]), 100);
        assert_eq!(g.exp("a"), 290);
        assert_eq!(g.earned_on(&day_of(T)), DAILY_LIMIT);
        g.reward("a", commits([T + DAY]), 100);
        assert_eq!(g.exp("a"), 300, "a new day");
        g.reward("a", [issue()], 100);
        assert_eq!(g.exp("a"), 300, "what the limit cut off stays lost");
    }

    #[test]
    fn saves_between_updates_and_never_overwrites_a_damaged_file() {
        let dir = temp("growth");
        let file = dir.join("growth.json");
        update(&file, T, |g| g.reward("a", commits([T]), 100)).unwrap();
        // Counting starts from the first run, not from this later one.
        let g = update(&file, T + DAY, |g| g.reward("a", commits([T, T + 5]), 100)).unwrap();
        assert_eq!(g.exp("a"), 20);
        fs::write(&file, "damaged").unwrap();
        assert!(update(&file, 0, |_| {}).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "damaged");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn simultaneous_updates_are_all_kept() {
        let dir = temp("growth-many");
        let file = dir.join("growth.json");
        thread::scope(|s| {
            for t in 0..8u64 {
                let file = &file;
                s.spawn(move || {
                    for i in 0..10 {
                        update(file, 0, |g| g.reward("a", commits([T + t * DAY + i]), 100))
                            .unwrap();
                    }
                });
            }
        });
        assert_eq!(update(&file, 0, |_| {}).unwrap().exp("a"), 800);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn announces_experience_and_level_ups() {
        assert_eq!(announcement(40, 40), None);
        assert_eq!(announcement(40, 60).as_deref(), Some("+20 EXP"));
        assert_eq!(announcement(80, 100).as_deref(), Some("레벨 업! Lv.4"));
    }

    #[test]
    fn describes_the_partner() {
        let text = describe("피카츄", 60, 30, 100);
        for part in ["피카츄", "Lv.3", "20/50", "30/300"] {
            assert!(text.contains(part), "{part} in {text}");
        }
        assert!(describe("x", u64::MAX, 0, 100).contains("Lv.100"));
        assert_eq!(bar(0, 50), "░".repeat(20));
    }
}
