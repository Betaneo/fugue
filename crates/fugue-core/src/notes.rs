use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, fchown};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use fugue_protocol::{NoteInfo, StackInfo};
use serde::{Deserialize, Serialize};

use crate::roles::replace_once;
use crate::slug::{first_line_slug, slugify};

const DEFAULT_COLOR: &str = "yellow";
pub const COLORS: &[&str] = &["yellow", "green", "blue", "pink", "purple", "gray"];
const IMPORTABLE_EXTENSIONS: &[&str] = &["md", "txt"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteMeta {
    pub id: String,
    pub name: String,
    pub fixed_name: bool,
    pub color: String,
    #[serde(default)]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_file: Option<PathBuf>,
    pub updated_at: u64,
    pub updated_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StackMeta {
    pub id: String,
    pub name: String,
}

pub struct NoteBook {
    dir: PathBuf,
    stacks_dir: PathBuf,
    // requests run in parallel; every read-modify-write of notes and stacks holds this
    mutations: Mutex<()>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn check_color(color: &str) -> Result<()> {
    if COLORS.contains(&color) {
        return Ok(());
    }
    bail!("unknown colour `{color}`; use one of {}", COLORS.join(", "))
}

fn check_import_extension(path: &Path) -> Result<()> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some(e) if IMPORTABLE_EXTENSIONS.contains(&e) => Ok(()),
        _ => bail!(
            "only {} files can be imported as notes",
            IMPORTABLE_EXTENSIONS
                .iter()
                .map(|e| format!(".{e}"))
                .collect::<Vec<_>>()
                .join(" and ")
        ),
    }
}

fn replace_text(text: &str, old: &str, new: &str, all: bool) -> Result<String> {
    if !all {
        return replace_once(text, old, new);
    }
    if old.is_empty() {
        bail!("the text to replace is empty");
    }
    if !text.contains(old) {
        bail!("text not found");
    }
    Ok(text.replace(old, new))
}

fn write_atomic(path: &Path, content: &[u8]) -> Result<()> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("note");
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", uuid::Uuid::new_v4()));
    let old = fs::metadata(path).ok();
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(old.as_ref().map_or(0o666, |m| m.mode() & 0o777))
        .open(&tmp)
        .with_context(|| format!("writing {}", path.display()))?;
    file.write_all(content)
        .with_context(|| format!("writing {}", path.display()))?;
    if let Some(old) = old {
        // a linked file is the person's: keep its owner where allowed and its exact mode
        let _ = fchown(&file, Some(old.uid()), Some(old.gid()));
        file.set_permissions(old.permissions())
            .with_context(|| format!("writing {}", path.display()))?;
    }
    fs::rename(&tmp, path).with_context(|| format!("updating {}", path.display()))?;
    Ok(())
}

impl NoteBook {
    pub fn open(data_dir: &Path) -> Result<Self> {
        let dir = data_dir.join("notes");
        let stacks_dir = dir.join("stacks");
        fs::create_dir_all(&stacks_dir)
            .with_context(|| format!("creating {}", stacks_dir.display()))?;
        Ok(Self {
            dir,
            stacks_dir,
            mutations: Mutex::new(()),
        })
    }

    fn lock_mutations(&self) -> MutexGuard<'_, ()> {
        self.mutations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn meta_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    fn text_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.md"))
    }

    fn stack_path(&self, id: &str) -> PathBuf {
        self.stacks_dir.join(format!("{id}.json"))
    }

    pub fn list(&self) -> Result<Vec<NoteMeta>> {
        let mut notes = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let path = entry?.path();
            if !path.is_file() || path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            match fs::read_to_string(&path).map(|raw| serde_json::from_str::<NoteMeta>(&raw)) {
                Ok(Ok(meta)) => notes.push(meta),
                _ => tracing::warn!(path = %path.display(), "skipping unreadable note"),
            }
        }
        notes.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(notes)
    }

    pub fn stacks(&self) -> Result<Vec<StackMeta>> {
        let mut stacks = Vec::new();
        for entry in fs::read_dir(&self.stacks_dir)? {
            let path = entry?.path();
            if !path.is_file() || path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            match fs::read_to_string(&path).map(|raw| serde_json::from_str::<StackMeta>(&raw)) {
                Ok(Ok(stack)) => stacks.push(stack),
                _ => tracing::warn!(path = %path.display(), "skipping unreadable stack"),
            }
        }
        stacks.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(stacks)
    }

    pub fn find(&self, name_or_id: &str) -> Result<NoteMeta> {
        self.list()?
            .into_iter()
            .find(|n| n.id == name_or_id || n.name == name_or_id)
            .with_context(|| format!("no note named `{name_or_id}`"))
    }

    fn find_unlocked(&self, name_or_id: &str) -> Result<NoteMeta> {
        let meta = self.find(name_or_id)?;
        if meta.locked {
            bail!("note is locked");
        }
        Ok(meta)
    }

    pub fn find_stack(&self, name_or_id: &str) -> Result<StackMeta> {
        self.stacks()?
            .into_iter()
            .find(|s| s.id == name_or_id || s.name == name_or_id)
            .with_context(|| format!("no stack named `{name_or_id}`"))
    }

    pub fn info(&self, meta: &NoteMeta) -> NoteInfo {
        let stack = meta.stack_id.as_deref().and_then(|id| {
            self.stacks()
                .ok()
                .and_then(|all| all.into_iter().find(|s| s.id == id))
                .map(|s| s.name)
        });
        Self::to_info(meta, stack)
    }

    pub fn infos(&self, notes: &[NoteMeta]) -> Result<Vec<NoteInfo>> {
        let stack_names: HashMap<String, String> =
            self.stacks()?.into_iter().map(|s| (s.id, s.name)).collect();
        Ok(notes
            .iter()
            .map(|m| {
                let stack = m
                    .stack_id
                    .as_deref()
                    .and_then(|id| stack_names.get(id).cloned());
                Self::to_info(m, stack)
            })
            .collect())
    }

    pub fn stack_infos(
        &self,
        allowed_note_ids: Option<&HashSet<String>>,
    ) -> Result<Vec<StackInfo>> {
        let notes = self.list()?;
        let mut by_stack: HashMap<String, Vec<String>> = HashMap::new();
        for note in notes {
            if let Some(allowed) = allowed_note_ids
                && !allowed.contains(&note.id)
            {
                continue;
            }
            if let Some(stack_id) = note.stack_id {
                by_stack.entry(stack_id).or_default().push(note.id);
            }
        }
        let mut out = Vec::new();
        for stack in self.stacks()? {
            let note_ids = by_stack.remove(&stack.id).unwrap_or_default();
            if allowed_note_ids.is_some() && note_ids.is_empty() {
                continue;
            }
            out.push(StackInfo {
                id: stack.id,
                name: stack.name,
                note_ids,
            });
        }
        Ok(out)
    }

    fn to_info(meta: &NoteMeta, stack: Option<String>) -> NoteInfo {
        NoteInfo {
            id: meta.id.clone(),
            name: meta.name.clone(),
            color: meta.color.clone(),
            fixed_name: meta.fixed_name,
            locked: meta.locked,
            stack_id: meta.stack_id.clone(),
            stack,
            linked_file: meta.linked_file.clone(),
            updated_at: meta.updated_at,
            updated_by: meta.updated_by.clone(),
        }
    }

    pub fn content(&self, meta: &NoteMeta) -> Result<String> {
        let path = meta
            .linked_file
            .clone()
            .unwrap_or_else(|| self.text_path(&meta.id));
        fs::read_to_string(&path).with_context(|| format!("reading note `{}`", meta.name))
    }

    fn unique_name(&self, wanted: &str, except: Option<&str>) -> Result<String> {
        let taken: Vec<String> = self
            .list()?
            .into_iter()
            .filter(|n| Some(n.id.as_str()) != except)
            .map(|n| n.name)
            .collect();
        if !taken.iter().any(|n| n == wanted) {
            return Ok(wanted.to_owned());
        }
        Ok((2..)
            .map(|i| format!("{wanted}-{i}"))
            .find(|n| !taken.contains(n))
            .expect("infinite range"))
    }

    fn ensure_stack(&self, name_or_id: &str) -> Result<StackMeta> {
        let wanted = name_or_id.trim();
        if wanted.is_empty() {
            bail!("stack name must not be empty");
        }
        if let Ok(existing) = self.find_stack(wanted) {
            return Ok(existing);
        }
        let stack = StackMeta {
            id: uuid::Uuid::new_v4().to_string(),
            name: wanted.to_owned(),
        };
        write_atomic(
            &self.stack_path(&stack.id),
            &serde_json::to_vec_pretty(&stack)?,
        )?;
        Ok(stack)
    }

    fn prune_empty_stack(&self, stack_id: &str) -> Result<Option<StackMeta>> {
        let has_notes = self
            .list()?
            .iter()
            .any(|n| n.stack_id.as_deref() == Some(stack_id));
        if has_notes {
            return Ok(None);
        }
        let stack = self.find_stack(stack_id).ok();
        let _ = fs::remove_file(self.stack_path(stack_id));
        Ok(stack)
    }

    fn save(&self, meta: &NoteMeta, content: Option<&str>) -> Result<()> {
        if let Some(content) = content {
            let target = meta
                .linked_file
                .clone()
                .unwrap_or_else(|| self.text_path(&meta.id));
            write_atomic(&target, content.as_bytes())?;
        }
        write_atomic(&self.meta_path(&meta.id), &serde_json::to_vec_pretty(meta)?)?;
        Ok(())
    }

    pub fn create(
        &self,
        content: &str,
        name: Option<&str>,
        color: Option<&str>,
        stack: Option<&str>,
        by: Option<&str>,
    ) -> Result<NoteMeta> {
        let _mutating = self.lock_mutations();
        let color = color.unwrap_or(DEFAULT_COLOR);
        check_color(color)?;
        let stack_id = stack
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| self.ensure_stack(s))
            .transpose()?
            .map(|s| s.id);
        let (wanted, fixed_name) = match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(name) => (name.to_owned(), true),
            None => (first_line_slug(content), false),
        };
        let meta = NoteMeta {
            id: uuid::Uuid::new_v4().to_string(),
            name: self.unique_name(&wanted, None)?,
            fixed_name,
            color: color.to_owned(),
            locked: false,
            stack_id,
            linked_file: None,
            updated_at: now(),
            updated_by: by.map(str::to_owned),
        };
        self.save(&meta, Some(content))?;
        Ok(meta)
    }

    pub fn import(
        &self,
        path: &Path,
        copy: bool,
        name: Option<&str>,
        color: Option<&str>,
        stack: Option<&str>,
        by: Option<&str>,
    ) -> Result<NoteMeta> {
        let _mutating = self.lock_mutations();
        if !path.is_file() {
            bail!("`{}` is not a readable file", path.display());
        }
        let abs =
            fs::canonicalize(path).with_context(|| format!("resolving {}", path.display()))?;
        check_import_extension(&abs)?;
        let content =
            fs::read_to_string(&abs).with_context(|| format!("reading {}", abs.display()))?;
        let color = color.unwrap_or(DEFAULT_COLOR);
        check_color(color)?;
        let stack_id = stack
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| self.ensure_stack(s))
            .transpose()?
            .map(|s| s.id);
        let (wanted, fixed_name) = match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(name) => (name.to_owned(), true),
            None => {
                let first = first_line_slug(&content);
                if first == "note"
                    && let Some(stem) = abs.file_stem().and_then(|s| s.to_str())
                {
                    (slugify(stem), false)
                } else {
                    (first, false)
                }
            }
        };
        let meta = NoteMeta {
            id: uuid::Uuid::new_v4().to_string(),
            name: self.unique_name(&wanted, None)?,
            fixed_name,
            color: color.to_owned(),
            locked: false,
            stack_id,
            linked_file: if copy { None } else { Some(abs) },
            updated_at: now(),
            updated_by: by.map(str::to_owned),
        };
        if copy {
            self.save(&meta, Some(&content))?;
        } else {
            self.save(&meta, None)?;
        }
        Ok(meta)
    }

    pub fn write(&self, name: &str, content: &str, by: Option<&str>) -> Result<NoteMeta> {
        let _mutating = self.lock_mutations();
        let meta = self.find_unlocked(name)?;
        self.replace_content(meta, content, by)
    }

    fn replace_content(
        &self,
        mut meta: NoteMeta,
        content: &str,
        by: Option<&str>,
    ) -> Result<NoteMeta> {
        if !meta.fixed_name {
            meta.name = self.unique_name(&first_line_slug(content), Some(&meta.id))?;
        }
        meta.updated_at = now();
        meta.updated_by = by.map(str::to_owned);
        self.save(&meta, Some(content))?;
        Ok(meta)
    }

    pub fn edit(
        &self,
        name: &str,
        old: &str,
        new: &str,
        all: bool,
        by: Option<&str>,
    ) -> Result<NoteMeta> {
        let _mutating = self.lock_mutations();
        let meta = self.find_unlocked(name)?;
        let content = replace_text(&self.content(&meta)?, old, new, all)?;
        self.replace_content(meta, &content, by)
    }

    pub fn style(
        &self,
        name: &str,
        rename: Option<&str>,
        color: Option<&str>,
        locked: Option<bool>,
    ) -> Result<NoteMeta> {
        let _mutating = self.lock_mutations();
        let mut meta = self.find(name)?;
        if let Some(color) = color {
            check_color(color)?;
            meta.color = color.to_owned();
        }
        if let Some(rename) = rename.map(str::trim).filter(|n| !n.is_empty()) {
            if meta.locked && locked != Some(false) {
                bail!("note is locked");
            }
            meta.name = self.unique_name(rename, Some(&meta.id))?;
            meta.fixed_name = true;
        }
        if let Some(locked) = locked {
            meta.locked = locked;
        }
        self.save(&meta, None)?;
        Ok(meta)
    }

    pub fn stack(
        &self,
        name: &str,
        stack: Option<&str>,
    ) -> Result<(NoteMeta, StackMeta, Option<StackMeta>)> {
        let _mutating = self.lock_mutations();
        let mut meta = self.find_unlocked(name)?;
        let stack_name = stack
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&meta.name);
        let target = self.ensure_stack(stack_name)?;
        let prev_stack = meta.stack_id.replace(target.id.clone());
        self.save(&meta, None)?;
        let removed = match prev_stack {
            Some(prev) if prev != target.id => self.prune_empty_stack(&prev)?,
            _ => None,
        };
        Ok((meta, target, removed))
    }

    pub fn unstack(&self, name: &str) -> Result<(NoteMeta, Option<StackMeta>)> {
        let _mutating = self.lock_mutations();
        let mut meta = self.find_unlocked(name)?;
        let Some(prev) = meta.stack_id.take() else {
            bail!("note `{}` is not in a stack", meta.name);
        };
        self.save(&meta, None)?;
        let removed = self.prune_empty_stack(&prev)?;
        Ok((meta, removed))
    }

    pub fn delete(&self, name: &str) -> Result<(NoteMeta, Option<StackMeta>)> {
        let _mutating = self.lock_mutations();
        let meta = self.find_unlocked(name)?;
        if meta.linked_file.is_none() {
            let _ = fs::remove_file(self.text_path(&meta.id));
        }
        fs::remove_file(self.meta_path(&meta.id))?;
        let removed_stack = match meta.stack_id.as_deref() {
            Some(id) => self.prune_empty_stack(id)?,
            None => None,
        };
        Ok((meta, removed_stack))
    }

    pub fn delete_stack(&self, stack_name: &str) -> Result<(StackMeta, Vec<NoteMeta>)> {
        let _mutating = self.lock_mutations();
        let stack = self.find_stack(stack_name)?;
        let members: Vec<NoteMeta> = self
            .list()?
            .into_iter()
            .filter(|n| n.stack_id.as_deref() == Some(stack.id.as_str()))
            .collect();
        if let Some(locked) = members.iter().find(|n| n.locked) {
            bail!(
                "note is locked: `{}`; unlock it before deleting the stack",
                locked.name
            );
        }
        for note in &members {
            if note.linked_file.is_none() {
                let _ = fs::remove_file(self.text_path(&note.id));
            }
            let _ = fs::remove_file(self.meta_path(&note.id));
        }
        let _ = fs::remove_file(self.stack_path(&stack.id));
        Ok((stack, members))
    }
}

pub fn number_lines(content: &str, offset: Option<usize>, limit: Option<usize>) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let total = lines.len();
    let start = offset.unwrap_or(1).max(1);
    let end = limit.map_or(total, |l| (start - 1 + l).min(total));
    if start > total || start > end {
        return format!("[{total} lines total]");
    }
    let header = if start == 1 && end == total {
        format!("[{total} lines total]")
    } else {
        format!("[lines {start}-{end} of {total}]")
    };
    let body: Vec<String> = (start..=end)
        .map(|n| format!("{n}\t{}", lines[n - 1]))
        .collect();
    format!("{header}\n{}", body.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> (tempfile::TempDir, NoteBook) {
        let dir = tempfile::tempdir().unwrap();
        let book = NoteBook::open(dir.path()).unwrap();
        (dir, book)
    }

    #[test]
    fn unnamed_notes_follow_their_first_line() {
        let (_d, book) = book();
        let note = book
            .create("# Plano do Sprint\nfazer x", None, None, None, None)
            .unwrap();
        assert_eq!(note.name, "plano-do-sprint");
        let renamed = book
            .write("plano-do-sprint", "Revisão final\n", Some("Bach"))
            .unwrap();
        assert_eq!(renamed.name, "revisao-final");
        assert_eq!(renamed.updated_by.as_deref(), Some("Bach"));
        assert!(book.find("plano-do-sprint").is_err());
    }

    #[test]
    fn named_notes_keep_their_name() {
        let (_d, book) = book();
        book.create("first", Some("brief"), Some("green"), None, None)
            .unwrap();
        let after = book.write("brief", "something else", None).unwrap();
        assert_eq!(after.name, "brief");
        assert_eq!(after.color, "green");
    }

    #[test]
    fn names_are_unique() {
        let (_d, book) = book();
        assert_eq!(
            book.create("todo", None, None, None, None).unwrap().name,
            "todo"
        );
        assert_eq!(
            book.create("todo", None, None, None, None).unwrap().name,
            "todo-2"
        );
        assert_eq!(
            book.create("x", Some("todo"), None, None, None)
                .unwrap()
                .name,
            "todo-3"
        );
    }

    #[test]
    fn concurrent_edits_and_creates_are_all_kept() {
        let (_d, book) = book();
        let items: Vec<String> = (0..16).map(|i| format!("- [ ] item{i:02}")).collect();
        book.create(&items.join("\n"), Some("list"), None, None, None)
            .unwrap();
        std::thread::scope(|s| {
            for i in 0..16 {
                let book = &book;
                s.spawn(move || {
                    let (old, new) = (format!("- [ ] item{i:02}"), format!("- [x] item{i:02}"));
                    book.edit("list", &old, &new, false, None).unwrap();
                    book.create("same", Some("todo"), None, Some("sprint"), None)
                        .unwrap();
                });
            }
        });
        let text = book.content(&book.find("list").unwrap()).unwrap();
        assert_eq!(text.matches("[x]").count(), 16, "lost ticks:\n{text}");
        let names: HashSet<String> = book.list().unwrap().into_iter().map(|n| n.name).collect();
        assert_eq!(names.len(), 17, "duplicate names: {names:?}");
        assert_eq!(book.stacks().unwrap().len(), 1);
    }

    #[test]
    fn edits_replace_text_found_exactly_once_unless_all_is_set() {
        let (_d, book) = book();
        book.create("a\nb\na", Some("n"), None, None, None).unwrap();
        assert!(
            book.edit("n", "a", "z", false, None)
                .unwrap_err()
                .to_string()
                .contains("2 times")
        );
        book.edit("n", "b", "B", false, None).unwrap();
        assert_eq!(book.content(&book.find("n").unwrap()).unwrap(), "a\nB\na");

        book.edit("n", "a", "z", true, None).unwrap();
        assert_eq!(book.content(&book.find("n").unwrap()).unwrap(), "z\nB\nz");
    }

    #[test]
    fn locked_notes_cannot_be_written_or_edited() {
        let (_d, book) = book();
        book.create("keep me", Some("spec"), None, None, None)
            .unwrap();
        book.style("spec", None, None, Some(true)).unwrap();
        assert_eq!(
            book.write("spec", "nope", None).unwrap_err().to_string(),
            "note is locked"
        );
        assert_eq!(
            book.edit("spec", "keep", "drop", false, None)
                .unwrap_err()
                .to_string(),
            "note is locked"
        );
        book.style("spec", None, None, Some(false)).unwrap();
        book.write("spec", "updated", None).unwrap();
        assert_eq!(
            book.content(&book.find("spec").unwrap()).unwrap(),
            "updated"
        );
    }

    #[test]
    fn locked_notes_cannot_be_renamed_moved_or_deleted() {
        let (_d, book) = book();
        book.create("keep me", Some("spec"), None, Some("sprint"), None)
            .unwrap();
        book.create("other", Some("other"), None, Some("sprint"), None)
            .unwrap();
        book.style("spec", None, None, Some(true)).unwrap();
        let refusals = [
            book.style("spec", Some("renamed"), None, None).map(drop),
            book.stack("spec", Some("junk")).map(drop),
            book.unstack("spec").map(drop),
            book.delete("spec").map(drop),
        ];
        for refusal in refusals {
            assert_eq!(refusal.unwrap_err().to_string(), "note is locked");
        }
        let whole_stack = book.delete_stack("sprint").unwrap_err().to_string();
        assert!(
            whole_stack.starts_with("note is locked: `spec`"),
            "{whole_stack}"
        );
        assert_eq!(book.list().unwrap().len(), 2);
        assert_eq!(book.stacks().unwrap().len(), 1);

        book.style("spec", None, Some("blue"), None).unwrap();
        let unlocked = book
            .style("spec", Some("renamed"), None, Some(false))
            .unwrap();
        assert_eq!(unlocked.name, "renamed");
    }

    #[test]
    fn importing_links_or_copies_and_deleting_linked_keeps_the_file() {
        let (dir, book) = book();
        let md = dir.path().join("brief.md");
        fs::write(&md, "# Brief\nline 1\n").unwrap();

        let linked = book.import(&md, false, None, None, None, None).unwrap();
        assert_eq!(linked.name, "brief");
        assert!(linked.linked_file.is_some());
        book.edit("brief", "line 1", "line one", false, Some("Bach"))
            .unwrap();
        assert_eq!(fs::read_to_string(&md).unwrap(), "# Brief\nline one\n");

        let copied = book
            .import(&md, true, Some("brief-copy"), None, None, None)
            .unwrap();
        assert!(copied.linked_file.is_none());
        book.write("brief-copy", "diverged", None).unwrap();
        assert_eq!(fs::read_to_string(&md).unwrap(), "# Brief\nline one\n");

        book.delete("brief").unwrap();
        assert!(
            md.exists(),
            "deleting a linked note must not touch the file"
        );

        let bin = dir.path().join("data.bin");
        fs::write(&bin, "abc").unwrap();
        assert!(book.import(&bin, false, None, None, None, None).is_err());
    }

    #[test]
    fn linked_files_keep_their_mode_and_are_judged_by_their_target() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let (dir, book) = book();
        let file = dir.path().join("private.md");
        fs::write(&file, "# Private\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        book.import(&file, false, None, None, None, None).unwrap();
        book.write("private", "# Private\nmore\n", None).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "# Private\nmore\n");
        let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "mode is now {mode:o}");

        let (secret, disguised) = (dir.path().join("secret.conf"), dir.path().join("x.md"));
        fs::write(&secret, "token").unwrap();
        symlink(&secret, &disguised).unwrap();
        let refused = book.import(&disguised, false, None, None, None, None);
        assert!(refused.is_err(), "a .md symlink to another file was linked");

        let alias = dir.path().join("alias.md");
        symlink(&file, &alias).unwrap();
        let linked = book.import(&alias, false, Some("alias"), None, None, None);
        let resolved = fs::canonicalize(&file).unwrap();
        assert_eq!(linked.unwrap().linked_file, Some(resolved));
    }

    #[test]
    fn stacks_group_notes_and_clean_up_when_emptied() {
        let (_d, book) = book();
        book.create("one", Some("a"), None, None, None).unwrap();
        book.create("two", Some("b"), None, Some("sprint"), None)
            .unwrap();
        let (a, stack, removed) = book.stack("a", Some("sprint")).unwrap();
        assert_eq!(stack.name, "sprint");
        assert_eq!(a.stack_id.as_deref(), Some(stack.id.as_str()));
        assert!(removed.is_none());

        let infos = book.stack_infos(None).unwrap();
        assert_eq!(infos.len(), 1);
        assert_eq!(infos[0].note_ids.len(), 2);

        let (_a, removed) = book.unstack("a").unwrap();
        assert!(removed.is_none());
        let (_b, removed) = book.unstack("b").unwrap();
        assert_eq!(removed.unwrap().name, "sprint");
        assert!(book.stacks().unwrap().is_empty());
    }

    #[test]
    fn deleting_a_stack_removes_all_its_notes() {
        let (_d, book) = book();
        book.create("one", Some("a"), None, Some("sprint"), None)
            .unwrap();
        book.create("two", Some("b"), None, Some("sprint"), None)
            .unwrap();
        book.create("three", Some("c"), None, None, None).unwrap();

        let (stack, members) = book.delete_stack("sprint").unwrap();
        assert_eq!(stack.name, "sprint");
        assert_eq!(members.len(), 2);
        assert!(book.stacks().unwrap().is_empty());
        assert_eq!(book.list().unwrap().len(), 1);
    }

    #[test]
    fn unknown_colours_are_refused() {
        let (_d, book) = book();
        assert!(book.create("x", None, Some("teal"), None, None).is_err());
    }

    #[test]
    fn reading_numbers_lines_and_supports_ranges() {
        let text = "one\ntwo\nthree";
        assert_eq!(
            number_lines(text, None, None),
            "[3 lines total]\n1\tone\n2\ttwo\n3\tthree"
        );
        assert_eq!(
            number_lines(text, Some(2), Some(1)),
            "[lines 2-2 of 3]\n2\ttwo"
        );
        assert_eq!(number_lines(text, Some(9), None), "[3 lines total]");
    }

    #[test]
    fn deleting_removes_the_files() {
        let (dir, book) = book();
        let note = book.create("bye", None, None, None, None).unwrap();
        book.delete("bye").unwrap();
        assert!(!dir.path().join(format!("notes/{}.md", note.id)).exists());
        assert!(book.list().unwrap().is_empty());
    }
}
