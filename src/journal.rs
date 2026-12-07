//! Project journals: one running page per project, built from what the record already holds.
//!
//! A journal is computed when asked for and never stored, so it always matches the record and
//! nothing generated is ever kept as if you had written it. For one project over the last N days
//! (default 30) it gives:
//! - time: active hours per local day and per app, from the timesheet's attribution rules;
//! - where you left off: the newest things that belong to the project (files, commits, commands,
//!   coding-agent chats, notes, documents), one line each;
//! - decisions you wrote down ("we decided…", "going with…") in the project's entries;
//! - next steps: your open promises and todos in the project's entries, by due date;
//! - what kind of work it was: entries per kind.
//!
//! An entry belongs to a project when capture filed it there or auto-tagging applied the project.

use crate::Record;
use crate::timesheet::civil_day;
use rusqlite::{OptionalExtension, Result, params};
use serde::Serialize;
use std::collections::BTreeMap;

const LEFT_OFF: usize = 8;
const LISTED: usize = 10;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct JournalItem {
    pub entry_id: i64,
    pub kind: String,
    pub at: i64,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct JournalNote {
    pub id: i64,
    pub text: String,
    pub said_at: i64,
    pub due: Option<i64>,
    pub overdue: bool,
    pub entry_id: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Journal {
    pub project_id: i64,
    pub name: String,
    pub description: String,
    pub status: String,
    pub days: i64,
    /// Active seconds in the window.
    pub total_seconds: i64,
    /// (local day, seconds), oldest first, days with time only.
    pub per_day: Vec<(String, i64)>,
    /// (app, seconds), most first.
    pub apps: Vec<(String, i64)>,
    pub last_active_day: Option<String>,
    pub left_off: Vec<JournalItem>,
    pub decisions: Vec<JournalNote>,
    pub next_steps: Vec<JournalNote>,
    /// (entry kind, count) in the window, most first.
    pub kinds: Vec<(String, i64)>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct JournalIndexRow {
    pub project_id: i64,
    pub name: String,
    pub total_seconds: i64,
    pub last_entry_at: Option<i64>,
    pub open_promises: i64,
}

fn label(text: &str, limit: usize) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    let flat = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = flat.chars().take(limit).collect();
    if flat.chars().count() > limit {
        out.push('…');
    }
    out
}

/// Entries of a project: filed there by capture or tagged by an applied auto-tag.
const IN_PROJECT: &str =
    "(e.project_id = ?1 OR e.id IN (SELECT entry_id FROM auto_tags WHERE project_id = ?1 AND state = 'applied'))";

impl Record {
    /// A project by id or name (case-insensitive; a unique prefix also matches).
    pub fn find_project(&self, project: &str) -> Result<Option<(i64, String)>> {
        let wanted = project.trim();
        self.read(|db| {
            if let Ok(id) = wanted.parse::<i64>()
                && let Some(found) = db
                    .query_row("SELECT id, name FROM projects WHERE id = ?1", [id], |row| Ok((row.get(0)?, row.get(1)?)))
                    .optional()?
            {
                return Ok(Some(found));
            }
            if let Some(found) = db
                .query_row("SELECT id, name FROM projects WHERE name = ?1 COLLATE NOCASE", [wanted], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?
            {
                return Ok(Some(found));
            }
            let mut statement = db.prepare("SELECT id, name FROM projects WHERE lower(name) LIKE lower(?1) || '%' ESCAPE '\\' LIMIT 2")?;
            let escaped = wanted.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
            let found: Vec<(i64, String)> = statement.query_map([escaped], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<Result<_>>()?;
            Ok(if found.len() == 1 { found.into_iter().next() } else { None })
        })
    }

    /// The journal of one project over the last `days` days. None when there is no such project.
    pub fn project_journal(&self, project: &str, now: i64, days: i64, utc_offset_minutes: i64) -> Result<Option<Journal>> {
        let Some((id, name)) = self.find_project(project)? else {
            return Ok(None);
        };
        let days = days.clamp(1, 366);
        let start = now - days * 86_400;
        let (description, status): (String, String) =
            self.read(|db| db.query_row("SELECT description, status FROM projects WHERE id = ?1", [id], |row| Ok((row.get(0)?, row.get(1)?))))?;

        let sheet = self.timesheet(start, now, utc_offset_minutes)?;
        let mut per_day: BTreeMap<String, i64> = BTreeMap::new();
        let mut apps: BTreeMap<String, i64> = BTreeMap::new();
        for row in sheet.rows.iter().filter(|row| row.project == name) {
            *per_day.entry(row.day.clone()).or_default() += row.seconds;
            *apps.entry(row.app.clone()).or_default() += row.seconds;
        }
        let per_day: Vec<(String, i64)> = per_day.into_iter().filter(|(_, seconds)| *seconds > 0).collect();
        let mut apps: Vec<(String, i64)> = apps.into_iter().filter(|(_, seconds)| *seconds > 0).collect();
        apps.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let (left_off, kinds) = self.read(|db| {
            let mut statement = db.prepare(&format!(
                "SELECT e.id, e.kind, e.occurred_at, CAST(substr(coalesce(
                    (SELECT content FROM entry_versions WHERE entry_id = e.id ORDER BY id DESC LIMIT 1),
                    e.content), 1, 400) AS BLOB)
                 FROM entries e WHERE {IN_PROJECT} AND e.tombstoned = 0 AND e.occurred_at <= ?2
                 ORDER BY e.occurred_at DESC, e.id DESC LIMIT ?3"
            ))?;
            let left_off: Vec<JournalItem> = statement
                .query_map(params![id, now, LEFT_OFF as i64], |row| {
                    let body: Vec<u8> = row.get(3)?;
                    Ok(JournalItem { entry_id: row.get(0)?, kind: row.get(1)?, at: row.get(2)?, label: label(&String::from_utf8_lossy(&body), 140) })
                })?
                .collect::<Result<_>>()?;
            let mut statement = db.prepare(&format!(
                "SELECT e.kind, count(*) FROM entries e WHERE {IN_PROJECT} AND e.tombstoned = 0 AND e.occurred_at BETWEEN ?2 AND ?3
                 GROUP BY 1 ORDER BY 2 DESC, 1"
            ))?;
            let kinds: Vec<(String, i64)> = statement.query_map(params![id, start, now], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<Result<_>>()?;
            Ok((left_off, kinds))
        })?;

        let notes = |kind: &str, open_only: bool| -> Result<Vec<JournalNote>> {
            self.read(|db| {
                let mut statement = db.prepare(&format!(
                    "SELECT c.id, c.text, c.said_at, c.due, c.entry_id FROM commitments c
                     JOIN entries e ON e.id = c.entry_id AND e.tombstoned = 0
                     WHERE c.kind = ?2 AND {IN_PROJECT} AND (?3 = 0 OR c.done_at IS NULL)
                     ORDER BY CASE WHEN ?3 = 1 THEN c.due IS NULL ELSE 0 END, CASE WHEN ?3 = 1 THEN c.due ELSE 0 END, c.said_at DESC
                     LIMIT ?4"
                ))?;
                statement
                    .query_map(params![id, kind, open_only as i64, LISTED as i64], |row| {
                        let due: Option<i64> = row.get(3)?;
                        Ok(JournalNote {
                            id: row.get(0)?,
                            text: row.get(1)?,
                            said_at: row.get(2)?,
                            due,
                            overdue: open_only && due.is_some_and(|due| due < now),
                            entry_id: row.get(4)?,
                        })
                    })?
                    .collect()
            })
        };
        // Finds new promises and decisions first (incremental; cheap when nothing changed).
        self.scan_commitments()?;
        let decisions = notes("decision", false)?;
        let next_steps = notes("promise", true)?;

        Ok(Some(Journal {
            project_id: id,
            name,
            description,
            status,
            days,
            total_seconds: per_day.iter().map(|(_, seconds)| seconds).sum(),
            last_active_day: per_day.last().map(|(day, _)| day.clone()),
            per_day,
            apps,
            left_off,
            decisions,
            next_steps,
            kinds,
        }))
    }

    /// Every project that isn't archived, with its time in the window, newest entry and open promises.
    pub fn journal_index(&self, now: i64, days: i64, utc_offset_minutes: i64) -> Result<Vec<JournalIndexRow>> {
        let days = days.clamp(1, 366);
        let sheet = self.timesheet(now - days * 86_400, now, utc_offset_minutes)?;
        self.scan_commitments()?;
        let mut rows: Vec<JournalIndexRow> = self.read(|db| {
            let mut statement = db.prepare(&format!(
                "SELECT p.id, p.name,
                    (SELECT max(e.occurred_at) FROM entries e WHERE {} AND e.tombstoned = 0),
                    (SELECT count(*) FROM commitments c JOIN entries e ON e.id = c.entry_id AND e.tombstoned = 0
                     WHERE c.kind = 'promise' AND c.done_at IS NULL AND {})
                 FROM projects p WHERE p.status != 'archived'",
                IN_PROJECT.replace("?1", "p.id"),
                IN_PROJECT.replace("?1", "p.id"),
            ))?;
            statement
                .query_map([], |row| {
                    Ok(JournalIndexRow { project_id: row.get(0)?, name: row.get(1)?, total_seconds: 0, last_entry_at: row.get(2)?, open_promises: row.get(3)? })
                })?
                .collect()
        })?;
        for row in &mut rows {
            row.total_seconds = sheet.projects.iter().find(|(name, _)| *name == row.name).map(|(_, seconds)| *seconds).unwrap_or(0);
        }
        rows.sort_by(|a, b| b.total_seconds.cmp(&a.total_seconds).then(b.last_entry_at.cmp(&a.last_entry_at)).then_with(|| a.name.cmp(&b.name)));
        Ok(rows)
    }
}

fn hours(seconds: i64) -> String {
    format!("{:.1} h", seconds as f64 / 3600.0)
}

fn day_of(at: i64, utc_offset_minutes: i64) -> String {
    civil_day((at + utc_offset_minutes * 60).div_euclid(86_400))
}

impl Journal {
    /// The journal as a readable Markdown page (for the terminal or to paste somewhere).
    pub fn markdown(&self, utc_offset_minutes: i64) -> String {
        let mut out = format!("# {} journal\n\n", self.name);
        if !self.description.is_empty() {
            out.push_str(&format!("{}\n\n", self.description));
        }
        out.push_str(&format!(
            "Last {} days: {} active{}.\n",
            self.days,
            hours(self.total_seconds),
            self.last_active_day.as_ref().map(|day| format!(", last on {day}")).unwrap_or_default()
        ));
        if !self.apps.is_empty() {
            let apps: Vec<String> = self.apps.iter().take(5).map(|(app, seconds)| format!("{app} {}", hours(*seconds))).collect();
            out.push_str(&format!("Mostly in: {}.\n", apps.join(", ")));
        }
        if !self.kinds.is_empty() {
            let kinds: Vec<String> = self.kinds.iter().take(6).map(|(kind, count)| format!("{count} {kind}")).collect();
            out.push_str(&format!("Recorded: {}.\n", kinds.join(", ")));
        }
        out.push_str("\n## Where you left off\n\n");
        if self.left_off.is_empty() {
            out.push_str("Nothing recorded for this project yet.\n");
        }
        for item in &self.left_off {
            out.push_str(&format!("- {} · {} · {} (entry {})\n", day_of(item.at, utc_offset_minutes), item.kind, item.label, item.entry_id));
        }
        out.push_str("\n## Next steps (your open promises)\n\n");
        if self.next_steps.is_empty() {
            out.push_str("None written down.\n");
        }
        for note in &self.next_steps {
            let due = note.due.map(|due| format!(" (due {}{})", day_of(due, utc_offset_minutes), if note.overdue { ", overdue" } else { "" })).unwrap_or_default();
            out.push_str(&format!("- [ ] {}{} · promise {}\n", note.text, due, note.id));
        }
        out.push_str("\n## Decisions\n\n");
        if self.decisions.is_empty() {
            out.push_str("None written down.\n");
        }
        for note in &self.decisions {
            out.push_str(&format!("- {} · {}\n", day_of(note.said_at, utc_offset_minutes), note.text));
        }
        if !self.per_day.is_empty() {
            out.push_str("\n## Time by day\n\n");
            for (day, seconds) in &self.per_day {
                out.push_str(&format!("- {day}: {}\n", hours(*seconds)));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> (tempfile::TempDir, Record) {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        (directory, record)
    }

    #[test]
    fn journal_collects_time_work_decisions_and_promises() {
        let (_directory, record) = record();
        let now = 1_765_000_000 - 1_765_000_000 % 300;
        {
            let writer = record.writer.lock().unwrap();
            writer.execute("INSERT INTO projects (id, name, status, description) VALUES (1, 'Harbour', 'active', 'Ferry timetable app'), (2, 'Other', 'active', '')", []).unwrap();
            for (index, (project, kind, text)) in [
                (Some(1), "note", "We decided to use SQLite for the timetable cache.\nI'll send the draft to Sam by friday."),
                (Some(1), "commit", "Fix the departure board sort"),
                (None, "file", "harbour/src/board.rs"),
                (Some(2), "note", "We decided to skip this."),
            ]
            .iter()
            .enumerate()
            {
                let hash: Vec<u8> = (0..32).map(|byte| byte as u8 ^ index as u8).collect();
                writer
                    .execute(
                        "INSERT INTO entries (id, source, source_ref, kind, tier, project_id, occurred_at, content, content_hash) VALUES (?1, 'test', ?1, ?2, 1, ?3, ?4, ?5, ?6)",
                        params![index as i64 + 1, kind, project, now - 3600 + index as i64 * 60, text.as_bytes(), hash],
                    )
                    .unwrap();
            }
            // The file entry is tagged into Harbour by auto-tagging.
            writer.execute("INSERT INTO auto_tags (entry_id, project_id, confidence, model, at, state) VALUES (3, 1, 0.9, 'test', ?1, 'applied')", [now]).unwrap();
            // Two active moments with Harbour in the title.
            for start in [now - 1200, now - 900] {
                writer
                    .execute(
                        "INSERT INTO moments (start, end, dominant_app, dominant_title, titles_json, screenshot_ids, keystrokes, idle_seconds) VALUES (?1, ?1 + 300, 'Code', 'board.rs - Harbour', '[]', '[]', 0, 0)",
                        [start],
                    )
                    .unwrap();
                writer.execute("INSERT INTO moment_apps (moment_start, app, seconds) VALUES (?1, 'Code', 300)", [start]).unwrap();
            }
        }
        let journal = record.project_journal("harb", now, 30, 0).unwrap().expect("a unique prefix finds the project");
        assert_eq!(journal.name, "Harbour");
        assert_eq!(journal.total_seconds, 600);
        assert_eq!(journal.apps, vec![("Code".to_owned(), 600)]);
        assert_eq!(journal.left_off.len(), 3, "its own entries and the auto-tagged file, not the other project's");
        assert_eq!(journal.left_off[0].entry_id, 3, "newest first");
        assert_eq!(journal.decisions.len(), 1);
        assert!(journal.decisions[0].text.to_lowercase().contains("sqlite"));
        assert_eq!(journal.next_steps.len(), 1);
        assert!(journal.next_steps[0].due.is_some());
        let page = journal.markdown(0);
        assert!(page.contains("# Harbour journal") && page.contains("## Next steps") && page.contains("SQLite"));

        let index = record.journal_index(now, 30, 0).unwrap();
        assert_eq!(index[0].name, "Harbour");
        assert_eq!(index[0].open_promises, 1);
        assert!(record.project_journal("nope", now, 30, 0).unwrap().is_none());
    }
}
