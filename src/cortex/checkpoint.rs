//! A run's progress, saved after planning and after every wave, so a run that was cancelled or
//! killed continues from its last finished subtask (`cortex-cli resume`, `/continue`) instead of
//! starting over. Deleted when the run succeeds; the newest five unfinished ones are kept.

use super::models::Config;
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
