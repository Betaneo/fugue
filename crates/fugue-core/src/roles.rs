use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use fugue_protocol::{ENV_ROLE, ENV_ROLE_FILE};
use serde::{Deserialize, Serialize};

const ROLE_FILE: &str = "role.json";
const PROMPT_FILE: &str = "role.md";
const INSTRUCTION_FILES: &[&str] = &["AGENTS.md", "CLAUDE.md", "GEMINI.md"];
const FLAG_PROVIDERS: &[&str] = &["claude"];
const APPEND_PROMPT_FLAG: &str = "--append-system-prompt-file";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Role {
    pub id: String,
    pub name: String,
    pub prompt: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Launch {
    pub program: Vec<String>,
    pub workdir: PathBuf,
    pub env: Vec<(String, String)>,
}

pub struct RoleBook {
    roles_dir: PathBuf,
    runs_dir: PathBuf,
}

impl RoleBook {
    pub fn open(data_dir: &Path) -> Result<Self> {
        let book = Self {
            roles_dir: data_dir.join("roles"),
            runs_dir: data_dir.join("role-runs"),
        };
        fs::create_dir_all(&book.roles_dir)
            .with_context(|| format!("creating {}", book.roles_dir.display()))?;
        fs::create_dir_all(&book.runs_dir)
            .with_context(|| format!("creating {}", book.runs_dir.display()))?;
        Ok(book)
    }

    pub fn list(&self) -> Result<Vec<Role>> {
        let mut roles = Vec::new();
        for entry in fs::read_dir(&self.roles_dir)? {
            let path = entry?.path().join(ROLE_FILE);
            if !path.is_file() {
                continue;
            }
            match fs::read_to_string(&path).map(|raw| serde_json::from_str::<Role>(&raw)) {
                Ok(Ok(role)) => roles.push(role),
                _ => tracing::warn!(path = %path.display(), "skipping unreadable role"),
            }
        }
        roles.sort_by_key(|r| r.name.to_lowercase());
        Ok(roles)
    }

    pub fn find(&self, name: &str) -> Result<Role> {
        self.list()?
            .into_iter()
            .find(|r| r.name.eq_ignore_ascii_case(name.trim()))
            .with_context(|| format!("no role named `{}`", name.trim()))
    }

    pub fn create(&self, name: &str, prompt: &str) -> Result<Role> {
        let name = name.trim();
        if name.is_empty() {
            bail!("a role needs a name");
        }
        if prompt.trim().is_empty() {
            bail!("a role needs a prompt");
        }
        if self.find(name).is_ok() {
            bail!("a role named `{name}` already exists");
        }
        let role = Role {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.to_owned(),
            prompt: prompt.to_owned(),
        };
        self.save(&role)?;
        Ok(role)
    }

    pub fn write(&self, name: &str, prompt: &str) -> Result<Role> {
        if prompt.trim().is_empty() {
            bail!("a role needs a prompt");
        }
        let mut role = self.find(name)?;
        role.prompt = prompt.to_owned();
        self.save(&role)?;
        Ok(role)
    }

    pub fn edit(&self, name: &str, old: &str, new: &str) -> Result<Role> {
        let mut role = self.find(name)?;
        role.prompt = replace_once(&role.prompt, old, new)?;
        self.save(&role)?;
        Ok(role)
    }

    pub fn delete(&self, name: &str) -> Result<Role> {
        let role = self.find(name)?;
        fs::remove_dir_all(self.roles_dir.join(&role.id))
            .with_context(|| format!("removing role `{}`", role.name))?;
        Ok(role)
    }

    fn save(&self, role: &Role) -> Result<()> {
        let dir = self.roles_dir.join(&role.id);
        fs::create_dir_all(&dir)?;
        let tmp = dir.join(format!("{ROLE_FILE}.tmp"));
        fs::write(&tmp, serde_json::to_vec_pretty(role)?)?;
        fs::rename(&tmp, dir.join(ROLE_FILE))?;
        Ok(())
    }

    pub fn prepare_launch(
        &self,
        role: &Role,
        terminal_id: &str,
        command: &[String],
        project_dir: &Path,
    ) -> Result<Launch> {
        let run_dir = self.runs_dir.join(terminal_id);
        self.clear_run(terminal_id);
        fs::create_dir_all(&run_dir)?;

        let prompt_file = run_dir.join(PROMPT_FILE);
        fs::write(&prompt_file, render_prompt(role))?;
        let env = vec![
            (ENV_ROLE.to_owned(), role.name.clone()),
            (
                ENV_ROLE_FILE.to_owned(),
                prompt_file.to_string_lossy().into_owned(),
            ),
        ];

        let Some(program) = command.first() else {
            return Ok(Launch {
                program: Vec::new(),
                workdir: project_dir.to_path_buf(),
                env,
            });
        };

        if accepts_prompt_flag(program) {
            let mut program_args = command.to_vec();
            program_args.push(APPEND_PROMPT_FLAG.to_owned());
            program_args.push(prompt_file.to_string_lossy().into_owned());
            return Ok(Launch {
                program: program_args,
                workdir: project_dir.to_path_buf(),
                env,
            });
        }

        let instructions = render_instructions(role, project_dir);
        for file in INSTRUCTION_FILES {
            fs::write(run_dir.join(file), &instructions)?;
        }
        Ok(Launch {
            program: command.to_vec(),
            workdir: run_dir,
            env,
        })
    }

    pub fn clear_run(&self, terminal_id: &str) {
        let dir = self.runs_dir.join(terminal_id);
        if dir.exists()
            && let Err(e) = fs::remove_dir_all(&dir)
        {
            tracing::warn!(error = %e, dir = %dir.display(), "could not remove role run directory");
        }
    }
}

fn accepts_prompt_flag(program: &str) -> bool {
    let name = Path::new(program)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(program);
    FLAG_PROVIDERS.contains(&name)
}

fn render_prompt(role: &Role) -> String {
    format!("# Your role: {}\n\n{}\n", role.name, role.prompt.trim_end())
}

fn render_instructions(role: &Role, project_dir: &Path) -> String {
    format!(
        "{}\n---\n\nThis folder only holds your role. The project you work on is \
         `{}`: change to it before you start, and keep your work there.\n",
        render_prompt(role),
        project_dir.display()
    )
}

pub fn replace_once(text: &str, old: &str, new: &str) -> Result<String> {
    if old.is_empty() {
        bail!("the text to replace is empty");
    }
    match text.matches(old).count() {
        0 => bail!("text not found"),
        1 => Ok(text.replacen(old, new, 1)),
        n => {
            let lines: Vec<String> = text
                .lines()
                .enumerate()
                .filter(|(_, line)| line.contains(old))
                .map(|(i, _)| (i + 1).to_string())
                .collect();
            bail!(
                "text found {n} times (lines {}); include more context",
                lines.join(", ")
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> (tempfile::TempDir, RoleBook) {
        let dir = tempfile::tempdir().unwrap();
        let book = RoleBook::open(dir.path()).unwrap();
        (dir, book)
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn roles_are_created_found_and_listed_by_name() {
        let (_dir, book) = book();
        book.create("Reviewer", "review diffs").unwrap();
        book.create("archivist", "keep notes").unwrap();
        assert_eq!(book.find("reviewer").unwrap().prompt, "review diffs");
        let names: Vec<_> = book.list().unwrap().into_iter().map(|r| r.name).collect();
        assert_eq!(names, ["archivist", "Reviewer"]);
    }

    #[test]
    fn duplicate_and_empty_roles_are_refused() {
        let (_dir, book) = book();
        book.create("Reviewer", "x").unwrap();
        assert!(
            book.create("reviewer", "y")
                .unwrap_err()
                .to_string()
                .contains("already exists")
        );
        assert!(book.create("  ", "y").is_err());
        assert!(book.create("Other", " ").is_err());
    }

    #[test]
    fn edits_must_match_exactly_once() {
        assert_eq!(replace_once("a b c", "b", "B").unwrap(), "a B c");
        assert_eq!(
            replace_once("abc", "x", "y").unwrap_err().to_string(),
            "text not found"
        );
        let twice = replace_once("go\nstop\ngo", "go", "run")
            .unwrap_err()
            .to_string();
        assert!(
            twice.contains("2 times") && twice.contains("lines 1, 3"),
            "{twice}"
        );
    }

    #[test]
    fn write_and_delete_change_the_stored_role() {
        let (_dir, book) = book();
        book.create("Reviewer", "old").unwrap();
        book.write("reviewer", "new").unwrap();
        assert_eq!(book.find("Reviewer").unwrap().prompt, "new");
        book.delete("Reviewer").unwrap();
        assert!(book.find("Reviewer").is_err());
        assert!(book.list().unwrap().is_empty());
    }

    #[test]
    fn claude_gets_the_role_by_flag_and_stays_in_the_project() {
        let (_dir, book) = book();
        let role = book.create("Reviewer", "review diffs").unwrap();
        let project = Path::new("/work/project");
        let launch = book
            .prepare_launch(
                &role,
                "t1",
                &strings(&["/usr/bin/claude", "--model", "sonnet"]),
                project,
            )
            .unwrap();
        assert_eq!(launch.workdir, project);
        assert_eq!(
            &launch.program[..3],
            &strings(&["/usr/bin/claude", "--model", "sonnet"])[..]
        );
        assert_eq!(launch.program[3], APPEND_PROMPT_FLAG);
        let prompt = fs::read_to_string(&launch.program[4]).unwrap();
        assert!(prompt.contains("Your role: Reviewer") && prompt.contains("review diffs"));
        assert!(
            launch
                .env
                .contains(&(ENV_ROLE.to_owned(), "Reviewer".to_owned()))
        );
    }

    #[test]
    fn other_agents_start_in_a_run_directory_that_points_back_to_the_project() {
        let (_dir, book) = book();
        let role = book.create("Reviewer", "review diffs").unwrap();
        let launch = book
            .prepare_launch(
                &role,
                "t2",
                &strings(&["codex"]),
                Path::new("/work/project"),
            )
            .unwrap();
        assert_eq!(launch.program, strings(&["codex"]));
        for file in INSTRUCTION_FILES {
            let text = fs::read_to_string(launch.workdir.join(file)).unwrap();
            assert!(
                text.contains("review diffs") && text.contains("`/work/project`"),
                "{file}: {text}"
            );
        }
    }

    #[test]
    fn shells_only_get_the_environment() {
        let (_dir, book) = book();
        let role = book.create("Reviewer", "review diffs").unwrap();
        let launch = book
            .prepare_launch(&role, "t3", &[], Path::new("/work/project"))
            .unwrap();
        assert!(launch.program.is_empty());
        assert_eq!(launch.workdir, Path::new("/work/project"));
        assert_eq!(launch.env.len(), 2);
    }

    #[test]
    fn clearing_a_run_removes_its_files() {
        let (_dir, book) = book();
        let role = book.create("Reviewer", "review diffs").unwrap();
        let launch = book
            .prepare_launch(&role, "t4", &strings(&["codex"]), Path::new("/p"))
            .unwrap();
        assert!(launch.workdir.exists());
        book.clear_run("t4");
        assert!(!launch.workdir.exists());
    }
}
