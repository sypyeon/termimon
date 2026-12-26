//! Finds the user's own commits in local git repositories.
//!
//! Everything here only reads, and nothing leaves the computer.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

/// How many folders deep to look for repositories.
const DEPTH: u32 = 6;
/// Folders that are large, generated, or (on macOS) guarded by a permission
/// prompt, and unlikely to hold the user's projects.
const SKIP: [&str; 10] = [
    "node_modules",
    "target",
    "vendor",
    "venv",
    "Library",
    "Applications",
    "Music",
    "Movies",
    "Pictures",
    "AppData",
];

/// Repositories under a folder. Does not look for more inside a repository,
/// except when `root` itself is one, as with dotfiles kept in the home folder.
pub fn find_repos(root: &Path) -> Vec<PathBuf> {
    let mut repos = vec![];
    if is_repo(root) {
        repos.push(root.to_owned());
    }
    search(root, DEPTH, &mut repos);
    repos
}

fn search(folder: &Path, depth: u32, repos: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // Links are not followed: `file_type` reports the link itself.
        let is_folder = entry.file_type().is_ok_and(|t| t.is_dir());
        if !is_folder || name.starts_with('.') || SKIP.contains(&&*name) {
            continue;
        }
        let path = entry.path();
        if is_repo(&path) {
            repos.push(path);
        } else if depth > 1 {
            search(&path, depth - 1, repos);
        }
    }
}

/// Linked worktrees have a `.git` file instead and are covered by their
/// main repository.
fn is_repo(folder: &Path) -> bool {
    folder.join(".git").is_dir()
}

pub fn containing_repo(folder: &Path) -> Option<PathBuf> {
    folder.ancestors().find(|f| is_repo(f)).map(Path::to_owned)
}

/// Changes whenever something is committed. Much cheaper than running git.
pub fn last_activity(repo: &Path) -> Option<SystemTime> {
    let git = repo.join(".git");
    let worktrees = fs::read_dir(git.join("worktrees"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|w| w.path());
    std::iter::once(git)
        .chain(worktrees)
        .filter_map(|g| fs::metadata(g.join("logs/HEAD")).ok()?.modified().ok())
        .max()
}

/// When the user wrote each of their commits, in Unix seconds, going back to
/// `since`. Merges are left out. Empty if git is missing or fails.
pub fn own_commit_times(repo: &Path, since: u64) -> Vec<u64> {
    let Some(me) = git(repo, &["config", "user.email"]) else {
        return vec![];
    };
    let me = me.trim().to_lowercase();
    let since_option = format!("--since=@{since}");
    // Only branches: stashes are commits too, but not ones anybody made.
    let log = git(
        repo,
        &[
            "log",
            "--branches",
            "--no-merges",
            "--format=%at %ae",
            &since_option,
        ],
    );
    log.unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(_, author)| author.to_lowercase() == me)
        .filter_map(|(time, _)| time.parse().ok())
        .filter(|&time| time >= since)
        .collect()
}

fn git(repo: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(["--no-pager", "-c", "log.showSignature=false", "-C"])
        .arg(repo)
        .args(args)
        // Set when termimon was started from a git hook or alias.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let success = output.status.success();
    success.then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("termimon-git-{}-{n}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Folder(path)
        }

        fn repo(&self, name: &str) -> PathBuf {
            let repo = self.0.join(name);
            fs::create_dir_all(&repo).unwrap();
            git(&repo, &["init", "-q", "-b", "main"], 0);
            git(&repo, &["config", "user.email", "Me@example.com"], 0);
            git(&repo, &["config", "user.name", "me"], 0);
            git(&repo, &["config", "commit.gpgsign", "false"], 0);
            repo
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn git(repo: &Path, args: &[&str], time: u64) {
        let out = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_AUTHOR_DATE", format!("@{time} +0000"))
            .env("GIT_COMMITTER_DATE", format!("@{time} +0000"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn commit(repo: &Path, time: u64, extra: &[&str]) {
        let args = [&["commit", "-q", "--allow-empty", "-m", "x"], extra].concat();
        git(repo, &args, time);
    }

    #[test]
    fn finds_repositories_but_skips_hidden_and_generated_folders() {
        let f = Folder::new();
        let mut expected = vec![f.repo("a"), f.repo("work/42/minishell")];
        f.repo(".cache/tool");
        f.repo("web/node_modules/lib");
        expected.sort();
        let mut found = find_repos(&f.0);
        found.sort();
        assert_eq!(found, expected);
    }

    #[test]
    fn a_repository_at_the_root_does_not_hide_the_others() {
        let f = Folder::new();
        f.repo("");
        let inner = f.repo("project");
        assert_eq!(find_repos(&f.0).len(), 2);
        assert!(find_repos(&f.0).contains(&inner));
    }

    #[test]
    fn finds_the_repository_around_a_folder() {
        let f = Folder::new();
        let repo = f.repo("a");
        fs::create_dir_all(repo.join("src/deep")).unwrap();
        assert_eq!(containing_repo(&repo.join("src/deep")), Some(repo.clone()));
        assert_eq!(containing_repo(&repo), Some(repo));
    }

    #[test]
    fn counts_only_own_recent_commits_on_every_branch() {
        let f = Folder::new();
        let repo = f.repo("a");
        commit(&repo, 1_600_000_000, &[]);
        commit(&repo, 1_700_000_000, &[]);
        commit(
            &repo,
            1_700_000_100,
            &["--author", "Other <other@example.com>"],
        );
        commit(&repo, 1_700_000_200, &["--author", "me <me@EXAMPLE.com>"]);
        git(&repo, &["checkout", "-q", "-b", "feature/x"], 0);
        commit(&repo, 1_700_000_300, &[]);
        git(&repo, &["checkout", "-q", "main"], 0);
        let mut times = own_commit_times(&repo, 1_650_000_000);
        times.sort();
        assert_eq!(times, [1_700_000_000, 1_700_000_200, 1_700_000_300]);
    }

    #[test]
    fn ignores_stashes_merges_and_empty_repositories() {
        let f = Folder::new();
        let repo = f.repo("a");
        assert!(own_commit_times(&repo, 1_600_000_000).is_empty());
        fs::write(repo.join("file"), "1").unwrap();
        git(&repo, &["add", "."], 0);
        commit(&repo, 1_700_000_000, &[]);
        fs::write(repo.join("file"), "2").unwrap();
        git(&repo, &["stash", "-q"], 1_700_000_100);
        git(&repo, &["checkout", "-q", "-b", "b"], 0);
        commit(&repo, 1_700_000_200, &[]);
        git(&repo, &["checkout", "-q", "main"], 0);
        git(
            &repo,
            &["merge", "-q", "--no-ff", "-m", "m", "b"],
            1_700_000_300,
        );
        let mut times = own_commit_times(&repo, 1_600_000_000);
        times.sort();
        assert_eq!(times, [1_700_000_000, 1_700_000_200]);
    }

    #[test]
    fn committing_changes_the_last_activity() {
        let f = Folder::new();
        let repo = f.repo("a");
        let before = last_activity(&repo);
        commit(&repo, 1_700_000_000, &[]);
        let first = last_activity(&repo);
        assert_ne!(before, first);
        let tree = f.0.join("tree");
        git(
            &repo,
            &["worktree", "add", "-q", "-b", "w", tree.to_str().unwrap()],
            0,
        );
        let first = last_activity(&repo);
        std::thread::sleep(std::time::Duration::from_millis(30));
        commit(&tree, 1_700_000_100, &[]);
        assert_ne!(first, last_activity(&repo), "commit in a linked worktree");
    }
}
