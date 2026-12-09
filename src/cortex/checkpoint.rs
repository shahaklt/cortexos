//! A run's progress, saved after planning and after every wave, so a run that was cancelled or
//! killed continues from its last finished subtask (`cortex-cli resume`, `/continue`) instead of
//! starting over. Deleted when the run succeeds; the newest five unfinished ones are kept.

use super::models::Config;
use crate::{Attribution, Entry, Record, Tier};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SubSave {
    pub id: String,
    pub task: String,
    pub files: Vec<String>,
    pub deps: Vec<String>,
    pub level: u8,
    pub edits: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Checkpoint {
    pub run: i64,
    pub task: String,
    pub cwd: String,
    pub level: u8,
    pub subs: Vec<SubSave>,
    /// Answers of the subtasks that finished.
    pub done: HashMap<String, String>,
    /// When it was saved, and the key shared across devices.
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub key: String,
}

fn dir() -> Option<PathBuf> {
    Config::path().ok().map(|p| p.with_file_name("runs"))
}

pub fn save(cp: &Checkpoint) {
    if let Some(dir) = dir() {
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join(format!("{}.json", cp.run));
        if let Ok(text) = serde_json::to_string(cp) {
            let _ = std::fs::write(file.with_extension("tmp"), text).and_then(|_| std::fs::rename(file.with_extension("tmp"), file));
        }
        // Keep the newest five.
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect()).unwrap_or_default();
        files.sort_by_key(|p| p.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0));
        while files.len() > 5 {
            let _ = std::fs::remove_file(files.remove(0));
        }
    }
}

pub fn remove(run: i64) {
    if let Some(dir) = dir() {
        let _ = std::fs::remove_file(dir.join(format!("{run}.json")));
    }
}

pub fn latest() -> Option<Checkpoint> {
    let dir = dir()?;
    let mut best: Option<(i64, PathBuf)> = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if let Some(n) = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<i64>().ok()).filter(|_| path.extension().is_some_and(|e| e == "json")) {
            if best.as_ref().is_none_or(|(b, _)| n > *b) {
                best = Some((n, path));
            }
        }
    }
    serde_json::from_str(&std::fs::read_to_string(best?.1).ok()?).ok()
}

/// Checkpoints travel with the record, so a run started on one device can be continued on another.
/// They are stored as entries of source `skills` and kind `run-checkpoint` (the skills sync and
/// every brief already leave that source alone); the folder it ran in may differ per device, so
/// a resume uses the current folder when the saved one is missing.
impl Record {
    pub fn run_checkpoint_put(&self, cp: &Checkpoint) {
        let Ok(json) = serde_json::to_string(cp) else { return };
        let _ = self.writer.lock().unwrap().execute("UPDATE entries SET tombstoned = 1 WHERE source = 'skills' AND kind = 'run-checkpoint' AND source_ref = ?1 AND tombstoned = 0", [&cp.key]);
        let _ = self.import(&[Entry { source: "skills", source_ref: &cp.key, kind: "run-checkpoint", default_tier: Tier::Authored, attribution: Attribution::default(), occurred_at: cp.at, content: &json }]);
    }

    pub fn run_checkpoint_done(&self, key: &str) {
        let _ = self.writer.lock().unwrap().execute("UPDATE entries SET tombstoned = 1 WHERE source = 'skills' AND kind = 'run-checkpoint' AND source_ref = ?1 AND tombstoned = 0", [key]);
    }

    pub fn run_checkpoint_latest(&self) -> Option<Checkpoint> {
        let text: String = self.read(|db| db.query_row("SELECT CAST(content AS TEXT) FROM entries WHERE source = 'skills' AND kind = 'run-checkpoint' AND tombstoned = 0 ORDER BY occurred_at DESC, id DESC LIMIT 1", [], |r| r.get(0))).ok()?;
        serde_json::from_str(&text).ok()
    }
}

/// The newest unfinished run from this device's files or from the record (other devices).
pub fn newest(record: &Record) -> Option<Checkpoint> {
    [latest(), record.run_checkpoint_latest()].into_iter().flatten().max_by_key(|c| c.at)
}
