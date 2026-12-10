//! Per-project rules: a `.cortex.json` in the project (or any folder above it) changes how
//! cortex-cli behaves there. Example:
//!   {"permission":"plan","mode":"eco","model":"claude-haiku","never_edit":["vendor/","*.lock"],
//!    "test_command":"make test","test_gate":true,"notes":"Use tabs. Run migrations by hand."}

use super::models::Config;
use regex::Regex;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Deserialize, Default, Debug)]
#[serde(default)]
pub struct Rules {
    pub permission: Option<String>,
    pub approval: Option<String>,
    pub mode: Option<String>,
    pub model: Option<String>,
    pub test_command: Option<String>,
    pub test_gate: Option<bool>,
    pub isolate: Option<bool>,
    /// Reply style for agents here: full, lite or off. Overrides the global `/terse` setting.
    pub output_style: Option<String>,
    pub never_edit: Vec<String>,
    pub notes: String,
}

pub fn load(cwd: &Path) -> Option<(Rules, PathBuf)> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    for dir in cwd.ancestors() {
        let file = dir.join(".cortex.json");
        if let Ok(text) = std::fs::read_to_string(&file) {
            return serde_json::from_str(&text).ok().map(|r| (r, file));
        }
        if dir.join(".git").exists() || Some(dir.to_path_buf()) == home {
            break;
        }
    }
    None
}

pub fn apply(rules: &Rules, config: &mut Config) {
    if let Some(p) = rules.permission.as_ref().filter(|p| matches!(p.as_str(), "plan" | "acceptEdits")) {
        config.set_approval(p);
    }
    if let Some(a) = &rules.approval {
        config.set_approval(a);
    }
    if let Some(m) = rules.mode.as_ref().filter(|m| matches!(m.as_str(), "eco" | "balanced" | "max")) {
        config.mode = m.clone();
    }
    if let Some(m) = rules.model.as_ref().filter(|m| config.models.iter().any(|x| &x.id == *m)) {
        config.pinned = Some(m.clone());
    }
    if let Some(g) = rules.test_gate {
        config.test_gate = g;
    }
    if let Some(i) = rules.isolate {
        config.isolate = i;
    }
    if let Some(style) = rules.output_style.as_ref().filter(|s| super::lean::is_style(s)) {
        config.output_style = style.trim().to_ascii_lowercase();
    }
    config.test_command = rules.test_command.clone();
}

/// Text for every agent's prompt.
pub fn context(rules: &Rules) -> String {
    let mut out = String::new();
    if !rules.never_edit.is_empty() {
        out.push_str(&format!("# Project rules\nNever edit: {}\n", rules.never_edit.join(", ")));
    }
    if !rules.notes.trim().is_empty() {
        out.push_str(&format!("{}\n", rules.notes.trim()));
    }
    out.trim().to_owned()
}

fn matches(pattern: &str, path: &str) -> bool {
    let pattern = pattern.trim_start_matches("./");
    if !pattern.contains('*') {
        return path == pattern.trim_end_matches('/') || path.starts_with(&format!("{}/", pattern.trim_end_matches('/')));
    }
    let escaped = regex::escape(pattern).replace(r"\*\*", ".*").replace(r"\*", "[^/]*");
    Regex::new(&format!("^(.*/)?{escaped}$")).is_ok_and(|re| re.is_match(path))
}

/// Which of the changed files the rules forbid editing.
pub fn violations(rules: &Rules, changed: &[String]) -> Vec<String> {
    changed.iter().filter(|f| rules.never_edit.iter().any(|p| matches(p, f))).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_paths_match_folders_files_and_globs() {
        let rules = Rules { never_edit: vec!["vendor/".into(), "*.lock".into(), "src/gen/**".into()], ..Default::default() };
        let changed: Vec<String> = ["vendor/a/b.rs", "Cargo.lock", "web/yarn.lock", "src/gen/x/y.rs", "src/main.rs", "vendored.rs"].iter().map(|s| s.to_string()).collect();
        assert_eq!(violations(&rules, &changed), vec!["vendor/a/b.rs", "Cargo.lock", "web/yarn.lock", "src/gen/x/y.rs"]);
    }

    #[test]
    fn rules_load_from_a_parent_folder_and_change_the_config() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".cortex.json"), r#"{"permission":"plan","mode":"eco","test_gate":false,"test_command":"make test","notes":"Use tabs."}"#).unwrap();
        let sub = dir.path().join("a/b");
        std::fs::create_dir_all(&sub).unwrap();
        let (rules, _) = load(&sub).expect("found above");
        let mut config = Config::default();
        apply(&rules, &mut config);
        assert_eq!((config.permission.as_str(), config.mode.as_str(), config.test_gate, config.test_command.as_deref()), ("plan", "eco", false, Some("make test")));
        assert_eq!(context(&rules), "Use tabs.");
    }
}
