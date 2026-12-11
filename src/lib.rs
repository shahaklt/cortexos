mod agent_actions;
pub mod cortex;
pub mod night;
pub mod skills;
pub mod update;
pub mod agent_memory;
pub mod ai_chats;
pub mod region_blur;
pub mod opentimestamps;
pub mod you;
pub mod lab;
pub mod learn;
pub mod documents;
pub mod sources;
pub mod imap;
pub mod system_events;
pub mod ambient;
pub mod anatomy;
pub mod browser_capture;
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
mod clipboard_capture;
pub mod file_capture;
pub mod git_capture;
mod hosted_model;
pub mod lifecycle;
mod local_model;
pub mod agent_kit;
pub mod background;
pub mod low_load;
pub mod google;
pub mod habits;
pub mod screen_grab;
pub mod backup;
pub mod node_tags;
pub mod computer_backup;
pub mod connectors;
pub mod focus_coach;
pub mod journal;
pub mod global_data;
pub mod brief;
pub mod autotag;
pub mod decider;
pub mod compute;
pub mod triggers;
pub mod best_hours;
pub mod people;
pub mod reading;
pub mod timesheet;
pub mod copytrail;
pub mod fixes;
pub mod devtools;
pub mod commitments;
pub mod origins;
pub mod games;
pub mod context_pack;
pub mod resume;
pub mod onboarding;
pub mod cloud;
pub mod link;
pub mod s3;
pub mod mcp;
pub mod notes;
pub mod numbers;
pub mod toolbox;
mod omnibox;
pub mod review;
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub mod screenshot_capture;
mod secret_screen;
use rusqlite::{Connection, OpenFlags, Result, params};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

pub mod linux_capture;
pub mod platform;
pub mod shell_history;
pub mod source;
mod tag_runs;
mod tables;
mod view_state;
mod waves;
mod today;
mod demo;
mod searches;
mod project_view;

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
    /// Active (non-idle) foreground seconds per app in this moment, at most 16 apps.
    pub apps: &'a [(&'a str, i64)],
    pub attribution: Attribution<'a>,
}

pub(crate) type CommandMetadata<'a> = (Option<i32>, Option<i64>, Option<&'a str>, Option<&'a str>);

pub struct Record {
    writer: Mutex<Connection>,
    readers: Mutex<Vec<Connection>>,
    path: PathBuf,
}

impl Record {
    pub fn open(path: &Path) -> Result<Self> {
        if let Err(error) = record_location::check_sync_location(path) {
            return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(error)));
        }
        let writer = Connection::open(path)?;
        writer.busy_timeout(Duration::from_secs(5))?;
        writer.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")?;
        writer.execute_batch(concat!(
            "BEGIN IMMEDIATE;",
            include_str!("schema.sql"),
            "PRAGMA user_version = 1; COMMIT;"
        ))?;
        let has_session_ref: bool = writer.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('shell_commands') WHERE name = 'session_ref')",
            [], |row| row.get(0),
        )?;
        if !has_session_ref {
            writer.execute_batch("ALTER TABLE shell_commands ADD COLUMN session_ref TEXT")?;
        }
        // Screenshots keep the window title they were taken of, for blur-region editing.
        let has_window_title: bool = writer.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('screenshots') WHERE name = 'window_title')",
            [], |row| row.get(0),
        )?;
        if !has_window_title {
            writer.execute_batch("ALTER TABLE screenshots ADD COLUMN window_title TEXT NOT NULL DEFAULT ''")?;
        }
        // System events roll into moments as labels (T3 never keeps raw events).
        let has_system_events: bool = writer.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('moments') WHERE name = 'system_events')",
            [], |row| row.get(0),
        )?;
        if !has_system_events {
            writer.execute_batch(
                "ALTER TABLE moments ADD COLUMN system_events TEXT NOT NULL DEFAULT '[]'
                 CHECK(json_type(system_events) = 'array' AND json_array_length(system_events) <= 8)",
            )?;
        }
        // Linked devices: which device an entry came from (NULL = captured here).
        let has_device: bool = writer.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('entries') WHERE name = 'device')",
            [], |row| row.get(0),
        )?;
        if !has_device {
            writer.execute_batch("ALTER TABLE entries ADD COLUMN device TEXT")?;
        }
        // Linked devices: cursors for edits, tags and folder filings.
        let has_change_cursor: bool = writer.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('device_links') WHERE name = 'pushed_change')",
            [], |row| row.get(0),
        )?;
        if !has_change_cursor {
            writer.execute_batch(
                "ALTER TABLE device_links ADD COLUMN pushed_change INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE device_links ADD COLUMN pulled_change INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        Ok(Self {
            writer: Mutex::new(writer),
            readers: Mutex::new(Vec::new()),
            path: path.to_owned(),
        })
    }

    pub fn import(&self, entries: &[Entry<'_>]) -> Result<Vec<i64>> {
        self.import_batch(entries, None).map(|(ids, _)| ids)
    }

    pub(crate) fn import_shell_history(
        &self,
        entries: &[Entry<'_>],
        metadata: &[CommandMetadata<'_>],
    ) -> Result<u64> {
        self.import_batch(entries, Some(metadata))
            .map(|(_, count)| count)
    }

    pub(crate) fn import_git_commits(&self, entries: &[Entry<'_>]) -> Result<u64> {
        self.import_batch(entries, None).map(|(_, count)| count)
    }

    pub(crate) fn import_browser_visits(&self, entries: &[Entry<'_>]) -> Result<(Vec<i64>, u64)> {
        self.import_batch(entries, None)
    }

    pub(crate) fn link_browser_referrals(&self, links: &[(i64, i64)]) -> Result<()> {
        let mut writer = self.writer.lock().unwrap();
        let transaction = writer.transaction()?;
        {
            let mut insert = transaction.prepare_cached(
                "INSERT INTO links (from_entry, to_entry, kind, score, source)
                 VALUES (?1, ?2, 'derived', 1, 'browser-referral')
                 ON CONFLICT(from_entry, to_entry, kind, source) DO NOTHING",
            )?;
            for &(from, to) in links {
                insert.execute(params![from, to])?;
            }
        }
        transaction.commit()
    }

    fn import_batch(
        &self,
        entries: &[Entry<'_>],
        metadata: Option<&[CommandMetadata<'_>]>,
    ) -> Result<(Vec<i64>, u64)> {
        let mut writer = self.writer.lock().unwrap();
        let transaction =
            writer.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let paused = source::capture_paused(&transaction)?;
        for entry in entries {
            if matches!(
                entry.source,
                "shell-history"
                    | "shell-live"
                    | "git"
                    | "file-events"
                    | "terminal-session"
                    | "browser-history"
            ) && (paused || source::source_paused(&transaction, entry.source)?)
            {
                return Ok((Vec::new(), 0));
            }
        }
        let mut project_query = transaction.prepare(
            "SELECT id, name, root_paths, domains, git_remotes FROM projects WHERE status = 'active' ORDER BY id",
        )?;
        let projects = read_projects(&mut project_query)?;
        drop(project_query);
        let mut ids = Vec::with_capacity(entries.len());
        let mut captured = 0;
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
            for (index, entry) in entries.iter().enumerate() {
                if matches!(
                    entry.source,
                    "shell-history"
                        | "shell-live"
                        | "terminal-session"
                        | "file-events"
                        | "git"
                        | "browser-history"
                ) && source::capture_discarded(&transaction, entry.occurred_at)?
                {
                    if entry.source == "browser-history" {
                        // Restart the import on the next pass so referral IDs remain aligned.
                        return Ok((Vec::new(), 0));
                    }
                    continue;
                }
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
                let mut hash = Sha256::new();
                if metadata.is_some() {
                    // Hash labels keep the app's original name: renaming them would change every
                    // stored hash and duplicate existing entries on the next import.
                    hash.update(b"corpusbrain shell history\0");
                    hash.update((entry.source_ref.len() as u64).to_le_bytes());
                    hash.update(entry.source_ref);
                }
                let handoff_root = (entry.source == "agent" && entry.kind == "agent-handoff")
                    .then_some(entry.attribution.cwd)
                    .flatten()
                    .and_then(Path::to_str);
                if let Some(root) = handoff_root {
                    hash.update(b"cortex workspace handoff\0");
                    hash.update((root.len() as u64).to_le_bytes());
                    hash.update(root);
                }
                if entry.source == "git" {
                    hash.update(b"corpusbrain git commit\0");
                    hash.update(entry.source_ref);
                } else if matches!(
                    entry.source,
                    "file-events" | "terminal-session" | "browser-history"
                ) {
                    hash.update(entry.source);
                    hash.update(b"\0");
                    hash.update(entry.source_ref);
                } else {
                    hash.update(entry.content.as_bytes());
                }
                let digest = hash.finalize();
                let is_new_activity = matches!(entry.source, "git" | "browser-history")
                    && !transaction.query_row(
                        "SELECT EXISTS(SELECT 1 FROM entries WHERE content_hash = ?1)",
                        [digest.as_slice()],
                        |row| row.get::<_, bool>(0),
                    )?;
                captured += u64::from(is_new_activity);
                let id = insert.query_row(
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
                )?;
                if let Some(root) = handoff_root {
                    transaction.execute(
                        "INSERT OR IGNORE INTO entry_roots(entry_id, root) VALUES (?1, ?2)",
                        params![id, root],
                    )?;
                }
                if let Some(metadata) = metadata {
                    let (exit_code, duration_ns, cwd, session) = metadata[index];
                    captured += transaction.execute(
                        "INSERT INTO shell_commands (entry_id, exit_code, duration_ns, cwd, session_ref)
                         VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(entry_id) DO NOTHING",
                        params![id, exit_code, duration_ns, cwd, session],
                    )? as u64;
                }
                ids.push(id);
            }
        }
        transaction.commit()?;
        Ok((ids, captured))
    }

    pub fn write_moment(&self, moment: &Moment<'_>) -> Result<i64> {
        let mut connection = self.writer.lock().unwrap();
        let writer =
            connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if source::capture_paused(&writer)? || source::source_paused(&writer, "ambient")?
            || writer.query_row(
                "SELECT EXISTS(SELECT 1 FROM capture_discard_windows WHERE start < ?1 + 300 AND end >= ?1)",
                [moment.start], |row| row.get::<_, bool>(0),
            )?
        {
            return Ok(0);
        }
        let mut project_query = writer.prepare_cached(
            "SELECT id, name, root_paths, domains, git_remotes FROM projects WHERE status = 'active' ORDER BY id",
        )?;
        let projects = read_projects(&mut project_query)?;
        let project_id = attribute(&projects, &moment.attribution);
        let titles = serde_json::json!(moment.titles).to_string();
        let screenshots = serde_json::json!(moment.screenshot_ids).to_string();
        drop(project_query);
        let id = writer.query_row(
            "INSERT INTO moments (start, end, dominant_app, dominant_title, titles_json,
                clipboard_digest, screenshot_ids, keystrokes, idle_seconds, project_id)
             VALUES (?1, ?1 + 300, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(start) DO UPDATE SET dominant_app = excluded.dominant_app,
                dominant_title = excluded.dominant_title, titles_json = excluded.titles_json,
                clipboard_digest = excluded.clipboard_digest,
                screenshot_ids = (
                    SELECT json_group_array(value)
                    FROM (
                        SELECT value FROM json_each(moments.screenshot_ids)
                        UNION SELECT value FROM json_each(excluded.screenshot_ids)
                        ORDER BY value
                    )
                ),
                keystrokes = excluded.keystrokes, idle_seconds = excluded.idle_seconds,
                project_id = excluded.project_id
             RETURNING id",
            params![
                moment.start,
                moment.dominant_app,
                moment.dominant_title,
                titles,
                moment.clipboard_digest,
                screenshots,
                moment.keystrokes,
                moment.idle_seconds,
                project_id
            ],
            |row| row.get(0),
        )?;
        // A moment written again (a resumed capture) replaces its split rather than adding to it.
        writer.execute("DELETE FROM moment_apps WHERE moment_start = ?1", [moment.start])?;
        {
            let mut insert = writer.prepare_cached(
                "INSERT INTO moment_apps (moment_start, app, seconds) VALUES (?1, ?2, ?3)",
            )?;
            for &(app, seconds) in moment.apps.iter().take(16) {
                let app = &app[..app.floor_char_boundary(128)];
                if seconds > 0 && !app.is_empty() {
                    insert.execute(params![moment.start, app, seconds.min(300)])?;
                }
            }
        }
        writer.commit()?;
        Ok(id)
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

#[cfg(target_os = "linux")]
pub mod terminal_capture;

#[cfg(target_os = "windows")]
pub mod windows_capture;

#[cfg(target_os = "macos")]
pub mod macos_capture;

#[cfg(target_os = "windows")]
mod windows_ocr;

#[cfg(target_os = "linux")]
pub mod x11_capture;

#[cfg(target_os = "linux")]
pub mod wayland_capture;

#[cfg(target_os = "linux")]
pub mod compositor_capture;

#[cfg(all(test, target_os = "linux"))]
#[path = "tests/import_recovery.rs"]
mod import_recovery;

pub mod record_location;

pub mod record_encryption;
