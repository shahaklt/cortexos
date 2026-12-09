//! Context packs: everything the record holds about one project from the last weeks, in one call,
//! so a coding agent starts a task knowing what the user already knows.
//!
//! The target is a project name, a folder, or plain words. A project brings its root folders; a
//! folder is its own root. The pack gathers, newest first:
//! - notes: the user's own writing about it (latest version of each);
//! - agent_work: coding-agent conversations and logged agent work;
//! - commands: shell commands run under its folders, failed ones first;
//! - files: files changed under its folders, one line per file;
//! - commits: git commits;
//! - related: full-text matches for the name that none of the above caught.
//! Everything is already screened text from the record; nothing is generated.

use crate::Record;
use rusqlite::{OptionalExtension, Result, params};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

const SCAN_LIMIT: i64 = 20_000;

struct Row {
    id: i64,
    source: String,
    kind: String,
    tier: i64,
    at: i64,
    text: String,
    project: Option<i64>,
    cwd: Option<String>,
    exit_code: Option<i64>,
}

fn preview(text: &str, limit: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(limit).collect()
}

fn normalise(path: &str) -> String {
    let path = path.trim_start_matches(r"\\?\").replace('\\', "/");
    let path = path.trim_end_matches('/');
    if cfg!(windows) || cfg!(target_os = "macos") { path.to_lowercase() } else { path.to_owned() }
}

fn under(path: &str, roots: &[String]) -> bool {
    let path = normalise(path);
    roots.iter().any(|root| path == *root || path.starts_with(&format!("{root}/")))
}

impl Record {
    /// A context pack for `target` covering `since` onwards, at most `per_section` items a section.
    pub fn context_pack(&self, target: &str, since: i64, per_section: usize) -> Result<Value> {
        let target = target.trim();
        // A project by name, or the project whose folder holds (or is held by) the target path.
        let projects: Vec<(i64, String, String)> = self.read(|db| {
            let mut statement = db.prepare("SELECT id, name, root_paths FROM projects WHERE status != 'archived'")?;
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect()
        })?;
        let wanted = normalise(target);
        let project = projects.iter().find(|(_, name, roots)| {
            name.eq_ignore_ascii_case(target)
                || serde_json::from_str::<Vec<String>>(roots).unwrap_or_default().iter().any(|root| {
                    let root = normalise(root);
                    !root.is_empty() && (wanted == root || wanted.starts_with(&format!("{root}/")))
                })
        });
        let mut roots: Vec<String> = project
            .map(|(_, _, roots)| serde_json::from_str::<Vec<String>>(roots).unwrap_or_default())
            .unwrap_or_default()
            .iter()
            .map(|root| normalise(root))
            .filter(|root| !root.is_empty())
            .collect();
        if std::path::Path::new(target).is_dir() && !roots.contains(&wanted) {
            roots.push(wanted.clone());
        }
        let project_id = project.map(|(id, ..)| *id);
        let name = project.map_or_else(
            || {
                std::path::Path::new(target)
                    .file_name()
                    .map_or_else(|| target.to_owned(), |name| name.to_string_lossy().into_owned())
            },
            |(_, name, _)| name.clone(),
        );

        let rows: Vec<Row> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT e.id, e.source, e.kind, e.tier, e.occurred_at,
                        CAST(coalesce((SELECT v.content FROM entry_versions v WHERE v.entry_id = e.id ORDER BY v.id DESC LIMIT 1), e.content) AS TEXT),
                        COALESCE(e.project_id, (SELECT a.project_id FROM auto_tags a WHERE a.entry_id = e.id AND a.state = 'applied')), s.cwd, s.exit_code
                 FROM entries e LEFT JOIN shell_commands s ON s.entry_id = e.id
                 WHERE e.tombstoned = 0 AND e.occurred_at >= ?1
                 ORDER BY e.occurred_at DESC, e.id DESC LIMIT ?2",
            )?;
            statement
                .query_map(params![since, SCAN_LIMIT], |row| {
                    Ok(Row {
                        id: row.get(0)?,
                        source: row.get(1)?,
                        kind: row.get(2)?,
                        tier: row.get(3)?,
                        at: row.get(4)?,
                        text: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
                        project: row.get(6)?,
                        cwd: row.get(7)?,
                        exit_code: row.get(8)?,
                    })
                })?
                .collect()
        })?;
        // Full-text matches for the name catch notes and chats that mention it without a folder.
        let words: String = name
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| word.len() >= 2)
            .map(|word| format!("\"{word}\""))
            .collect::<Vec<_>>()
            .join(" ");
        let matched: HashSet<i64> = if words.is_empty() {
            HashSet::new()
        } else {
            self.search(&words, 200).unwrap_or_default().into_iter().collect()
        };

        let item = |row: &Row| json!({"id": row.id, "source": row.source, "kind": row.kind, "at": row.at, "preview": preview(&row.text, 240)});
        let mut notes = Vec::new();
        let mut agent_work = Vec::new();
        let mut failed = Vec::new();
        let mut commands = Vec::new();
        let mut commits = Vec::new();
        let mut related = Vec::new();
        let mut files: BTreeMap<String, (i64, i64, i64)> = BTreeMap::new(); // path -> (last at, changes, latest id)
        for row in &rows {
            let in_project = project_id.is_some() && row.project == project_id;
            let first_line = row.text.lines().next().unwrap_or_default();
            let in_folder = match row.source.as_str() {
                "file-events" => under(first_line, &roots),
                "shell-history" | "terminal" => row.cwd.as_deref().is_some_and(|cwd| under(cwd, &roots)),
                _ => false,
            };
            let mentioned = matched.contains(&row.id);
            if !(in_project || in_folder || mentioned) {
                continue;
            }
            match row.source.as_str() {
                "file-events" => {
                    let path = first_line.trim_start_matches(r"\\?\").to_owned();
                    let file = files.entry(path).or_insert((row.at, 0, row.id));
                    file.1 += 1;
                }
                "shell-history" | "terminal" => {
                    let target = if row.exit_code.is_some_and(|code| code != 0) { &mut failed } else { &mut commands };
                    if target.len() < per_section {
                        let mut value = item(row);
                        value["exit_code"] = json!(row.exit_code);
                        value["cwd"] = json!(row.cwd);
                        target.push(value);
                    }
                }
                "agent" | "ai-chat" => {
                    if agent_work.len() < per_section && row.kind != "ai-chat-tool" {
                        agent_work.push(item(row));
                    }
                }
                "skills" => {}
                "git" => {
                    if commits.len() < per_section {
                        commits.push(item(row));
                    }
                }
                _ if row.tier == 1 => {
                    if notes.len() < per_section {
                        notes.push(item(row));
                    }
                }
                _ => {
                    if related.len() < per_section {
                        related.push(item(row));
                    }
                }
            }
        }
        let mut files: Vec<_> = files.into_iter().collect();
        files.sort_by(|a, b| b.1.0.cmp(&a.1.0));
        files.truncate(per_section);
        // What earlier agent sessions concluded: decisions, lessons and failures, newest first.
        let mut agent_notes: Vec<Value> = Vec::new();
        if let Some(id) = project_id {
            for kind in ["decision", "lesson", "failure"] {
                let filter = crate::agent_memory::EventFilter { kind: Some(kind), project_id: Some(id), since, limit: per_section.min(5) as u32, ..Default::default() };
                agent_notes.extend(self.agent_events(&filter, false)?);
            }
            agent_notes.sort_by(|a, b| b["at"].as_i64().cmp(&a["at"].as_i64()));
            agent_notes.truncate(per_section);
        }
        let project_value = match project_id {
            Some(id) => self
                .read(|db| {
                    db.query_row("SELECT name, root_paths, description FROM projects WHERE id = ?1", [id], |row| {
                        Ok(json!({"id": id, "name": row.get::<_, String>(0)?,
                                  "roots": serde_json::from_str::<Value>(&row.get::<_, String>(1)?).unwrap_or(Value::Null),
                                  "description": row.get::<_, String>(2)?}))
                    })
                    .optional()
                })?
                .unwrap_or(Value::Null),
            None => Value::Null,
        };
        Ok(json!({
            "target": target,
            "project": project_value,
            "folders": roots,
            "since": since,
            "notes": notes,
            "agent_work": agent_work,
            "commands": {"failed": failed, "recent": commands},
            "files": files.into_iter().map(|(path, (at, changes, id))| json!({"path": path, "last_changed": at, "changes": changes, "latest_id": id})).collect::<Vec<_>>(),
            "commits": commits,
            "related": related,
            "handoff": project_id.and_then(|id| self.latest_handoff(Some(id)).ok().flatten()),
            "agent_notes": agent_notes,
            "hint": "read_entry gives the full text of any item",
        }))
    }
}

#[cfg(test)]
mod tests {
    use crate::{Attribution, Entry, Record, Tier};
    use std::path::Path;

    fn add(record: &Record, source: &str, kind: &str, tier: Tier, cwd: Option<&Path>, at: i64, text: &str) -> i64 {
        record
            .import(&[Entry {
                source,
                source_ref: text,
                kind,
                default_tier: tier,
                attribution: Attribution { cwd, ..Attribution::default() },
                occurred_at: at,
                content: text,
            }])
            .unwrap()[0]
    }

    #[test]
    fn gathers_a_folders_files_commands_notes_and_agent_work() {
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
                [serde_json::json!([path]).to_string()],
            )
            .unwrap();
        let now = 1_796_600_000;
        add(&record, "file-events", "file-edit", Tier::Activity, None, now - 50, &format!("{path}{}src{}main.rs\nfn main() {{}}", std::path::MAIN_SEPARATOR, std::path::MAIN_SEPARATOR));
        add(&record, "file-events", "file-edit", Tier::Activity, None, now - 40, &format!("{path}{}src{}main.rs\nfn main() {{ run() }}", std::path::MAIN_SEPARATOR, std::path::MAIN_SEPARATOR));
        add(&record, "file-events", "file-edit", Tier::Activity, None, now - 30, "/elsewhere/notes.txt\nunrelated");
        add(&record, "import", "note", Tier::Authored, None, now - 900, "Harbour: decided to batch sensor uploads every 5 minutes.");
        add(&record, "import", "note", Tier::Authored, None, now - 800, "Groceries for the week.");
        add(&record, "agent", "agent-log", Tier::Activity, Some(&project), now - 20, "Added retry to the upload loop.");
        let pack = record.context_pack(&path, now - 14 * 86_400, 10).unwrap();
        assert_eq!(pack["files"].as_array().unwrap().len(), 1, "{pack:#}");
        assert_eq!(pack["files"][0]["changes"], 2);
        assert!(pack["notes"].to_string().contains("batch sensor uploads"), "{pack:#}");
        assert!(!pack.to_string().contains("Groceries"));
        assert!(!pack.to_string().contains("elsewhere"));
        assert!(pack["agent_work"].to_string().contains("retry"), "{pack:#}");
        record.log_agent_event("claude-code", &crate::agent_memory::Event { kind: "handoff", summary: "Retry half done", outcome: Some("partial"), files: vec![], commands: vec![], next_steps: Some("finish it"), project_path: Some(&path) }, now - 10).unwrap();
        record.log_agent_event("claude-code", &crate::agent_memory::Event { kind: "lesson", summary: "Run tests with TZ=UTC", outcome: None, files: vec![], commands: vec![], next_steps: None, project_path: Some(&path) }, now - 9).unwrap();
        let pack = record.context_pack(&path, now - 14 * 86_400, 10).unwrap();
        assert!(pack["handoff"]["text"].as_str().unwrap().contains("next: finish it"), "{pack:#}");
        assert!(pack["agent_notes"].to_string().contains("TZ=UTC"), "{pack:#}");
        // By project name: the same pack, with the project's details.
        let by_name = record.context_pack("harbour", now - 14 * 86_400, 10).unwrap();
        assert_eq!(by_name["project"]["name"], "Harbour");
        assert_eq!(by_name["files"], pack["files"]);
        // A window that ends before the work leaves nothing.
        let empty = record.context_pack("harbour", now, 10).unwrap();
        assert!(empty["files"].as_array().unwrap().is_empty() && empty["notes"].as_array().unwrap().is_empty());
    }
}
