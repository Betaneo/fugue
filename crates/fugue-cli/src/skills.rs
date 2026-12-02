use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub const GUIDE: &str = include_str!("../assets/skill.md");

const BEGIN: &str = "<!-- fugue:begin -->";
const END: &str = "<!-- fugue:end -->";
const SKILL_DESCRIPTION: &str = "Talk to other AI agents and terminals on the Fugue canvas: list who you can reach, \
ask a connected agent and wait for its answer, read a terminal's screen, and, as conductor, recruit teammates, \
give them roles and wire them together. Use when the user asks to delegate, coordinate, ask, tell or check \
another agent, or to assemble a team, and FUGUE_SOCKET is set.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Agent {
    Claude,
    Codex,
    Gemini,
    Opencode,
}

pub const ALL_AGENTS: &[Agent] = &[Agent::Claude, Agent::Codex, Agent::Gemini, Agent::Opencode];

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Written(PathBuf),
    Removed(PathBuf),
    Skipped { agent: Agent, reason: String },
}

pub struct Locations {
    home: PathBuf,
    claude_dir: PathBuf,
}

impl Locations {
    pub fn from_env() -> Result<Self> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .context("HOME is not set")?;
        let claude_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".claude"));
        Ok(Self { home, claude_dir })
    }

    #[cfg(test)]
    pub fn under(home: &std::path::Path) -> Self {
        Self {
            home: home.to_path_buf(),
            claude_dir: home.join(".claude"),
        }
    }

    fn config_dir(&self, agent: Agent) -> PathBuf {
        match agent {
            Agent::Claude => self.claude_dir.clone(),
            Agent::Codex => self.home.join(".codex"),
            Agent::Gemini => self.home.join(".gemini"),
            Agent::Opencode => self.home.join(".config/opencode"),
        }
    }

    fn target(&self, agent: Agent) -> PathBuf {
        let dir = self.config_dir(agent);
        match agent {
            Agent::Claude => dir.join("skills/fugue/SKILL.md"),
            Agent::Codex | Agent::Opencode => dir.join("AGENTS.md"),
            Agent::Gemini => dir.join("GEMINI.md"),
        }
    }
}

pub fn claude_skill() -> String {
    format!("---\nname: fugue\ndescription: {SKILL_DESCRIPTION}\n---\n\n{GUIDE}")
}

pub fn upsert_block(existing: &str, body: &str) -> String {
    let block = format!("{BEGIN}\n{}\n{END}\n", body.trim_end());
    match block_range(existing) {
        Some((start, end)) => format!("{}{block}{}", &existing[..start], &existing[end..]),
        None if existing.trim().is_empty() => block,
        None => format!("{}\n\n{block}", existing.trim_end()),
    }
}

pub fn remove_block(existing: &str) -> Option<String> {
    let (start, end) = block_range(existing)?;
    let before = existing[..start].trim_end();
    let after = existing[end..].trim_start();
    Some(match (before.is_empty(), after.is_empty()) {
        (true, true) => String::new(),
        (true, false) => after.to_owned(),
        (false, true) => format!("{before}\n"),
        (false, false) => format!("{before}\n\n{after}"),
    })
}

fn block_range(text: &str) -> Option<(usize, usize)> {
    let start = text.find(BEGIN)?;
    let end_marker = start + text[start..].find(END)?;
    let mut end = end_marker + END.len();
    if text[end..].starts_with('\n') {
        end += 1;
    }
    Some((start, end))
}

pub fn install(
    locations: &Locations,
    agents: &[Agent],
    only_present: bool,
) -> Result<Vec<Outcome>> {
    let mut outcomes = Vec::new();
    let mut writes = Vec::new();
    for &agent in agents {
        let dir = locations.config_dir(agent);
        if only_present && !dir.is_dir() {
            outcomes.push(Outcome::Skipped {
                agent,
                reason: format!("{} does not exist", dir.display()),
            });
            continue;
        }
        let path = locations.target(agent);
        let content = match agent {
            Agent::Claude => claude_skill(),
            _ => upsert_block(&read_if_present(&path)?, GUIDE),
        };
        writes.push((path, content));
    }
    for (path, content) in writes {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        write_atomically(&path, &content)?;
        outcomes.push(Outcome::Written(path));
    }
    Ok(outcomes)
}

// only a missing file counts as empty; one that cannot be read (not utf-8, say) holds the user's text
fn read_if_present(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        read => read.with_context(|| {
            format!(
                "cannot read {}; nothing was changed (fix or move the file, then retry)",
                path.display()
            )
        }),
    }
}

// written next to the real file and renamed over it, so a crash never leaves it half written and a symlink to it survives
fn write_atomically(path: &Path, content: &str) -> Result<()> {
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut tmp = path.clone().into_os_string();
    tmp.push(".fugue-tmp");
    let tmp = PathBuf::from(tmp);
    let mode = fs::metadata(&path).map(|m| m.permissions()).ok();
    let written = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(content.as_bytes())?;
        if let Some(mode) = mode {
            file.set_permissions(mode)?;
        }
        file.sync_all()?;
        fs::rename(&tmp, &path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written.with_context(|| format!("writing {}", path.display()))
}

pub fn uninstall(locations: &Locations, agents: &[Agent]) -> Result<Vec<Outcome>> {
    let mut outcomes = Vec::new();
    for &agent in agents {
        let path = locations.target(agent);
        if !path.exists() {
            continue;
        }
        if agent == Agent::Claude {
            let dir = path.parent().expect("skill files live in a directory");
            fs::remove_dir_all(dir).with_context(|| format!("removing {}", dir.display()))?;
            outcomes.push(Outcome::Removed(path));
            continue;
        }
        let existing =
            fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        let Some(rest) = remove_block(&existing) else {
            continue;
        };
        if rest.trim().is_empty() {
            fs::remove_file(&path)?;
        } else {
            write_atomically(&path, &rest)?;
        }
        outcomes.push(Outcome::Removed(path));
    }
    Ok(outcomes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_is_added_once_and_replaced_in_place() {
        let mine = "# my rules\n\nbe kind\n";
        let first = upsert_block(mine, "guide v1");
        assert!(first.starts_with("# my rules\n\nbe kind\n\n<!-- fugue:begin -->\nguide v1\n"));
        let second = upsert_block(&first, "guide v2");
        assert_eq!(second.matches(BEGIN).count(), 1);
        assert!(second.contains("guide v2") && !second.contains("guide v1"));
        assert!(second.starts_with("# my rules"));
    }

    #[test]
    fn content_after_the_block_survives_updates() {
        let text = format!("top\n\n{BEGIN}\nold\n{END}\nbottom\n");
        assert_eq!(
            upsert_block(&text, "new"),
            format!("top\n\n{BEGIN}\nnew\n{END}\nbottom\n")
        );
    }

    #[test]
    fn removing_the_block_leaves_the_rest() {
        let text = upsert_block("# mine\n", "guide");
        assert_eq!(remove_block(&text).unwrap(), "# mine\n");
        assert_eq!(remove_block(&upsert_block("", "guide")).unwrap(), "");
        assert_eq!(remove_block("no block here"), None);
    }

    #[test]
    fn the_claude_skill_has_frontmatter() {
        let skill = claude_skill();
        assert!(skill.starts_with("---\nname: fugue\ndescription: "));
        assert!(skill.contains("fugue ask NAME"));
    }

    #[test]
    fn install_writes_only_for_agents_that_are_present() {
        let home = tempfile::tempdir().unwrap();
        fs::create_dir_all(home.path().join(".claude")).unwrap();
        fs::create_dir_all(home.path().join(".codex")).unwrap();
        fs::write(home.path().join(".codex/AGENTS.md"), "# personal\n").unwrap();
        let locations = Locations::under(home.path());

        let outcomes = install(&locations, ALL_AGENTS, true).unwrap();
        let written: Vec<_> = outcomes
            .iter()
            .filter_map(|o| match o {
                Outcome::Written(p) => Some(p.strip_prefix(home.path()).unwrap().to_path_buf()),
                _ => None,
            })
            .collect();
        assert_eq!(
            written,
            [
                PathBuf::from(".claude/skills/fugue/SKILL.md"),
                PathBuf::from(".codex/AGENTS.md")
            ]
        );
        let codex = fs::read_to_string(home.path().join(".codex/AGENTS.md")).unwrap();
        assert!(codex.starts_with("# personal") && codex.contains(BEGIN));

        install(&locations, ALL_AGENTS, true).unwrap();
        let again = fs::read_to_string(home.path().join(".codex/AGENTS.md")).unwrap();
        assert_eq!(again, codex, "installing twice changes nothing");

        uninstall(&locations, ALL_AGENTS).unwrap();
        assert_eq!(
            fs::read_to_string(home.path().join(".codex/AGENTS.md")).unwrap(),
            "# personal\n"
        );
        assert!(!home.path().join(".claude/skills/fugue").exists());
    }

    #[test]
    fn an_unreadable_file_aborts_the_install_and_changes_nothing() {
        let home = tempfile::tempdir().unwrap();
        fs::create_dir_all(home.path().join(".claude")).unwrap();
        fs::create_dir_all(home.path().join(".codex")).unwrap();
        let latin1 = b"# My rules\nAlways answer in Portugu\xeas.\n";
        let agents_md = home.path().join(".codex/AGENTS.md");
        fs::write(&agents_md, latin1).unwrap();

        let err = install(&Locations::under(home.path()), ALL_AGENTS, true).unwrap_err();
        assert!(
            format!("{err:#}").contains(&*agents_md.to_string_lossy()),
            "{err:#}"
        );
        assert_eq!(fs::read(&agents_md).unwrap(), latin1);
        assert!(!home.path().join(".claude/skills").exists());
    }

    #[test]
    fn updates_keep_the_file_mode_and_the_symlink_to_it() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        fs::create_dir_all(home.path().join("dotfiles")).unwrap();
        fs::create_dir_all(home.path().join(".codex")).unwrap();
        let real = home.path().join("dotfiles/AGENTS.md");
        fs::write(&real, "# mine\n").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
        let link = home.path().join(".codex/AGENTS.md");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        install(&Locations::under(home.path()), &[Agent::Codex], false).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(fs::read_to_string(&real).unwrap().contains(BEGIN));
        assert_eq!(
            fs::metadata(&real).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
}
