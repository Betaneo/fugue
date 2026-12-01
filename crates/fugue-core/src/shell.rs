use std::path::{Path, PathBuf};

const FALLBACK_SHELL: &str = "/bin/sh";
const POSIX_SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "mksh", "ash"];

pub fn user_shell() -> PathBuf {
    std::env::var_os("SHELL")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|s| is_posix_shell(s))
        .unwrap_or_else(|| PathBuf::from(FALLBACK_SHELL))
}

fn is_posix_shell(shell: &Path) -> bool {
    shell
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| POSIX_SHELLS.contains(&n))
}

pub fn quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:,+@%".contains(c))
    {
        return arg.to_owned();
    }
    format!("'{}'", arg.replace('\'', r"'\''"))
}

// the program runs as a job of an interactive login shell, so the user's PATH is loaded and a shell remains when it exits
pub fn wrap_in_shell(shell: &Path, program: &[String]) -> Vec<String> {
    let shell_str = shell.to_string_lossy().into_owned();
    let mut argv = vec![shell_str.clone(), "-l".into(), "-i".into()];
    if program.is_empty() {
        return argv;
    }
    let command: Vec<String> = program.iter().map(|a| quote(a)).collect();
    argv.push("-c".into());
    argv.push(format!(
        "{}\nexec {} -l -i",
        command.join(" "),
        quote(&shell_str)
    ));
    argv
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_words_are_left_alone() {
        assert_eq!(quote("claude"), "claude");
        assert_eq!(quote("--model=sonnet"), "--model=sonnet");
        assert_eq!(quote("/usr/bin/x"), "/usr/bin/x");
    }

    #[test]
    fn everything_else_is_single_quoted() {
        assert_eq!(quote(""), "''");
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("echo $HOME; rm -rf /"), "'echo $HOME; rm -rf /'");
        assert_eq!(quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn programs_run_inside_a_login_shell_that_stays() {
        let argv = wrap_in_shell(Path::new("/bin/bash"), &["claude".into(), "say hi".into()]);
        assert_eq!(argv[..4], ["/bin/bash", "-l", "-i", "-c"]);
        assert_eq!(argv[4], "claude 'say hi'\nexec /bin/bash -l -i");
    }

    #[test]
    fn no_program_means_just_the_shell() {
        assert_eq!(
            wrap_in_shell(Path::new("/bin/zsh"), &[]),
            ["/bin/zsh", "-l", "-i"]
        );
    }

    #[test]
    fn quoting_survives_a_real_shell() {
        let tricky = ["a b", "it's", "$HOME", "\"q\"", "*", ""];
        let script = tricky
            .iter()
            .map(|a| quote(a))
            .collect::<Vec<_>>()
            .join(" ");
        let out = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("printf '%s\\n' {script}")])
            .output()
            .unwrap();
        let printed: Vec<&str> = std::str::from_utf8(&out.stdout).unwrap().lines().collect();
        assert_eq!(printed, tricky);
    }
}
