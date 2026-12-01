use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{Connection, params};

const MIGRATIONS: &[&str] = &[
    r#"
    CREATE TABLE terminals (
        id          TEXT PRIMARY KEY,
        name        TEXT NOT NULL,
        command     TEXT NOT NULL,
        cwd         TEXT NOT NULL,
        created_at  INTEGER NOT NULL,
        removed_at  INTEGER
    );
"#,
    r#"
    ALTER TABLE terminals ADD COLUMN is_conductor INTEGER NOT NULL DEFAULT 0;
    CREATE TABLE connections (
        a           TEXT NOT NULL,
        b           TEXT NOT NULL,
        created_at  INTEGER NOT NULL,
        PRIMARY KEY (a, b)
    );
"#,
    r#"
    ALTER TABLE terminals ADD COLUMN role TEXT;
"#,
];

pub struct Store {
    conn: Connection,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TerminalRecord {
    pub id: String,
    pub name: String,
    pub command: Vec<String>,
    pub cwd: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SavedTerminal {
    pub record: TerminalRecord,
    pub role: Option<String>,
    pub is_conductor: bool,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        Self::init(conn)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let mut store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&mut self) -> Result<()> {
        let current: i64 = self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?;
        let latest = MIGRATIONS.len() as i64;
        anyhow::ensure!(
            (0..=latest).contains(&current),
            "database schema v{current} is newer than this build (v{latest}); refusing to touch it"
        );
        let tx = self.conn.transaction()?;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
            tx.execute_batch(sql)
                .with_context(|| format!("migration {}", i + 1))?;
        }
        tx.pragma_update(None, "user_version", latest)?;
        tx.commit()?;
        Ok(())
    }

    pub fn insert_terminal(&self, rec: &TerminalRecord) -> Result<()> {
        self.conn.execute(
            "INSERT INTO terminals (id, name, command, cwd, created_at) \
             VALUES (?1, ?2, ?3, ?4, unixepoch())",
            params![
                rec.id,
                rec.name,
                serde_json::to_string(&rec.command)?,
                rec.cwd.to_string_lossy(),
            ],
        )?;
        Ok(())
    }

    pub fn mark_removed(&self, id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE terminals SET removed_at = unixepoch() WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn set_conductor(&self, id: &str, enabled: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE terminals SET is_conductor = ?2 WHERE id = ?1",
            params![id, enabled],
        )?;
        Ok(())
    }

    pub fn set_role(&self, id: &str, role: Option<&str>) -> Result<()> {
        self.conn.execute(
            "UPDATE terminals SET role = ?2 WHERE id = ?1",
            params![id, role],
        )?;
        Ok(())
    }

    pub fn insert_connection(&self, a: &str, b: &str) -> Result<()> {
        let (a, b) = order_pair(a, b);
        self.conn.execute(
            "INSERT OR IGNORE INTO connections (a, b, created_at) VALUES (?1, ?2, unixepoch())",
            params![a, b],
        )?;
        Ok(())
    }

    pub fn delete_connection(&self, a: &str, b: &str) -> Result<()> {
        let (a, b) = order_pair(a, b);
        self.conn.execute(
            "DELETE FROM connections WHERE a = ?1 AND b = ?2",
            params![a, b],
        )?;
        Ok(())
    }

    pub fn delete_connections_of(&self, id: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM connections WHERE a = ?1 OR b = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn connections(&self) -> Result<Vec<(String, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT a, b FROM connections ORDER BY created_at, rowid")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn live_terminals(&self) -> Result<Vec<SavedTerminal>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, command, cwd, role, is_conductor FROM terminals \
             WHERE removed_at IS NULL ORDER BY created_at, rowid",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, bool>(5)?,
            ))
        })?;
        rows.map(|row| {
            let (id, name, command, cwd, role, is_conductor) = row?;
            Ok(SavedTerminal {
                record: TerminalRecord {
                    id,
                    name,
                    command: serde_json::from_str(&command)?,
                    cwd: cwd.into(),
                },
                role,
                is_conductor,
            })
        })
        .collect()
    }
}

pub fn order_pair<'a>(a: &'a str, b: &'a str) -> (&'a str, &'a str) {
    if a <= b { (a, b) } else { (b, a) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn records(s: &Store) -> Vec<TerminalRecord> {
        s.live_terminals()
            .unwrap()
            .into_iter()
            .map(|t| t.record)
            .collect()
    }

    fn make_record(id: &str) -> TerminalRecord {
        TerminalRecord {
            id: id.into(),
            name: format!("t-{id}"),
            command: vec!["claude".into(), "--resume".into()],
            cwd: "/tmp".into(),
        }
    }

    #[test]
    fn insert_and_remove() {
        let s = Store::in_memory().unwrap();
        s.insert_terminal(&make_record("a")).unwrap();
        s.insert_terminal(&make_record("b")).unwrap();
        s.mark_removed("a").unwrap();
        assert_eq!(records(&s), vec![make_record("b")]);
    }

    #[test]
    fn reopening_keeps_data_and_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        Store::open(&path)
            .unwrap()
            .insert_terminal(&make_record("a"))
            .unwrap();
        let s = Store::open(&path).unwrap();
        assert_eq!(records(&s), vec![make_record("a")]);
    }

    #[test]
    fn refuses_newer_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", 999).unwrap();
        drop(conn);
        assert!(Store::open(&path).is_err());
    }

    #[test]
    fn connections_are_undirected_and_unique() {
        let s = Store::in_memory().unwrap();
        s.insert_connection("b", "a").unwrap();
        s.insert_connection("a", "b").unwrap();
        s.insert_connection("a", "c").unwrap();
        assert_eq!(
            s.connections().unwrap(),
            vec![("a".into(), "b".into()), ("a".into(), "c".into())]
        );
        s.delete_connection("b", "a").unwrap();
        s.delete_connections_of("c").unwrap();
        assert!(s.connections().unwrap().is_empty());
    }

    #[test]
    fn conductor_flag_is_stored() {
        let s = Store::in_memory().unwrap();
        s.insert_terminal(&make_record("a")).unwrap();
        s.set_conductor("a", true).unwrap();
        s.set_role("a", Some("Reviewer")).unwrap();
        let saved = &s.live_terminals().unwrap()[0];
        assert!(saved.is_conductor);
        assert_eq!(saved.role.as_deref(), Some("Reviewer"));
    }
}
