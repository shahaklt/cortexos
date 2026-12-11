//! Agent memory: structured events coding agents record about their own work, and the readers that
//! hand them to the next agent.
//!
//! `log_work` stores one free sentence. Agents also need to leave decisions, failures, lessons,
//! to-dos and end-of-session handoffs that the next session (or a different agent) can pick up by
//! kind, project and client. Events are stored as activity entries (source `agent`, kind
//! `agent-<kind>`, source_ref the client name). They are never the user's own writing, secrets
//! are masked before they are stored, and the user's capture pause applies.

use crate::{Attribution, Entry, Record, Tier};
use rusqlite::{Result, params};
use serde_json::{Value, json};

/// Event kinds an agent can record. `work` also covers entries written by `log_work`.
pub const KINDS: [&str; 6] = ["work", "decision", "failure", "lesson", "handoff", "todo"];

/// Stored entries in the activity tier hold at most 2048 bytes.
const MAX_BYTES: usize = 2000;

pub struct Event<'a> {
    pub kind: &'a str,
    pub summary: &'a str,
    /// `success`, `failure` or `partial`.
    pub outcome: Option<&'a str>,
    pub files: Vec<&'a str>,
    pub commands: Vec<&'a str>,
    pub next_steps: Option<&'a str>,
    pub project_path: Option<&'a str>,
}

#[derive(Default)]
pub struct EventFilter<'a> {
    pub kind: Option<&'a str>,
    pub client: Option<&'a str>,
    pub project_id: Option<i64>,
    pub since: i64,
    pub limit: u32,
}

fn truncate(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The stored text of an event: a first line `kind: summary`, then one `label: value` line for
/// each detail that was given.
fn render(event: &Event) -> String {
    let mut text = format!("{}: {}", event.kind, event.summary.trim());
    if let Some(outcome) = event.outcome {
        text.push_str(&format!("\noutcome: {outcome}"));
    }
    if !event.files.is_empty() {
        text.push_str(&format!("\nfiles: {}", event.files.join(", ")));
    }
    if !event.commands.is_empty() {
        text.push_str(&format!("\ncommands: {}", event.commands.join("; ")));
    }
    if let Some(next) = event.next_steps.map(str::trim).filter(|next| !next.is_empty()) {
        text.push_str(&format!("\nnext: {next}"));
    }
    text
}

impl Record {
    /// Records one agent event. Returns the entry id, or `None` while agent capture is paused.
    pub fn log_agent_event(&self, client: &str, event: &Event, now: i64) -> std::result::Result<Option<i64>, String> {
        if !KINDS.contains(&event.kind) {
            return Err(format!("Kind must be one of {}", KINDS.join(", ")));
        }
        let summary = event.summary.trim();
        if summary.is_empty() || summary.chars().count() > 1500 {
            return Err("Expected a summary of 1 to 1500 characters".into());
        }
        if let Some(outcome) = event.outcome
            && !matches!(outcome, "success" | "failure" | "partial")
        {
            return Err("Outcome must be success, failure or partial".into());
        }
        if self.source_paused("agent").map_err(|err| err.to_string())? {
            return Ok(None);
        }
        let rendered = render(event);
        let masked = crate::secret_screen::mask(&rendered);
        let content = truncate(&masked, MAX_BYTES);
        let kind = format!("agent-{}", event.kind);
        let cwd = event.project_path.map(std::path::Path::new);
        let ids = self
            .import(&[Entry {
                source: "agent",
                source_ref: client,
                kind: &kind,
                default_tier: Tier::Activity,
                attribution: Attribution { cwd, ..Default::default() },
                occurred_at: now,
                content,
            }])
            .map_err(|err| err.to_string())?;
        if let Some(&id) = ids.first()
            && let Ok(Some(tagger)) = crate::tag_runs::memory_tagger()
        {
            // Best effort: a failing tagger leaves the entry for the backfill and never fails the write.
            let _ = self.tag_memory_write(&tagger, id);
        }
        Ok(ids.first().copied())
    }

    /// A project by id, exact name (any case) or a folder inside one of its roots.
    pub fn resolve_project(&self, target: &str) -> Result<Option<i64>> {
        let target = target.trim();
        if target.is_empty() {
            return Ok(None);
        }
        let rows: Vec<(i64, String, String)> = self.read(|db| {
            let mut statement = db.prepare("SELECT id, name, root_paths FROM projects WHERE status != 'archived'")?;
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect()
        })?;
        let wanted = target.trim_end_matches(['/', '\\']).replace('\\', "/");
        Ok(rows
            .iter()
            .find(|(id, name, roots)| {
                name.eq_ignore_ascii_case(target)
                    || target.parse::<i64>().is_ok_and(|number| number == *id)
                    || serde_json::from_str::<Vec<String>>(roots).unwrap_or_default().iter().any(|root| {
                        let root = root.trim_end_matches(['/', '\\']).replace('\\', "/");
                        !root.is_empty() && (wanted == root || wanted.starts_with(&format!("{root}/")))
                    })
            })
            .map(|(id, ..)| *id))
    }

    /// Agent events, newest first. `full` keeps the whole text; otherwise a 300-character preview.
    pub fn agent_events(&self, filter: &EventFilter, full: bool) -> Result<Vec<Value>> {
        let (kind, legacy) = match filter.kind {
            Some("work") => (Some("agent-work".to_owned()), Some("agent-log".to_owned())),
            Some(kind) => (Some(format!("agent-{kind}")), Some(format!("agent-{kind}"))),
            None => (None, None),
        };
        self.read(|db| {
            let mut statement = db.prepare(
                "SELECT id, source_ref, kind, occurred_at, project_id, CAST(content AS TEXT)
                 FROM entries
                 WHERE source = 'agent' AND kind LIKE 'agent-%' AND tombstoned = 0 AND occurred_at >= ?1
                   AND (?2 IS NULL OR kind IN (?2, ?3))
                   AND (?4 IS NULL OR source_ref = ?4)
                   AND (?5 IS NULL OR project_id = ?5)
                 ORDER BY occurred_at DESC, id DESC LIMIT ?6",
            )?;
            statement
                .query_map(params![filter.since, kind, legacy, filter.client, filter.project_id, filter.limit.max(1)], |row| {
                    let text: String = row.get(5)?;
                    let kind: String = row.get(2)?;
                    let text = if full { text } else { truncate(&text.split_whitespace().collect::<Vec<_>>().join(" "), 300).to_owned() };
                    Ok(json!({
                        "id": row.get::<_, i64>(0)?,
                        "client": row.get::<_, String>(1)?,
                        "kind": kind.strip_prefix("agent-").unwrap_or(&kind),
                        "at": row.get::<_, i64>(3)?,
                        "project_id": row.get::<_, Option<i64>>(4)?,
                        "text": text,
                    }))
                })?
                .collect()
        })
    }

    /// The latest handoff for a project (any project when `project_id` is `None`), in full.
    pub fn latest_handoff(&self, project_id: Option<i64>) -> Result<Option<Value>> {
        let filter = EventFilter { kind: Some("handoff"), project_id, since: 0, limit: 1, ..Default::default() };
        Ok(self.agent_events(&filter, true)?.into_iter().next())
    }

    /// How healthy the record is: entries and newest entry per source, what each agent client has
    /// logged, capture state, and plain-language warnings an agent can act on or pass on.
    pub fn health(&self, now: i64) -> Result<Value> {
        let sources: Vec<Value> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT source, count(*), max(occurred_at) FROM entries WHERE tombstoned = 0 GROUP BY source ORDER BY count(*) DESC",
            )?;
            statement
                .query_map([], |row| Ok(json!({"source": row.get::<_, String>(0)?, "entries": row.get::<_, i64>(1)?, "newest": row.get::<_, Option<i64>>(2)?})))?
                .collect()
        })?;
        let clients: Vec<Value> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT source_ref, count(*), max(occurred_at) FROM entries
                 WHERE source = 'agent' AND kind LIKE 'agent-%' AND tombstoned = 0 GROUP BY source_ref ORDER BY max(occurred_at) DESC",
            )?;
            statement
                .query_map([], |row| Ok(json!({"client": row.get::<_, String>(0)?, "events": row.get::<_, i64>(1)?, "last": row.get::<_, Option<i64>>(2)?})))?
                .collect()
        })?;
        let projects: i64 = self.read(|db| db.query_row("SELECT count(*) FROM projects WHERE status != 'archived'", [], |row| row.get(0)))?;
        let capture = self.capture_status()?;
        let mut warnings: Vec<String> = Vec::new();
        if capture.paused {
            warnings.push("Capture is paused, so nothing new is being recorded.".into());
        }
        for source in &capture.sources {
            if source.paused && source.count > 0 {
                warnings.push(format!("{} capture is paused.", source.id));
            } else if !source.paused && source.count > 0 && source.last_capture.is_some_and(|last| now - last > 7 * 86_400) {
                warnings.push(format!("{} has captured nothing for over a week.", source.id));
            }
        }
        if sources.is_empty() {
            warnings.push("The record is empty. Start background recording with `cortexos background install`.".into());
        }
        if projects == 0 {
            warnings.push("No projects are registered, so project attribution has nothing to match. Try `cortexos agent autotag run`.".into());
        }
        Ok(json!({
            "now": now,
            "capture": capture,
            "sources": sources,
            "agent_clients": clients,
            "projects": projects,
            "warnings": warnings,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record_with_project() -> (tempfile::TempDir, Record, String) {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let project = directory.path().join("harbour");
        std::fs::create_dir_all(&project).unwrap();
        let path = project.display().to_string();
        record
            .writer
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO projects (name, root_paths, status) VALUES ('Harbour', ?1, 'active')",
                [json!([path]).to_string()],
            )
            .unwrap();
        (directory, record, path)
    }

    fn event<'a>(kind: &'a str, summary: &'a str, path: &'a str) -> Event<'a> {
        Event { kind, summary, outcome: None, files: vec![], commands: vec![], next_steps: None, project_path: Some(path) }
    }

    #[test]
    fn records_events_and_reads_them_back_by_kind_and_project() {
        let (_directory, record, path) = record_with_project();
        let now = 1_796_600_000;
        let id = record.log_agent_event("claude-code", &event("decision", "Batch uploads every 5 minutes", &path), now).unwrap().unwrap();
        record.log_agent_event("codex", &event("lesson", "Tests need TZ=UTC", &path), now + 1).unwrap().unwrap();
        record.log_agent_event("claude-code", &event("work", "Added retry loop", &path), now + 2).unwrap().unwrap();
        let project = record.resolve_project("harbour").unwrap().expect("project by name");
        assert_eq!(record.resolve_project(&format!("{path}/src")).unwrap(), Some(project));
        assert_eq!(record.resolve_project("nothing").unwrap(), None);

        let all = record.agent_events(&EventFilter { project_id: Some(project), limit: 10, ..Default::default() }, false).unwrap();
        assert_eq!(all.len(), 3, "{all:?}");
        assert_eq!(all[0]["kind"], "work");
        let decisions = record.agent_events(&EventFilter { kind: Some("decision"), limit: 10, ..Default::default() }, true).unwrap();
        assert_eq!(decisions.len(), 1);
        assert_eq!(decisions[0]["id"], id);
        assert_eq!(decisions[0]["text"], "decision: Batch uploads every 5 minutes");
        let codex = record.agent_events(&EventFilter { client: Some("codex"), limit: 10, ..Default::default() }, false).unwrap();
        assert_eq!(codex.len(), 1);
        assert_eq!(codex[0]["kind"], "lesson");
    }

    #[test]
    fn handoff_returns_the_latest_in_full_with_details() {
        let (_directory, record, path) = record_with_project();
        let now = 1_796_600_000;
        record.log_agent_event("a", &event("handoff", "First pass", &path), now).unwrap();
        let second = Event {
            outcome: Some("partial"),
            files: vec!["src/main.rs", "src/upload.rs"],
            commands: vec!["cargo test"],
            next_steps: Some("Wire the retry into the sensor loop"),
            ..event("handoff", "Uploads batch, retry unfinished", &path)
        };
        record.log_agent_event("a", &second, now + 5).unwrap();
        let project = record.resolve_project(&path).unwrap();
        let handoff = record.latest_handoff(project).unwrap().expect("a handoff");
        let text = handoff["text"].as_str().unwrap();
        assert!(text.starts_with("handoff: Uploads batch, retry unfinished"), "{text}");
        assert!(text.contains("outcome: partial") && text.contains("files: src/main.rs, src/upload.rs"));
        assert!(text.contains("next: Wire the retry"));
        assert!(record.latest_handoff(Some(9999)).unwrap().is_none());
    }

    #[test]
    fn masks_secrets_caps_length_and_rejects_bad_input() {
        let (_directory, record, path) = record_with_project();
        let secret = "ghp_abcdefghijklmnopqrstuvwxyz0123456789ABCD";
        let leaky = format!("Pushed with token {secret}");
        let id = record.log_agent_event("a", &event("work", &leaky, &path), 100).unwrap().unwrap();
        let stored = record.agent_events(&EventFilter { limit: 5, ..Default::default() }, true).unwrap();
        assert_eq!(stored[0]["id"], id);
        assert!(!stored[0]["text"].as_str().unwrap().contains(secret), "{stored:?}");

        let long = "é".repeat(1400);
        let many = Event { files: vec![&long; 3], ..event("work", "Big", &path) };
        record.log_agent_event("a", &many, 101).unwrap().unwrap();
        assert!(record.agent_events(&EventFilter { limit: 1, ..Default::default() }, true).unwrap()[0]["text"].as_str().unwrap().len() <= MAX_BYTES);

        assert!(record.log_agent_event("a", &event("nonsense", "x", &path), 1).is_err());
        assert!(record.log_agent_event("a", &event("work", "   ", &path), 1).is_err());
        let bad = Event { outcome: Some("great"), ..event("work", "x", &path) };
        assert!(record.log_agent_event("a", &bad, 1).is_err());
    }

    #[test]
    fn health_reports_sources_clients_and_warnings() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let empty = record.health(1_796_600_000).unwrap();
        assert!(empty["warnings"].to_string().contains("empty"), "{empty:#}");
        record.log_agent_event("claude-code", &Event { kind: "work", summary: "Did a thing", outcome: None, files: vec![], commands: vec![], next_steps: None, project_path: None }, 1_796_600_000).unwrap();
        let health = record.health(1_796_600_100).unwrap();
        assert_eq!(health["agent_clients"][0]["client"], "claude-code");
        assert_eq!(health["sources"][0]["source"], "agent");
        assert!(health["warnings"].to_string().contains("No projects"), "{health:#}");
    }
}
