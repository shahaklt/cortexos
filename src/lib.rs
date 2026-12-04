use rusqlite::{Connection, OpenFlags, Result, params};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

pub mod source;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Tier {
    Authored = 1,
    Activity = 2,
    Ambient = 3,
}

pub struct Entry<'a> {
    pub source: &'a str,
    pub source_ref: &'a str,
    pub kind: &'a str,
    pub default_tier: Tier,
    pub attribution: Attribution<'a>,
    pub occurred_at: i64,
    pub content: &'a str,
}

#[derive(Default)]
pub struct Attribution<'a> {
    pub cwd: Option<&'a Path>,
    pub git_remote: Option<&'a str>,
    pub file: Option<&'a Path>,
    pub window_title: Option<&'a str>,
    pub domain: Option<&'a str>,
}

pub struct Moment<'a> {
    pub start: i64,
    pub dominant_app: &'a str,
    pub dominant_title: &'a str,
    pub titles: &'a [&'a str],
    pub clipboard_digest: Option<&'a [u8]>,
    pub screenshot_ids: &'a [i64],
    pub keystrokes: u32,
    pub idle_seconds: u16,
    pub attribution: Attribution<'a>,
}

pub struct Record {
    writer: Mutex<Connection>,
    readers: Mutex<Vec<Connection>>,
    path: PathBuf,
}

impl Record {
    pub fn open(path: &Path) -> Result<Self> {
        let writer = Connection::open(path)?;
        writer.busy_timeout(Duration::from_secs(5))?;
        writer.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")?;
        writer.execute_batch(concat!(
            "BEGIN IMMEDIATE;",
            include_str!("schema.sql"),
            "PRAGMA user_version = 1; COMMIT;"
        ))?;
        Ok(Self {
            writer: Mutex::new(writer),
            readers: Mutex::new(Vec::new()),
            path: path.to_owned(),
        })
    }

    pub fn import(&self, entries: &[Entry<'_>]) -> Result<Vec<i64>> {
        let mut writer = self.writer.lock().unwrap();
        let transaction = writer.transaction()?;
        let mut project_query = transaction.prepare(
            "SELECT id, name, root_paths, domains, git_remotes FROM projects WHERE status = 'active' ORDER BY id",
        )?;
        let projects = read_projects(&mut project_query)?;
        drop(project_query);
        let mut ids = Vec::with_capacity(entries.len());
        {
            let mut resolve_tier = transaction.prepare_cached(
                "SELECT tier FROM source_tiers WHERE source = ?1
                 AND (project_id = ?2 OR project_id IS NULL)
                 ORDER BY project_id IS NULL LIMIT 1",
            )?;
            let mut insert = transaction.prepare_cached(
                "INSERT INTO entries (source, source_ref, kind, tier, project_id, occurred_at, content, content_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(content_hash) DO UPDATE SET occurred_at = excluded.occurred_at
                 RETURNING id",
            )?;
            for entry in entries {
                use rusqlite::OptionalExtension;
                let project = attribute(&projects, &entry.attribution);
                let tier = resolve_tier
                    .query_row(params![entry.source, project], |row| row.get::<_, u8>(0))
                    .optional()?
                    .unwrap_or(entry.default_tier as u8);
                if tier == Tier::Ambient as u8 {
                    return Err(rusqlite::Error::InvalidParameterName(
                        "Ambient data must be imported as five-minute moments".into(),
                    ));
                }
                let content = if tier == Tier::Activity as u8 {
                    entry.content.floor_char_boundary(2048)
                } else {
                    entry.content.len()
                };
                let digest = Sha256::digest(entry.content.as_bytes());
                ids.push(insert.query_row(
                    params![
                        entry.source,
                        entry.source_ref,
                        entry.kind,
                        tier,
                        project,
                        entry.occurred_at,
                        &entry.content.as_bytes()[..content],
                        digest.as_slice()
                    ],
                    |row| row.get(0),
                )?);
            }
        }
        transaction.commit()?;
        Ok(ids)
    }

    pub fn write_moment(&self, moment: &Moment<'_>) -> Result<i64> {
        let writer = self.writer.lock().unwrap();
        let mut project_query = writer.prepare_cached(
            "SELECT id, name, root_paths, domains, git_remotes FROM projects WHERE status = 'active' ORDER BY id",
        )?;
        let projects = read_projects(&mut project_query)?;
        let project_id = attribute(&projects, &moment.attribution);
        let titles = serde_json::json!(moment.titles).to_string();
        let screenshots = serde_json::json!(moment.screenshot_ids).to_string();
        writer.query_row(
            "INSERT INTO moments (start, end, dominant_app, dominant_title, titles_json,
                clipboard_digest, screenshot_ids, keystrokes, idle_seconds, project_id)
             VALUES (?1, ?1 + 300, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(start) DO UPDATE SET dominant_app = excluded.dominant_app,
                dominant_title = excluded.dominant_title, titles_json = excluded.titles_json,
                clipboard_digest = excluded.clipboard_digest, screenshot_ids = excluded.screenshot_ids,
                keystrokes = excluded.keystrokes, idle_seconds = excluded.idle_seconds,
                project_id = excluded.project_id
             RETURNING id",
            params![moment.start, moment.dominant_app, moment.dominant_title, titles,
                moment.clipboard_digest, screenshots, moment.keystrokes, moment.idle_seconds, project_id],
            |row| row.get(0),
        )
    }

    pub fn search(&self, query: &str, limit: u32) -> Result<Vec<i64>> {
        self.read(|reader| {
            let mut statement = reader.prepare_cached(
                "SELECT rowid FROM entry_search WHERE entry_search MATCH ?1 ORDER BY rank, rowid LIMIT ?2",
            )?;
            statement.query_map(params![query, limit], |row| row.get(0))?.collect()
        })
    }

    fn read<T>(&self, operation: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let reader = self.readers.lock().unwrap().pop();
        let reader = match reader {
            Some(reader) => reader,
            None => {
                let reader =
                    Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                reader.busy_timeout(Duration::from_secs(5))?;
                reader
            }
        };
        let result = operation(&reader);
        let mut pool = self.readers.lock().unwrap();
        if pool.len() < 4 {
            pool.push(reader);
        }
        result
    }
}

fn read_projects(statement: &mut rusqlite::Statement<'_>) -> Result<Vec<Project>> {
    statement
        .query_map([], |row| {
            let roots: String = row.get(2)?;
            let domains: String = row.get(3)?;
            Ok(Project {
                id: row.get(0)?,
                name: row.get(1)?,
                roots: decode_list(&roots, 2)?,
                domains: decode_list(&domains, 3)?,
                remotes: decode_list(&row.get::<_, String>(4)?, 4)?,
            })
        })?
        .collect::<Result<_>>()
}

fn decode_list(value: &str, column: usize) -> Result<Vec<String>> {
    serde_json::from_str(value).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

struct Project {
    id: i64,
    name: String,
    roots: Vec<String>,
    domains: Vec<String>,
    remotes: Vec<String>,
}

fn attribute(projects: &[Project], evidence: &Attribution<'_>) -> Option<i64> {
    let by_path = |path: &Path| {
        projects
            .iter()
            .flat_map(|project| {
                project
                    .roots
                    .iter()
                    .map(move |root| (project, Path::new(root)))
            })
            .filter(|(_, root)| root.is_absolute() && path.starts_with(root))
            .max_by_key(|(project, root)| {
                (root.components().count(), std::cmp::Reverse(project.id))
            })
            .map(|(project, _)| project.id)
    };
    evidence
        .cwd
        .and_then(by_path)
        .or_else(|| {
            evidence.git_remote.and_then(|remote| {
                projects
                    .iter()
                    .find(|project| project.remotes.iter().any(|value| value == remote))
                    .map(|project| project.id)
            })
        })
        .or_else(|| evidence.file.and_then(by_path))
        .or_else(|| {
            evidence.window_title.and_then(|title| {
                let title = title.to_lowercase();
                projects
                    .iter()
                    .find(|project| {
                        !project.name.is_empty() && title.contains(&project.name.to_lowercase())
                    })
                    .map(|project| project.id)
            })
        })
        .or_else(|| {
            evidence.domain.and_then(|domain| {
                projects
                    .iter()
                    .find(|project| {
                        project
                            .domains
                            .iter()
                            .any(|value| value.eq_ignore_ascii_case(domain))
                    })
                    .map(|project| project.id)
            })
        })
}
