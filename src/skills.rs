//! Synced skills. A skill is a folder with a `SKILL.md` (and any helper files). Each one is kept
//! in the record as an entry (source `skills`, kind `skill`, source_ref its name, content a JSON
//! bundle of its text files), so device sync carries it with its history, and deleting it
//! propagates like any other deletion. A skill downloaded on one device appears on the others.
//!
//! Agents that load skills from disk (Claude Code, Codex) still need a folder, so `sync` keeps the
//! record and those folders in step instead of leaving two copies to drift. It cannot loop:
//! - a local skill whose bundle the record has never seen is imported and becomes the latest;
//! - a local skill the record already knows but is not the latest is stale and is replaced;
//! - a skill in the record that is missing locally is installed.
//!
//! Agents that can call tools read skills straight from the record (`skills`, `skill`).
//! Only text files are kept (up to 256 KiB each, 2 MiB a skill). Files are stored as they are:
//! skills are the user's own files going to the user's own devices.

use crate::{Attribution, Entry, Record, Tier};
use rusqlite::{Result, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

const MAX_FILE: u64 = 256 * 1024;
const MAX_TOTAL: usize = 2 * 1024 * 1024;
const MAX_FILES: usize = 64;
/// Installed by `agent install`, per device; never synced.
const RESERVED: &[&str] = &["cortexos"];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Bundle {
    pub name: String,
    pub description: String,
    /// Relative path (forward slashes) to text content.
    pub files: BTreeMap<String, String>,
}

impl Bundle {
    pub fn json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
    pub fn hash(&self) -> [u8; 32] {
        Sha256::digest(self.json().as_bytes()).into()
    }
}

pub struct SkillDir {
    pub agent: &'static str,
    pub path: PathBuf,
}

/// Skill folders of the agents that load skills from disk, when that agent is set up here.
pub fn default_dirs(home: &Path) -> Vec<SkillDir> {
    [("claude-code", ".claude/skills"), ("codex", ".codex/skills"), ("agents", ".agents/skills")]
        .into_iter()
        .map(|(agent, rel)| SkillDir { agent, path: home.join(rel) })
        .filter(|dir| dir.path.is_dir())
        .collect()
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && !name.starts_with('.') && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
}

/// A relative path that stays inside the skill folder and touches no hidden or tool folders.
fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && Path::new(path).components().all(|c| matches!(c, Component::Normal(part) if !part.to_string_lossy().starts_with('.')))
}

fn description_of(skill_md: &str) -> String {
    let body = skill_md.strip_prefix("---").unwrap_or_default();
    let header = body.split("\n---").next().unwrap_or_default();
    let mut lines = header.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some(rest) = line.strip_prefix("description:") {
            let mut text = rest.trim().trim_matches(['"', '\'']).to_owned();
            if matches!(text.as_str(), ">" | "|" | ">-" | "|-" | ">+" | "|+") {
                text.clear();
            }
            // Folded values continue on indented lines.
            while let Some(next) = lines.peek().filter(|l| l.starts_with(' ') || l.starts_with('\t')) {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(next.trim());
                lines.next();
            }
            return text.chars().take(600).collect();
        }
    }
    String::new()
}

fn collect(dir: &Path, root: &Path, files: &mut BTreeMap<String, String>, total: &mut usize) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = read.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "node_modules" || name == "__pycache__" || name == "target" {
            continue;
        }
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_symlink() {
            continue;
        } else if kind.is_dir() {
            collect(&path, root, files, total);
        } else if kind.is_file() && files.len() < MAX_FILES && entry.metadata().is_ok_and(|m| m.len() <= MAX_FILE)
            && let Ok(text) = std::fs::read_to_string(&path)
            && *total + text.len() <= MAX_TOTAL
        {
            *total += text.len();
            let relative = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            files.insert(relative, text);
        }
    }
}

/// Reads one skill folder. `None` without a `SKILL.md` or with an unusable name.
pub fn read_folder(dir: &Path) -> Option<Bundle> {
    let name = dir.file_name()?.to_string_lossy().into_owned();
    if !valid_name(&name) || RESERVED.contains(&name.as_str()) {
        return None;
    }
    let mut files = BTreeMap::new();
    collect(dir, dir, &mut files, &mut 0);
    let description = description_of(files.get("SKILL.md")?);
    Some(Bundle { name, description, files })
}

/// Writes a bundle as `<root>/<name>`, replacing what is there in two renames so an agent never
/// sees a half-written skill.
pub fn write_folder(root: &Path, bundle: &Bundle) -> std::io::Result<()> {
    if !valid_name(&bundle.name) || !bundle.files.contains_key("SKILL.md") {
        return Err(std::io::Error::other("not a usable skill"));
    }
    let staging = root.join(format!(".cortexos-new-{}", bundle.name));
    let _ = std::fs::remove_dir_all(&staging);
    for (relative, text) in &bundle.files {
        if !safe_relative(relative) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(std::io::Error::other(format!("unsafe path {relative}")));
        }
        let target = staging.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(target, text)?;
    }
    let target = root.join(&bundle.name);
    let old = root.join(format!(".cortexos-old-{}", bundle.name));
    let _ = std::fs::remove_dir_all(&old);
    if target.exists() {
        std::fs::rename(&target, &old)?;
    }
    std::fs::rename(&staging, &target)?;
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

#[derive(Debug, Default, Serialize)]
pub struct SyncReport {
    pub imported: Vec<String>,
    pub installed: Vec<String>,
    pub updated: Vec<String>,
    pub problems: Vec<String>,
}

pub struct Row {
    pub entry_id: i64,
    pub at: i64,
    pub device: Option<String>,
    pub bundle: Bundle,
}

impl Record {
    /// The newest version of every skill, by name.
    pub fn skills(&self) -> Result<Vec<Row>> {
        let rows: Vec<(i64, i64, Option<String>, String)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT id, occurred_at, device, CAST(content AS TEXT) FROM entries
                 WHERE source = 'skills' AND kind = 'skill' AND tombstoned = 0 ORDER BY occurred_at DESC, id DESC",
            )?;
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?.collect()
        })?;
        let mut seen = std::collections::HashSet::new();
        Ok(rows
            .into_iter()
            .filter_map(|(entry_id, at, device, text)| {
                let bundle: Bundle = serde_json::from_str(&text).ok()?;
                seen.insert(bundle.name.clone()).then_some(Row { entry_id, at, device, bundle })
            })
            .collect())
    }

    pub fn skill(&self, name: &str) -> Result<Option<Row>> {
        Ok(self.skills()?.into_iter().find(|row| row.bundle.name == name))
    }

    fn skill_known(&self, hash: &[u8; 32]) -> Result<bool> {
        self.read(|db| db.query_row("SELECT EXISTS(SELECT 1 FROM entries WHERE source = 'skills' AND content_hash = ?1 AND tombstoned = 0)", [hash.as_slice()], |row| row.get(0)))
    }

    /// Stores a skill version. Returns its entry id, or `None` when the record already has it.
    pub fn skill_import(&self, bundle: &Bundle, now: i64) -> std::result::Result<Option<i64>, String> {
        if !valid_name(&bundle.name) || !bundle.files.contains_key("SKILL.md") {
            return Err("not a usable skill".into());
        }
        if self.skill_known(&bundle.hash()).map_err(|e| e.to_string())? {
            return Ok(None);
        }
        let json = bundle.json();
        let ids = self
            .import(&[Entry { source: "skills", source_ref: &bundle.name, kind: "skill", default_tier: Tier::Authored, attribution: Attribution::default(), occurred_at: now, content: &json }])
            .map_err(|e| e.to_string())?;
        Ok(ids.first().copied())
    }

    /// Removes a skill everywhere: the record's copies are deleted and the deletion syncs.
    pub fn skill_remove(&self, name: &str) -> Result<usize> {
        self.writer.lock().unwrap().execute("UPDATE entries SET tombstoned = 1 WHERE source = 'skills' AND kind = 'skill' AND source_ref = ?1 AND tombstoned = 0", [name])
    }

    /// Brings the record and the skill folders in step (see the module notes). `apply` false
    /// reports what would change and writes nothing.
    pub fn skills_sync(&self, dirs: &[SkillDir], now: i64, apply: bool) -> SyncReport {
        let mut report = SyncReport::default();
        if self.source_paused("skills").unwrap_or(false) {
            report.problems.push("skills sync is paused".into());
            return report;
        }
        // 1. Local skills the record has not seen become the newest version.
        for dir in dirs {
            let Ok(read) = std::fs::read_dir(&dir.path) else { continue };
            let mut folders: Vec<PathBuf> = read.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            folders.sort();
            for folder in folders {
                let Some(bundle) = read_folder(&folder) else { continue };
                match self.skill_known(&bundle.hash()) {
                    Ok(true) => {}
                    Ok(false) => {
                        if !apply {
                            report.imported.push(format!("{} (from {})", bundle.name, dir.agent));
                        } else {
                            match self.skill_import(&bundle, now) {
                                Ok(Some(_)) => report.imported.push(format!("{} (from {})", bundle.name, dir.agent)),
                                Ok(None) => {}
                                Err(error) => report.problems.push(format!("{}: {error}", bundle.name)),
                            }
                        }
                    }
                    Err(error) => report.problems.push(error.to_string()),
                }
            }
        }
        // 2. Every folder gets the newest version of every skill.
        let latest = match self.skills() {
            Ok(rows) => rows,
            Err(error) => {
                report.problems.push(error.to_string());
                return report;
            }
        };
        for dir in dirs {
            for row in &latest {
                let local = read_folder(&dir.path.join(&row.bundle.name));
                if local.as_ref().is_some_and(|l| l.hash() == row.bundle.hash()) {
                    continue;
                }
                // Not applying: an unseen local edit is not yet the latest, so do not call it stale.
                if !apply {
                    if local.is_none() { report.installed.push(format!("{} → {}", row.bundle.name, dir.agent)); }
                    continue;
                }
                match write_folder(&dir.path, &row.bundle) {
                    Ok(()) if local.is_none() => report.installed.push(format!("{} → {}", row.bundle.name, dir.agent)),
                    Ok(()) => report.updated.push(format!("{} → {}", row.bundle.name, dir.agent)),
                    Err(error) => report.problems.push(format!("{} → {}: {error}", row.bundle.name, dir.agent)),
                }
            }
        }
        report
    }

    /// Compact list for agents: name, description, size, where it came from.
    pub fn skills_listing(&self, query: Option<&str>, limit: usize) -> Result<Value> {
        let words: Vec<String> = query.unwrap_or_default().to_lowercase().split_whitespace().map(str::to_owned).collect();
        let rows = self.skills()?;
        let list: Vec<Value> = rows
            .iter()
            .filter(|row| {
                let haystack = format!("{} {}", row.bundle.name, row.bundle.description).to_lowercase();
                words.iter().all(|word| haystack.contains(word))
            })
            .take(limit)
            .map(|row| json!({"name": row.bundle.name, "description": row.bundle.description, "files": row.bundle.files.len(),
                              "bytes": row.bundle.files.values().map(String::len).sum::<usize>(), "updated": row.at, "from_device": row.device}))
            .collect();
        Ok(json!({"skills": list, "total": rows.len()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(root: &Path, name: &str, description: &str, body: &str) {
        let dir = root.join(name);
        std::fs::create_dir_all(dir.join("scripts")).unwrap();
        std::fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\ndescription: {description}\n---\n{body}\n")).unwrap();
        std::fs::write(dir.join("scripts/run.sh"), "echo hi\n").unwrap();
    }

    fn device(label: &str) -> (tempfile::TempDir, Record, PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let skills = directory.path().join("home").join(".claude").join("skills");
        std::fs::create_dir_all(&skills).unwrap();
        let _ = label;
        (directory, record, skills)
    }

    #[test]
    fn a_downloaded_skill_is_imported_and_another_device_receives_it() {
        let (_a, first, first_dir) = device("laptop");
        let (_b, second, second_dir) = device("desktop");
        skill(&first_dir, "pdf-tools", "Fill and read PDFs", "Use pypdf.");
        let dirs = |p: &Path| vec![SkillDir { agent: "claude-code", path: p.to_path_buf() }];
        let report = first.skills_sync(&dirs(&first_dir), 100, true);
        assert_eq!(report.imported, vec!["pdf-tools (from claude-code)".to_owned()], "{report:?}");
        let row = first.skill("pdf-tools").unwrap().unwrap();
        assert_eq!(row.bundle.description, "Fill and read PDFs");
        assert!(row.bundle.files.contains_key("scripts/run.sh"));
        // Device sync carries the entry; here, the same bundle is imported into the other record.
        second.skill_import(&row.bundle, 101).unwrap();
        let report = second.skills_sync(&dirs(&second_dir), 102, true);
        assert_eq!(report.installed, vec!["pdf-tools → claude-code".to_owned()], "{report:?}");
        assert_eq!(std::fs::read_to_string(second_dir.join("pdf-tools/scripts/run.sh")).unwrap(), "echo hi\n");
        // Nothing left to do on either side.
        let again = second.skills_sync(&dirs(&second_dir), 103, true);
        assert!(again.imported.is_empty() && again.installed.is_empty() && again.updated.is_empty(), "{again:?}");
    }

    #[test]
    fn a_stale_local_copy_is_replaced_by_the_newest_and_a_new_local_edit_wins() {
        let (_a, record, dir) = device("laptop");
        let dirs = vec![SkillDir { agent: "claude-code", path: dir.clone() }];
        skill(&dir, "notes", "Take notes", "v1");
        record.skills_sync(&dirs, 10, true);
        // Another device publishes v2 (arrives in the record).
        let mut v2 = read_folder(&dir.join("notes")).unwrap();
        v2.files.insert("SKILL.md".into(), "---\nname: notes\ndescription: Take better notes\n---\nv2\n".into());
        record.skill_import(&v2, 20).unwrap();
        let report = record.skills_sync(&dirs, 30, true);
        assert_eq!(report.updated, vec!["notes → claude-code".to_owned()], "{report:?}");
        assert!(std::fs::read_to_string(dir.join("notes/SKILL.md")).unwrap().contains("v2"));
        // The user edits locally: that edit is new to the record, so it becomes the newest.
        std::fs::write(dir.join("notes/SKILL.md"), "---\nname: notes\ndescription: Mine\n---\nv3\n").unwrap();
        let report = record.skills_sync(&dirs, 40, true);
        assert_eq!(report.imported.len(), 1, "{report:?}");
        assert_eq!(record.skill("notes").unwrap().unwrap().bundle.description, "Mine");
        // History is kept: the older versions are still entries.
        let count: i64 = record.read(|db| db.query_row("SELECT count(*) FROM entries WHERE source = 'skills'", [], |r| r.get(0))).unwrap();
        assert_eq!(count, 3);
    }

    #[test]
    fn removal_unsafe_paths_reserved_names_and_dry_runs_are_handled() {
        let (_a, record, dir) = device("laptop");
        let dirs = vec![SkillDir { agent: "claude-code", path: dir.clone() }];
        skill(&dir, "cortexos", "installed by agent install", "x");
        skill(&dir, "keep", "Keep me", "x");
        let plan = record.skills_sync(&dirs, 1, false);
        assert_eq!(plan.imported, vec!["keep (from claude-code)".to_owned()]);
        assert!(record.skills().unwrap().is_empty(), "a dry run stores nothing");
        record.skills_sync(&dirs, 2, true);
        assert_eq!(record.skills().unwrap().len(), 1, "cortexos itself is never synced");
        assert_eq!(record.skill_remove("keep").unwrap(), 1);
        assert!(record.skills().unwrap().is_empty());

        let mut evil = Bundle { name: "evil".into(), description: String::new(), files: BTreeMap::new() };
        evil.files.insert("SKILL.md".into(), "---\ndescription: x\n---\n".into());
        evil.files.insert("../../escape.txt".into(), "no".into());
        assert!(write_folder(&dir, &evil).is_err());
        assert!(!dir.parent().unwrap().join("escape.txt").exists());
        assert!(!dir.join("evil").exists() && !dir.join(".cortexos-new-evil").exists());
        assert!(!valid_name("../x") && !valid_name(".hidden") && valid_name("pdf-tools"));
    }

    #[test]
    fn descriptions_and_listings_read_folded_frontmatter() {
        assert_eq!(description_of("---\nname: a\ndescription: >\n  Does a\n  thing\nother: 1\n---\n"), "Does a thing");
        assert_eq!(description_of("---\ndescription: \"Quoted one\"\n---\n"), "Quoted one");
        let (_a, record, dir) = device("laptop");
        skill(&dir, "alpha", "Handles Alpha work", "x");
        skill(&dir, "beta", "Handles Beta work", "x");
        record.skills_sync(&[SkillDir { agent: "agents", path: dir }], 5, true);
        let list = record.skills_listing(Some("beta"), 10).unwrap();
        assert_eq!(list["skills"].as_array().unwrap().len(), 1, "{list}");
        assert_eq!(list["total"], 2);
    }
}
