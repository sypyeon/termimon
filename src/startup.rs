//! Starts termimon with every new terminal, through a few lines in the
//! shell's own settings file.

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::Result;

pub const AVAILABLE: bool = cfg!(unix);
/// The option those lines use. Succeeds if the terminal should close after.
pub const OPTION: &str = "--terminal-opened";

const BEGIN: &str = "# >>> termimon >>>";
const END: &str = "# <<< termimon <<<";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shell {
    Bash,
    Zsh,
    Fish,
}

impl Shell {
    fn detect() -> Result<Self> {
        let path = PathBuf::from(std::env::var_os("SHELL").unwrap_or_default());
        match path.file_name().and_then(OsStr::to_str) {
            Some("bash") => Ok(Shell::Bash),
            Some("zsh") => Ok(Shell::Zsh),
            Some("fish") => Ok(Shell::Fish),
            _ => Err("자동 실행은 bash, zsh, fish에서만 돼요".into()),
        }
    }

    /// The file it reads whenever a terminal opens.
    fn file(self) -> Result<PathBuf> {
        let home = dirs::home_dir().ok_or("홈 폴더를 찾을 수 없어요")?;
        let folder = |variable: &str| std::env::var_os(variable).map(PathBuf::from);
        Ok(match self {
            // Terminals on macOS open login shells, which skip `.bashrc`.
            Shell::Bash if cfg!(target_os = "macos") => home.join(".bash_profile"),
            Shell::Bash => home.join(".bashrc"),
            Shell::Zsh => folder("ZDOTDIR").unwrap_or(home).join(".zshrc"),
            Shell::Fish => folder("XDG_CONFIG_HOME")
                .unwrap_or(home.join(".config"))
                .join("fish/config.fish"),
        })
    }

    /// Only for shells a person types in, and not within termimon. If
    /// termimon is gone or fails, the shell goes on as usual.
    ///
    /// (In fish, `exit` does not end a shell that is still starting.)
    ///
    /// The terminal is named explicitly because some prompts redirect input
    /// and output while the shell starts.
    fn block(self, program: &str) -> String {
        let program = format!("'{}'", program.replace('\'', r"'\''"));
        let run = format!("{program} {OPTION} 2>/dev/null </dev/tty >/dev/tty");
        let lines = match self {
            Shell::Bash | Shell::Zsh => format!(
                r#"case $- in *i*)
  if [ -z "${{TERMIMON-}}${{BASH_EXECUTION_STRING-}}${{ZSH_EXECUTION_STRING-}}" ] && [ -x {program} ]; then
    {run} && exit
  fi ;;
esac"#
            ),
            Shell::Fish => format!(
                r#"if status is-interactive; and test -z "$TERMIMON"; and test -x {program}
    {run}; and exec true
end"#
            ),
        };
        format!("{BEGIN}\n# Added by `termimon --settings`; turn it off there.\n{lines}\n{END}\n")
    }
}

/// Turns this on or off for the user's shell.
pub fn set(on: bool) -> Result<()> {
    let shell = Shell::detect()?;
    let file = shell.file()?;
    let old = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", file.display()).into()),
    };
    let mut new = without_block(&old)
        .ok_or_else(|| format!("{}의 termimon 부분을 직접 지워 주세요", file.display()))?;
    if on {
        let program = std::env::current_exe()?;
        let program = program.to_str().ok_or("unusual program path")?;
        if !new.is_empty() && !new.ends_with('\n') {
            new.push('\n');
        }
        new += &shell.block(program);
    }
    if new != old {
        replace(&file, &new)?;
    }
    Ok(())
}

/// Removes our lines. `None` if it is unclear where they end.
fn without_block(text: &str) -> Option<String> {
    let mut kept = String::new();
    let mut inside = false;
    for line in text.split_inclusive('\n') {
        match line.trim_end() {
            BEGIN if inside => return None,
            BEGIN => inside = true,
            END if inside => inside = false,
            _ if inside => {}
            _ => kept += line,
        }
    }
    (!inside).then_some(kept)
}

/// Replaces a file in one step, keeping its permissions. If it is a link, as
/// with many people's dotfiles, replaces what it points to.
fn replace(file: &Path, text: &str) -> Result<()> {
    let file = fs::canonicalize(file).unwrap_or_else(|_| file.to_owned());
    fs::create_dir_all(file.parent().ok_or("file has no folder")?)?;
    let mut name = file.file_name().ok_or("file has no name")?.to_owned();
    name.push(format!(".termimon{}", std::process::id()));
    let temporary = file.with_file_name(name);
    fs::write(&temporary, text)?;
    if let Ok(metadata) = fs::metadata(&file) {
        fs::set_permissions(&temporary, metadata.permissions())?;
    }
    Ok(fs::rename(&temporary, &file)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_the_block_restores_the_file() {
        for shell in [Shell::Bash, Shell::Zsh, Shell::Fish] {
            let block = shell.block("/a b/it's");
            for (before, after) in [("", ""), ("a=1\n", ""), ("a=1\n\n", "b=2\n")] {
                let text = format!("{before}{block}{after}");
                assert_eq!(without_block(&text), Some(format!("{before}{after}")));
            }
        }
    }

    #[test]
    fn leaves_a_damaged_block_alone() {
        assert_eq!(without_block(&format!("a\n{BEGIN}\nb\n")), None);
        assert_eq!(
            without_block(&format!("a\n{END}\n"))
                .unwrap()
                .lines()
                .count(),
            2
        );
    }

    #[test]
    #[cfg(unix)]
    fn keeps_links_and_permissions() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = std::env::temp_dir().join(format!("termimon-startup-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (real, link) = (dir.join("real"), dir.join("link"));
        fs::write(&real, "old").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&real, &link).unwrap();
        replace(&link, "new").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "new");
        let mode = fs::metadata(&real).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(&dir).unwrap();
    }
}
