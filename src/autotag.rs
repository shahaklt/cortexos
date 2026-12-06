//! Auto-tagging: entries without a project get one, in the background.
//!
//! 1. Discovery: folders you keep working in (agent sessions and shell commands, grouped by
//!    their git root) become proposed projects, named after the folder.
//! 2. Folder tags: chats, their tool calls and commands that ran inside a project's folder are
//!    filed under it with certainty; no model needed.
//! 3. Model tags: everything else with substance (notes, chats without a folder, email,
//!    downloads, calendar) is offered to a small local model, only while the computer is free
//!    (see `compute`).
//!
//! Entries are never rewritten. A tag is a row in `auto_tags` that project views and timesheets
//! read alongside the project an entry was imported with. Each tag keeps the model and its
//! confidence. Tags under the bar are kept as "below" so the entry isn't asked about again, and
//! any tag can be undone. Only a local model tags: without one, nothing runs, because word overlap
//! is too weak to file things for you.

use crate::Record;
use crate::source::SourceResult;
use rusqlite::{Result, params};
use serde::Serialize;

/// The model's probability for a project needed to file an entry under it.
pub const APPLY_AT: f64 = 0.6;
/// Below this cosine similarity to every project, an entry belongs to none of them.
pub const NONE_AT: f32 = 0.55;
const EXCERPT: usize = 1500;
/// Entries embedded per model call.
const BATCH: usize = 32;
/// Sources with something to file. Browsing is left out: there is too much of it, and the
/// reading queue and timesheets already use it by host and title.
const SOURCES: &str = "'ai-chat', 'ai-chat-tool', 'import', 'notes', 'shell-history', 'file-events', 'email', 'downloads', 'calendar', 'git'";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AutoTag {
    pub entry_id: i64,
    pub project: Option<String>,
    pub confidence: f64,
    pub model: String,
    pub at: i64,
    pub state: String,
    pub preview: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AutoTagPass {
    /// Entries embedded in this pass.
    pub embedded: usize,
    pub looked_at: usize,
    pub applied: usize,
    pub below: usize,
    /// Why the pass stopped early, if it did.
    pub stopped: Option<String>,
}

impl Record {
    fn tag_options(&self) -> Result<Vec<(i64, String)>> {
        self.read(|db| {
            let mut statement = db.prepare("SELECT id, name, root_paths, description FROM projects WHERE status IN ('active', 'proposed') ORDER BY id")?;
            statement
                .query_map([], |row| {
                    let roots: Vec<String> = serde_json::from_str(&row.get::<_, String>(2)?).unwrap_or_default();
                    let folders: Vec<String> = roots
                        .iter()
                        .filter_map(|root| std::path::Path::new(root).file_name().map(|name| name.to_string_lossy().into_owned()))
                        .collect();
                    let name: String = row.get(1)?;
                    // The user's own description says what the project is; discovery's doesn't.
                    let description: String = row.get(3)?;
                    let mut label = name;
                    if !description.is_empty() && !description.starts_with("Found by cortexOS") {
                        label = format!("{label}: {description}");
                    }
                    if !folders.is_empty() {
                        label = format!("{label} (folders {})", folders.join(", "));
                    }
                    Ok((row.get(0)?, label))
                })?
                .collect()
        })
    }

    /// Entries with substance and no embedding from `model` yet, newest first.
    fn unembedded(&self, model: &str, limit: usize) -> Result<Vec<(i64, String)>> {
        self.read(|db| {
            let mut statement = db.prepare(&format!(
                "SELECT e.id, substr(CAST(e.content AS TEXT), 1, {EXCERPT}) FROM entries e
                 WHERE e.tombstoned = 0 AND e.source IN ({SOURCES})
                   AND NOT EXISTS (SELECT 1 FROM embeddings v WHERE v.entry_id = e.id AND v.model = ?1)
                 ORDER BY e.occurred_at DESC LIMIT ?2"
            ))?;
            statement.query_map(params![model, limit as i64], |row| Ok((row.get(0)?, row.get::<_, Option<String>>(1)?.unwrap_or_default())))?.collect()
        })
    }

    /// Embeds up to `limit` entries in batches, asking `free` before each batch.
    pub fn embed_pass(&self, model: &str, limit: usize, free: &mut dyn FnMut() -> Option<String>) -> SourceResult<(usize, Option<String>)> {
        let mut done = 0;
        let pending = self.unembedded(model, limit)?;
        for batch in pending.chunks(BATCH) {
            if let Some(reason) = free() {
                return Ok((done, Some(reason)));
            }
            let texts: Vec<&str> = batch.iter().map(|(_, text)| text.as_str()).collect();
            // Outside the writer lock: the model call takes a moment.
            let vectors = crate::decider::embed(model, false, &texts)?;
            let mut writer = self.writer.lock().unwrap();
            let transaction = writer.transaction()?;
            for ((id, _), vector) in batch.iter().zip(&vectors) {
                transaction.execute(
                    "INSERT INTO embeddings (entry_id, model, vector) VALUES (?1, ?2, ?3)
                     ON CONFLICT(entry_id) DO UPDATE SET model = excluded.model, vector = excluded.vector",
                    params![id, model, crate::decider::quantize(vector)],
                )?;
            }
            transaction.commit()?;
            done += batch.len();
        }
        Ok((done, None))
    }

    /// Embeds what's new while the computer stays free, then files embedded entries without a
    /// project by similarity to each project: the average of what's already filed under it, plus
    /// its name and folders.
    pub fn auto_tag_pass(&self, now: i64, limit: usize, free: &mut dyn FnMut() -> Option<String>) -> SourceResult<AutoTagPass> {
        let mut pass = AutoTagPass::default();
        let Some(model) = self.local_model_name() else {
            pass.stopped = Some("no local model chosen".into());
            return Ok(pass);
        };
        let (embedded, stopped) = self.embed_pass(&model, limit, free)?;
        pass.embedded = embedded;
        pass.stopped = stopped;
        let projects = self.tag_options()?;
        if projects.is_empty() {
            pass.stopped.get_or_insert("no projects yet".into());
            return Ok(pass);
        }
        let labels: Vec<&str> = projects.iter().map(|(_, label)| label.as_str()).collect();
        let label_vectors = crate::decider::embed(&model, false, &labels)?;
        let vectors: Vec<(i64, Option<i64>, Vec<f32>)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT v.entry_id, COALESCE(e.project_id, (SELECT a.project_id FROM auto_tags a WHERE a.entry_id = e.id AND a.state = 'applied')),
                        v.vector, EXISTS (SELECT 1 FROM auto_tags a WHERE a.entry_id = e.id)
                 FROM embeddings v JOIN entries e ON e.id = v.entry_id WHERE v.model = ?1 AND e.tombstoned = 0",
            )?;
            statement
                .query_map([&model], |row| {
                    let decided: bool = row.get(3)?;
                    let project: Option<i64> = row.get(1)?;
                    // Entries already decided (filed or turned down) aren't asked again; -1 marks them.
                    Ok((row.get(0)?, if decided && project.is_none() { Some(-1) } else { project }, crate::decider::dequantize(&row.get::<_, Vec<u8>>(2)?)))
                })?
                .collect()
        })?;
        // Centroids: the project's label counts as three entries.
        let centroids: Vec<Vec<f32>> = projects
            .iter()
            .zip(&label_vectors)
            .map(|((id, _), label)| {
                let mut sum: Vec<f32> = label.iter().map(|v| v * 3.0).collect();
                for (_, project, vector) in &vectors {
                    if *project == Some(*id) {
                        for (total, value) in sum.iter_mut().zip(vector) {
                            *total += value;
                        }
                    }
                }
                sum
            })
            .collect();
        let mut writer = self.writer.lock().unwrap();
        let transaction = writer.transaction()?;
        for (entry_id, project, vector) in &vectors {
            if project.is_some() {
                continue;
            }
            pass.looked_at += 1;
            let similarities: Vec<f32> = centroids.iter().map(|centroid| crate::decider::cosine(vector, centroid)).collect();
            let decision = crate::decider::from_similarities(&similarities, Some(NONE_AT));
            let (best, confidence) = decision.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((projects.len(), 0.0));
            let filed = best < projects.len() && confidence >= APPLY_AT;
            if filed {
                pass.applied += 1;
            } else {
                pass.below += 1;
            }
            transaction.execute(
                "INSERT OR IGNORE INTO auto_tags (entry_id, project_id, confidence, model, at, state) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![entry_id, projects.get(best).map(|(id, _)| *id), confidence, model, now, if filed { "applied" } else { "below" }],
            )?;
        }
        transaction.commit()?;
        Ok(pass)
    }

    /// Reads the files and folders agent tool calls touched (their input, not their output) and
    /// keeps the project folder each one is in. Incremental: each call is read once.
    pub fn scan_tool_paths(&self) -> Result<usize> {
        let after: i64 = self.setting("entry_roots.scanned").ok().flatten().and_then(|value| value.parse().ok()).unwrap_or(0);
        let calls: Vec<(i64, String)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT id, substr(CAST(content AS TEXT), 1, 1200) FROM entries
                 WHERE source = 'ai-chat-tool' AND id > ?1 AND tombstoned = 0 ORDER BY id LIMIT 5000",
            )?;
            statement.query_map([after], |row| Ok((row.get(0)?, row.get::<_, Option<String>>(1)?.unwrap_or_default())))?.collect()
        })?;
        let Some(last) = calls.last().map(|(id, _)| *id) else { return Ok(0) };
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(std::path::PathBuf::from);
        let mut found = Vec::new();
        for (id, text) in calls {
            let input = text.split('\u{2192}').next().unwrap_or_default();
            if let Some(root) = mentioned_paths(input, home.as_deref()).iter().find_map(|path| project_root(path, home.as_deref())) {
                found.push((id, root.to_string_lossy().into_owned()));
            }
        }
        let mut writer = self.writer.lock().unwrap();
        let transaction = writer.transaction()?;
        for (id, root) in &found {
            transaction.execute("INSERT OR REPLACE INTO entry_roots (entry_id, root) VALUES (?1, ?2)", params![id, root])?;
        }
        transaction.execute(
            "INSERT INTO settings (key, value) VALUES ('entry_roots.scanned', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [last.to_string()],
        )?;
        transaction.commit()?;
        Ok(found.len())
    }

    /// Proposes projects for folders you keep working in. Returns the names created.
    pub fn discover_projects(&self) -> Result<Vec<String>> {
        self.scan_tool_paths()?;
        let folders: Vec<(String, i64, i64)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT cwd, sum(chat), sum(command) FROM (
                     SELECT cwd, 1 AS chat, 0 AS command FROM chat_folders
                     UNION ALL SELECT cwd, 0, 1 FROM shell_commands WHERE cwd IS NOT NULL AND cwd != ''
                     UNION ALL SELECT root, 0, 1 FROM entry_roots)
                 GROUP BY cwd",
            )?;
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect()
        })?;
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(std::path::PathBuf::from);
        let mut roots: std::collections::BTreeMap<String, (std::path::PathBuf, i64, i64)> = Default::default();
        for (folder, chats, commands) in folders {
            let Some(root) = project_root(std::path::Path::new(&folder), home.as_deref()) else { continue };
            let entry = roots.entry(normal(&root.to_string_lossy())).or_insert((root, 0, 0));
            entry.1 += chats;
            entry.2 += commands;
        }
        let existing: Vec<(String, Vec<String>)> = self.read(|db| {
            let mut statement = db.prepare("SELECT name, root_paths FROM projects")?;
            statement.query_map([], |row| Ok((row.get(0)?, serde_json::from_str(&row.get::<_, String>(1)?).unwrap_or_default())))?.collect()
        })?;
        let known: Vec<String> = existing.iter().flat_map(|(_, roots)| roots.iter().map(|root| normal(root))).collect();
        let mut names: Vec<String> = existing.iter().map(|(name, _)| name.to_lowercase()).collect();
        let mut created = Vec::new();
        for (key, (root, chats, commands)) in roots {
            let enough = chats >= 2 || commands >= 10 || chats * 3 + commands >= 8;
            if !enough || known.iter().any(|known| under(&key, known) || under(known, &key)) {
                continue;
            }
            let base = root.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| key.clone());
            let parent = root.parent().and_then(|parent| parent.file_name()).map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            let name = if names.contains(&base.to_lowercase()) { format!("{base} ({parent})") } else { base };
            if names.contains(&name.to_lowercase()) {
                continue;
            }
            let description = format!("Found by cortexOS: {chats} agent sessions and {commands} commands in this folder.");
            self.writer.lock().unwrap().execute(
                "INSERT OR IGNORE INTO projects (name, root_paths, status, description) VALUES (?1, ?2, 'proposed', ?3)",
                params![name, serde_json::json!([root.to_string_lossy()]).to_string(), description],
            )?;
            names.push(name.to_lowercase());
            created.push(name);
        }
        Ok(created)
    }

    /// Files chats, their tool calls and shell commands under the project whose folder they ran
    /// in. Certain, so no model is asked. Returns how many entries were tagged.
    pub fn folder_tags(&self, now: i64) -> Result<usize> {
        let projects: Vec<(i64, Vec<String>)> = self.read(|db| {
            let mut statement = db.prepare("SELECT id, root_paths FROM projects WHERE status IN ('active', 'proposed')")?;
            statement.query_map([], |row| Ok((row.get(0)?, serde_json::from_str::<Vec<String>>(&row.get::<_, String>(1)?).unwrap_or_default())))?.collect()
        })?;
        let roots: Vec<(i64, String)> = projects.into_iter().flat_map(|(id, roots)| roots.into_iter().map(move |root| (id, normal(&root)))).collect();
        if roots.is_empty() {
            return Ok(0);
        }
        let candidates: Vec<(i64, String)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT e.id, r.root FROM entries e JOIN entry_roots r ON r.entry_id = e.id
                 WHERE e.project_id IS NULL AND NOT EXISTS (SELECT 1 FROM auto_tags a WHERE a.entry_id = e.id)
                 UNION ALL
                 SELECT e.id, f.cwd FROM entries e JOIN chat_folders f ON f.entry_id = e.id
                 WHERE e.project_id IS NULL AND NOT EXISTS (SELECT 1 FROM auto_tags a WHERE a.entry_id = e.id)
                 UNION ALL
                 SELECT l.to_entry, f.cwd FROM links l JOIN chat_folders f ON f.entry_id = l.from_entry JOIN entries e ON e.id = l.to_entry
                 WHERE l.source = 'ai-chat-tool' AND e.project_id IS NULL AND NOT EXISTS (SELECT 1 FROM auto_tags a WHERE a.entry_id = e.id)
                 UNION ALL
                 SELECT e.id, s.cwd FROM entries e JOIN shell_commands s ON s.entry_id = e.id
                 WHERE e.project_id IS NULL AND s.cwd IS NOT NULL AND NOT EXISTS (SELECT 1 FROM auto_tags a WHERE a.entry_id = e.id)",
            )?;
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect()
        })?;
        let mut writer = self.writer.lock().unwrap();
        let transaction = writer.transaction()?;
        let mut tagged = 0;
        for (entry_id, cwd) in candidates {
            let cwd = normal(&cwd);
            let Some((project, _)) = roots.iter().filter(|(_, root)| under(&cwd, root)).max_by_key(|(_, root)| root.len()) else { continue };
            tagged += transaction.execute(
                "INSERT OR IGNORE INTO auto_tags (entry_id, project_id, confidence, model, at, state) VALUES (?1, ?2, 1.0, 'folder', ?3, 'applied')",
                params![entry_id, project, now],
            )?;
        }
        transaction.commit()?;
        Ok(tagged)
    }

    /// Recent auto-tags, newest first.
    pub fn auto_tags(&self, limit: u32) -> Result<Vec<AutoTag>> {
        self.read(|db| {
            let mut statement = db.prepare(
                "SELECT a.entry_id, p.name, a.confidence, a.model, a.at, a.state, substr(CAST(e.content AS TEXT), 1, 120)
                 FROM auto_tags a JOIN entries e ON e.id = a.entry_id LEFT JOIN projects p ON p.id = a.project_id
                 ORDER BY a.at DESC, a.entry_id DESC LIMIT ?1",
            )?;
            statement
                .query_map([limit], |row| {
                    Ok(AutoTag {
                        entry_id: row.get(0)?,
                        project: row.get(1)?,
                        confidence: row.get(2)?,
                        model: row.get(3)?,
                        at: row.get(4)?,
                        state: row.get(5)?,
                        preview: row.get::<_, Option<String>>(6)?.unwrap_or_default(),
                    })
                })?
                .collect()
        })
    }

    /// Undoes an applied tag; the entry is not asked about again.
    pub fn undo_auto_tag(&self, entry_id: i64) -> Result<bool> {
        Ok(self.writer.lock().unwrap().execute("UPDATE auto_tags SET state = 'undone' WHERE entry_id = ?1 AND state = 'applied'", [entry_id])? > 0)
    }

    /// The project an entry belongs to: its own, else an applied auto-tag.
    pub fn entry_project(&self, entry_id: i64) -> Result<Option<i64>> {
        self.read(|db| {
            db.query_row(
                "SELECT COALESCE(e.project_id, (SELECT a.project_id FROM auto_tags a WHERE a.entry_id = e.id AND a.state = 'applied'))
                 FROM entries e WHERE e.id = ?1",
                [entry_id],
                |row| row.get(0),
            )
        })
    }
}

/// Lowercased (paths are case-insensitive on Windows and macOS), forward slashes, no trailing slash.
fn normal(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

fn under(path: &str, root: &str) -> bool {
    path == root || path.strip_prefix(root).is_some_and(|rest| rest.starts_with('/'))
}

/// Absolute paths in a tool call's input: Windows (`C:\...`, `C:/...`), Git Bash (`/c/...`),
/// home-relative (`~/...`) and Unix home paths.
fn mentioned_paths(text: &str, home: Option<&std::path::Path>) -> Vec<std::path::PathBuf> {
    static PATHS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = PATHS.get_or_init(|| {
        regex::Regex::new(r#"(?:\b[A-Za-z]:[\\/]|/[a-z]/|~/|/home/|/Users/)[^\s"'`,;|&<>*?()\[\]{}]+"#).expect("valid pattern")
    });
    pattern
        .find_iter(&text.replace("\\\\", "\\"))
        .take(4)
        .filter_map(|found| {
            let path = found.as_str().trim_end_matches(['.', ':', '\\', '/']);
            if let Some(rest) = path.strip_prefix("~/") {
                return home.map(|home| home.join(rest));
            }
            let bytes = path.as_bytes();
            if cfg!(windows) && bytes.len() > 3 && bytes[0] == b'/' && bytes[2] == b'/' && bytes[1].is_ascii_lowercase() {
                return Some(std::path::PathBuf::from(format!("{}:/{}", (bytes[1] as char).to_ascii_uppercase(), &path[3..])));
            }
            Some(std::path::PathBuf::from(path))
        })
        .collect()
}

/// The project a working folder (or file) belongs to: its git root; otherwise, under home, the
/// top folder (`~/lowcord`); otherwise the folder itself. Only folders that exist on this
/// device count. Home, drives, standard and hidden folders, temporary and app-data folders never
/// do.
fn project_root(folder: &std::path::Path, home: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    let text = normal(&folder.to_string_lossy());
    if ["/temp/", "/tmp/", "/.claude/", "/appdata/", "/.cache/", "/node_modules", "/target/"].iter().any(|skip| format!("{text}/").contains(skip)) {
        return None;
    }
    // A file (or a file since deleted) counts by its folder.
    let folder = if folder.is_dir() { folder } else { folder.parent().filter(|parent| parent.is_dir())? };
    let git = folder.ancestors().take(8).find(|dir| dir.join(".git").exists() && Some(*dir) != home);
    let root = match (git, home) {
        (Some(git), _) => git.to_path_buf(),
        (None, Some(home)) if folder.starts_with(home) && folder != home => home.join(folder.strip_prefix(home).ok()?.components().next()?),
        _ => folder.to_path_buf(),
    };
    let depth = root.components().count();
    let name = root.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
    let standard = ["desktop", "documents", "downloads", "onedrive", "pictures", "music", "videos", "appdata", "bin", "src", "tmp", "scratch"];
    let at_home = home.is_some_and(|home| root == home || (root.parent() == Some(home) && (standard.contains(&name.as_str()) || name.starts_with('.'))));
    (depth >= 3 && !at_home).then_some(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribution, Entry, Tier};

    #[test]
    fn nothing_runs_without_a_local_model() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let pass = record.auto_tag_pass(1_000_000, 10, &mut || None).unwrap();
        assert_eq!(pass.stopped.as_deref(), Some("no local model chosen"));
    }

    #[test]
    fn tags_are_kept_beside_entries_and_undone() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        record.writer.lock().unwrap().execute("INSERT INTO projects (id, name, root_paths, status) VALUES (7, 'Harbour', '[]', 'active')", []).unwrap();
        let id = record.import(&[Entry { source: "import", source_ref: "n", kind: "note", default_tier: Tier::Authored, attribution: Attribution::default(), occurred_at: 999_000, content: "sensor calibration" }]).unwrap()[0];
        assert_eq!(record.unembedded("m", 10).unwrap().len(), 1);
        record.writer.lock().unwrap().execute("INSERT INTO auto_tags VALUES (?1, 7, 0.9, 'qwen3:1.7b', 1000000, 'applied')", [id]).unwrap();
        assert_eq!(record.entry_project(id).unwrap(), Some(7));
        let tags = record.auto_tags(10).unwrap();
        assert_eq!((tags[0].project.as_deref(), tags[0].state.as_str()), (Some("Harbour"), "applied"));
        assert!(record.undo_auto_tag(id).unwrap());
        assert_eq!(record.entry_project(id).unwrap(), None);
    }

    #[test]
    fn discovers_projects_and_files_by_folder() {
        // Not the system temp folder: discovery skips temporary folders on purpose.
        let base = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.test-folders"));
        std::fs::create_dir_all(base).unwrap();
        let directory = tempfile::Builder::new().tempdir_in(base).unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let harbour = directory.path().join("code").join("harbour");
        std::fs::create_dir_all(harbour.join(".git")).unwrap();
        std::fs::create_dir_all(harbour.join("src")).unwrap();
        let note = |text: &str| record.import(&[Entry { source: "ai-chat", source_ref: text, kind: "claude-code", default_tier: Tier::Authored, attribution: Attribution::default(), occurred_at: 999_000, content: text }]).unwrap()[0];
        let first = note("session one");
        let second = note("session two");
        let once = note("session elsewhere");
        {
            let writer = record.writer.lock().unwrap();
            // Two sessions in the repository (one in a subfolder) and one in a folder seen once.
            writer.execute("INSERT INTO chat_folders VALUES (?1, ?2)", params![first, harbour.display().to_string()]).unwrap();
            writer.execute("INSERT INTO chat_folders VALUES (?1, ?2)", params![second, harbour.join("src").display().to_string()]).unwrap();
            writer.execute("INSERT INTO chat_folders VALUES (?1, ?2)", params![once, directory.path().join("scratch").display().to_string()]).unwrap();
        }
        assert_eq!(record.discover_projects().unwrap(), vec!["harbour".to_owned()]);
        assert!(record.discover_projects().unwrap().is_empty(), "not proposed twice");
        assert_eq!(record.folder_tags(1_000_000).unwrap(), 2);
        let project = record.entry_project(first).unwrap();
        assert!(project.is_some());
        assert_eq!(record.entry_project(second).unwrap(), project);
        assert_eq!(record.entry_project(once).unwrap(), None);
        assert!(project_root(std::path::Path::new("C:/Users/me/AppData/Local/Temp/x"), None).is_none());
        // Tool calls name the files they touch.
        let paths = mentioned_paths(&format!("Edit · t1\n{{\"file_path\":\"{}\"}}", harbour.join("src").join("main.rs").display().to_string().replace('\\', "\\\\")), None);
        // Only home-folder and drive paths are mined (CI containers check out under /__w/).
        if cfg!(windows) || harbour.starts_with("/home") || harbour.starts_with("/Users") {
            assert_eq!(paths.first().and_then(|path| project_root(path, None)), Some(harbour.clone()));
        }
        assert_eq!(mentioned_paths("cd ~/lowcord && go build", Some(std::path::Path::new("/home/me"))), vec![std::path::PathBuf::from("/home/me/lowcord")]);
    }

    #[test]
    #[ignore = "needs a local Ollama with CORTEXOS_TEST_MODEL installed"]
    fn a_local_model_files_entries() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        record.set_setting("local_model.name", &std::env::var("CORTEXOS_TEST_MODEL").unwrap()).unwrap();
        record.writer.lock().unwrap().execute(
            "INSERT INTO projects (id, name, root_paths, status, description) VALUES (1, 'Harbour', '[\"C:/code/harbour\"]', 'active', 'boat depth sensor firmware and calibration'),
                                                                        (2, 'Thesis', '[\"C:/docs/thesis\"]', 'active', 'essay on tides, chapters and citations')", []).unwrap();
        let add = |at: i64, text: &str| {
            record.import(&[Entry { source: "import", source_ref: text, kind: "note", default_tier: Tier::Authored, attribution: Attribution::default(), occurred_at: at, content: text }]).unwrap()[0]
        };
        let firmware = add(999_000, "Flashed the new firmware to the boat's depth sensor; calibration offset is still 3 cm.");
        let tides = add(999_100, "Thesis chapter 3: rewrite the section on tidal ranges and cite the Fundy data.");
        let groceries = add(999_200, "Groceries: eggs, rice, olive oil.");
        let pass = record.auto_tag_pass(1_000_000, 10, &mut || None).unwrap();
        assert_eq!(pass.looked_at, 3, "{pass:?}");
        assert_eq!(record.entry_project(firmware).unwrap(), Some(1));
        assert_eq!(record.entry_project(tides).unwrap(), Some(2));
        assert_eq!(record.entry_project(groceries).unwrap(), None);
    }
}
