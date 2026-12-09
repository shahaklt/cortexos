//! Checks after editing agents finish: the project's tests (one fix attempt if they fail) and a
//! review of the diff for secrets, debug leftovers and, when a local model is available, bugs.

use super::models::Config;
use regex::Regex;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The command that runs this project's tests, if it has an obvious one.
pub fn detect(cwd: &Path) -> Option<Vec<String>> {
    let has = |f: &str| cwd.join(f).is_file();
    let v = |a: &[&str]| Some(a.iter().map(|s| s.to_string()).collect());
    if has("Cargo.toml") {
        v(&["cargo", "test", "--quiet"])
    } else if std::fs::read_to_string(cwd.join("package.json")).is_ok_and(|t| t.contains("\"test\"") && !t.contains("no test specified")) {
        v(&["npm", "test", "--silent"])
    } else if has("go.mod") {
        v(&["go", "test", "./..."])
    } else if has("pytest.ini") || has("pyproject.toml") {
        v(&["python3", "-m", "pytest", "-q", "-x"])
    } else {
        None
    }
}

/// Runs a command, giving up after `timeout` or when `cancel` is set.
/// Returns (passed, the last 1500 characters of its output).
pub fn run(command: &mut Command, timeout: Duration, cancel: &AtomicBool) -> (bool, String) {
    let Ok(log) = tempfile::tempfile() else { return (false, "no temp file".into()) };
    let (Ok(mut reader), Ok(err)) = (log.try_clone(), log.try_clone()) else { return (false, "no temp file".into()) };
    let Ok(mut child) = command.stdin(Stdio::null()).stdout(log).stderr(err).spawn() else { return (false, "could not start".into()) };
    let start = Instant::now();
    let passed = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if start.elapsed() < timeout && !cancel.load(Ordering::Relaxed) => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let mut text = String::new();
    let _ = reader.seek(SeekFrom::Start(0));
    let _ = reader.read_to_string(&mut text);
    (passed, text.chars().rev().take(1500).collect::<Vec<_>>().into_iter().rev().collect())
}

/// The test command to use: the project's rule, else what its files suggest.
pub fn test_command(config: &Config, cwd: &Path) -> Option<Command> {
    if let Some(line) = &config.test_command {
        let mut c = Command::new(if cfg!(windows) { "cmd" } else { "sh" });
        c.args([if cfg!(windows) { "/C" } else { "-c" }, line]).current_dir(cwd);
        return Some(c);
    }
    let argv = detect(cwd)?;
    let mut c = Command::new(&argv[0]);
    c.args(&argv[1..]).current_dir(cwd);
    Some(c)
}

pub fn git(cwd: &Path, args: &[&str]) -> String {
    Command::new("git").current_dir(cwd).args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// Files with changes (including untracked), as `git status --porcelain` lists them.
pub fn changed_files(cwd: &Path) -> Vec<String> {
    git(cwd, &["status", "--porcelain"]).lines().filter_map(|l| l.get(3..)).map(|p| p.rsplit(" -> ").next().unwrap_or(p).trim_matches('"').to_owned()).collect()
}

/// Problems visible in the added lines of a unified diff: secrets and debug leftovers.
pub fn scan_diff(diff: &str) -> Vec<String> {
    let secret = Regex::new(r#"(?i)((api[_-]?key|secret|token|passw(or)?d)\s*[:=]\s*["'][A-Za-z0-9_\-/+=]{16,}["']|AKIA[0-9A-Z]{16}|-----BEGIN [A-Z ]*PRIVATE KEY-----|gh[pousr]_[A-Za-z0-9]{30,})"#).unwrap();
    let debug = Regex::new(r#"(\bdbg!\(|console\.log\(|\bdebugger\b|pdb\.set_trace|\bbreakpoint\(\)|println!\("(?i:debug))"#).unwrap();
    let (mut file, mut out) = (String::new(), Vec::new());
    for line in diff.lines() {
        if let Some(f) = line.strip_prefix("+++ b/") {
            file = f.to_owned();
        } else if let Some(added) = line.strip_prefix('+').filter(|_| !line.starts_with("+++")) {
            if secret.is_match(added) {
                out.push(format!("{file}: looks like a secret was added"));
            } else if debug.is_match(added) {
                out.push(format!("{file}: debug leftover `{}`", added.trim().chars().take(50).collect::<String>()));
            }
        }
    }
    out.dedup();
    out
}

/// A local model's read of the diff, if one is installed. `None` when there is none or it found nothing.
pub fn model_review(config: &Config, diff: &str, cwd: &Path) -> Option<String> {
    let spec = config.models.iter().filter(|m| m.enabled && m.provider == "ollama").max_by_key(|m| m.max_level)?;
    let system = "You review a code diff. List at most 5 concrete problems (a bug, a missed edge case, a change unrelated to the task), one line each, file first. Reply exactly `none` if it looks fine.";
    let prompt = format!("```diff\n{}\n```", diff.chars().take(6000).collect::<String>());
    let answer = super::providers::complete(spec, config, system, &prompt, cwd).ok()?.text;
    let trimmed = answer.trim();
    (!trimmed.is_empty() && !trimmed.to_lowercase().starts_with("none")).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_diff_scan_finds_secrets_and_debug_leftovers_only_in_added_lines() {
        let diff = "+++ b/src/a.rs\n+let api_key = \"abcdefghijklmnop1234\";\n+dbg!(x);\n-console.log(\"old\");\n+let fine = 1;\n+++ b/web/b.js\n+console.log(\"hi\");\n";
        let found = scan_diff(diff);
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found[0].contains("src/a.rs") && found[0].contains("secret"));
        assert!(found[2].contains("web/b.js"));
    }

    #[test]
    fn commands_run_with_a_timeout_and_report_their_output() {
        let cancel = AtomicBool::new(false);
        let (ok, out) = run(Command::new("sh").args(["-c", "echo hello; exit 0"]), Duration::from_secs(5), &cancel);
        assert!(ok && out.contains("hello"));
        let (ok, out) = run(Command::new("sh").args(["-c", "echo bad >&2; exit 3"]), Duration::from_secs(5), &cancel);
        assert!(!ok && out.contains("bad"));
        let started = Instant::now();
        let (ok, _) = run(Command::new("sh").args(["-c", "sleep 5"]), Duration::from_millis(300), &cancel);
        assert!(!ok && started.elapsed() < Duration::from_secs(3), "timed out quickly");
    }

    #[test]
    fn test_commands_are_detected_from_project_files() {
        let dir = tempfile::tempdir().unwrap();
        assert!(detect(dir.path()).is_none());
        std::fs::write(dir.path().join("go.mod"), "module x").unwrap();
        assert_eq!(detect(dir.path()).unwrap()[0], "go");
        std::fs::write(dir.path().join("Cargo.toml"), "").unwrap();
        assert_eq!(detect(dir.path()).unwrap()[0], "cargo");
    }
}
