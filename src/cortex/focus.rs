//! Context diet: before an agent reads anything, rank which files matter for the task, so it opens
//! a handful instead of scanning the repository. Ranking uses only git and the task's words (no
//! model call, no tokens): file names and paths that match the task's words, files whose text
//! contains the task's identifiers, and files changed in the last month.
//! Limit: a keyword match is a guess. The prompt says "start with these" and never "only these".

use std::path::Path;
use std::process::Command;

const STOP: [&str; 24] = ["the", "and", "for", "with", "that", "this", "from", "into", "add", "fix", "make", "use", "all", "not", "are", "should", "would", "when", "then", "also", "have", "will", "any", "can"];
const SKIP_DIRS: [&str; 6] = ["node_modules/", "target/", "vendor/", "dist/", ".git/", "build/"];
const SKIP_EXT: [&str; 12] = ["png", "jpg", "jpeg", "gif", "svg", "ico", "lock", "woff", "woff2", "pdf", "zip", "gz"];

fn git(cwd: &Path, args: &[&str]) -> String {
    Command::new("git").current_dir(cwd).args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// (all keywords, identifier-like keywords worth searching file contents for)
fn keywords(task: &str) -> (Vec<String>, Vec<String>) {
    let (mut all, mut idents) = (Vec::new(), Vec::new());
    for raw in task.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.' || c == '-' || c == '/')) {
        let word = raw.trim_matches(|c| c == '.' || c == '-' || c == '/');
        if word.len() < 3 {
            continue;
        }
        let lower = word.to_lowercase();
        if STOP.contains(&lower.as_str()) {
            continue;
        }
        let ident = word.contains('_') || word.contains('.') || word.chars().skip(1).any(char::is_uppercase);
        if ident && word.len() >= 4 && !idents.contains(&lower) {
            idents.push(lower.clone());
        }
        if !all.contains(&lower) {
            all.push(lower);
        }
    }
    (all, idents)
}

/// The files most likely to matter, best first.
pub fn files(cwd: &Path, task: &str, limit: usize) -> Vec<String> {
    let listing = git(cwd, &["ls-files"]);
    let paths: Vec<&str> = listing.lines().filter(|p| !SKIP_DIRS.iter().any(|d| p.contains(d)) && !SKIP_EXT.iter().any(|e| p.rsplit('.').next() == Some(*e))).take(5000).collect();
    if paths.is_empty() {
        return vec![];
    }
    let (words, idents) = keywords(task);
    let mut score: std::collections::HashMap<&str, i64> = std::collections::HashMap::new();
    for path in &paths {
        let lower = path.to_lowercase();
        let name = lower.rsplit('/').next().unwrap_or(&lower);
        let stem = name.split('.').next().unwrap_or(name);
        for w in &words {
            let s = if stem == w { 6 } else if name.contains(w.as_str()) { 3 } else if lower.contains(w.as_str()) { 1 } else { 0 };
            if s > 0 {
                *score.entry(path).or_default() += s;
            }
        }
    }
    for ident in idents.iter().take(3) {
        for hit in git(cwd, &["grep", "-l", "-i", "-I", "-F", ident]).lines() {
            if let Some(path) = paths.iter().find(|p| **p == hit) {
                *score.entry(path).or_default() += 4;
            }
        }
    }
    if !score.is_empty() {
        for recent in git(cwd, &["log", "--since=30.days", "--name-only", "--pretty=format:"]).lines() {
            if let Some(s) = score.get_mut(recent) {
                *s += 1;
            }
        }
    }
    let mut ranked: Vec<(&str, i64)> = score.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    ranked.into_iter().take(limit).map(|(p, _)| p.to_owned()).collect()
}

/// A short block for the prompt, or empty when nothing stands out.
pub fn note(cwd: &Path, task: &str) -> String {
    let found = files(cwd, task, 8);
    if found.is_empty() {
        return String::new();
    }
    format!("# Likely relevant files (a guess from the task's words: start here, look elsewhere only if needed)\n{}", found.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_matching_the_task_rank_first() {
        let dir = tempfile::tempdir().unwrap();
        let sh = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(dir.path()).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap().status.success());
        sh(&["init", "-q"]);
        std::fs::create_dir_all(dir.path().join("src/auth")).unwrap();
        std::fs::write(dir.path().join("src/auth/session.rs"), "fn refresh_token() {}").unwrap();
        std::fs::write(dir.path().join("src/billing.rs"), "fn charge() {}").unwrap();
        std::fs::write(dir.path().join("src/other.rs"), "fn call() { refresh_token(); }").unwrap();
        std::fs::write(dir.path().join("logo.png"), "x").unwrap();
        sh(&["add", "."]);
        sh(&["commit", "-qm", "init"]);
        let found = files(dir.path(), "fix refresh_token expiry in the session code", 3);
        assert_eq!(found[0], "src/auth/session.rs", "{found:?}");
        assert!(found.contains(&"src/other.rs".to_owned()), "a file that uses the identifier is included");
        assert!(!found.contains(&"src/billing.rs".to_owned()) && !found.contains(&"logo.png".to_owned()));
        assert!(note(dir.path(), "nothing matches zzzz").is_empty());
    }
}
