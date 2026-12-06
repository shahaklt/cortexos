//! "You fixed this before": when a command fails, how you got past the same failure last time.
//!
//! cortexOS doesn't keep command output, so "the same failure" means the same command (program
//! plus subcommand, e.g. `cargo build`, `npm install`, `git push`) failing again. An earlier
//! episode is a failure of that command followed, within three hours in the same terminal session
//! or folder, by a success of it. The fix is what you ran in between, plus the command that
//! finally worked when it differs from the one that failed. Only live shell hooks record exit
//! codes, so this needs the opt-in hook for your shell.

use crate::Record;
use rusqlite::{Result, params};
use serde::Serialize;

const WINDOW: i64 = 3 * 3600;
const LOOKBACK: i64 = 180 * 86_400;
const STEPS: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PastFix {
    pub command: String,
    pub failed_at: i64,
    pub fixed_at: i64,
    pub cwd: Option<String>,
    /// What you ran between the failure and the success, oldest first.
    pub steps: Vec<String>,
    /// The command that worked, when it differs from the one that failed.
    pub worked: Option<String>,
}

/// The program and its first subcommand, lowercased: `cargo build --release` → `cargo build`.
pub fn command_key(text: &str) -> String {
    let mut words = text.split_whitespace().filter(|word| !word.contains('='));
    let program = words.next().unwrap_or_default();
    let program = program.rsplit(['/', '\\']).next().unwrap_or(program).to_lowercase();
    let program = program.trim_end_matches(".exe").to_owned();
    let program = if matches!(program.as_str(), "sudo" | "doas" | "time" | "npx" | "uv" | "poetry") {
        // Look past wrappers: `sudo apt install x` → `apt install`.
        return command_key(&text.split_whitespace().skip(1).collect::<Vec<_>>().join(" "));
    } else {
        program
    };
    match words.find(|word| !word.starts_with('-')) {
        Some(sub) if sub.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == ':') && sub.len() <= 24 => {
            format!("{program} {}", sub.to_lowercase())
        }
        _ => program,
    }
}

struct Run {
    at: i64,
    text: String,
    exit: i64,
    cwd: Option<String>,
    session: Option<String>,
}

impl Record {
    /// How an earlier failure of `command` was fixed, preferring one in `cwd`. Looks only at
    /// commands before `before`, so the failure being asked about is never its own answer.
    pub fn past_fix(&self, command: &str, cwd: Option<&str>, before: i64) -> Result<Option<PastFix>> {
        let key = command_key(command);
        if key.is_empty() {
            return Ok(None);
        }
        let runs: Vec<Run> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT e.occurred_at, CAST(e.content AS TEXT), s.exit_code, s.cwd, s.session_ref
                 FROM shell_commands s JOIN entries e ON e.id = s.entry_id
                 WHERE s.exit_code IS NOT NULL AND e.tombstoned = 0 AND e.occurred_at >= ?1 AND e.occurred_at < ?2
                 ORDER BY e.occurred_at, e.id",
            )?;
            statement
                .query_map(params![before - LOOKBACK, before], |row| {
                    Ok(Run { at: row.get(0)?, text: row.get::<_, Option<String>>(1)?.unwrap_or_default(), exit: row.get(2)?, cwd: row.get(3)?, session: row.get(4)? })
                })?
                .collect()
        })?;
        let same_place = |a: &Run, b: &Run| match (&a.session, &b.session) {
            (Some(x), Some(y)) => x == y,
            _ => a.cwd.is_some() && a.cwd == b.cwd,
        };
        let mut best: Option<(bool, PastFix)> = None;
        for (index, failure) in runs.iter().enumerate().rev() {
            if failure.exit == 0 || command_key(&failure.text) != key {
                continue;
            }
            let later = runs[index + 1..].iter().take_while(|run| run.at - failure.at <= WINDOW);
            let mut steps: Vec<String> = Vec::new();
            let mut fixed = None;
            for run in later {
                if !same_place(failure, run) {
                    continue;
                }
                if command_key(&run.text) == key {
                    if run.exit == 0 {
                        fixed = Some(run);
                        break;
                    }
                    continue;
                }
                let step = run.text.trim().to_owned();
                if !step.is_empty() && !steps.contains(&step) {
                    steps.push(step);
                }
            }
            let Some(fixed) = fixed else { continue };
            let worked = (fixed.text.trim() != failure.text.trim()).then(|| fixed.text.trim().to_owned());
            if steps.is_empty() && worked.is_none() {
                // It just worked on a retry; nothing to learn.
                continue;
            }
            let start = steps.len().saturating_sub(STEPS);
            let fix = PastFix { command: failure.text.trim().to_owned(), failed_at: failure.at, fixed_at: fixed.at, cwd: failure.cwd.clone(), steps: steps[start..].to_vec(), worked };
            let here = cwd.is_some() && failure.cwd.as_deref() == cwd;
            // The newest episode wins, but one in this folder beats one elsewhere.
            if best.as_ref().is_none_or(|(best_here, _)| here && !best_here) {
                best = Some((here, fix));
            }
            if here {
                break;
            }
        }
        Ok(best.map(|(_, fix)| fix))
    }
}

/// One terminal line: "cortexOS: last time `cargo build` failed (3 Dec), you ran `cargo clean`, then `cargo build --release`."
pub fn hint_line(fix: &PastFix) -> String {
    let when = {
        let days = fix.failed_at.div_euclid(86_400);
        // Civil date from days since 1970 (Howard Hinnant's algorithm), UTC is fine for a hint.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        format!("{day} {}", MONTHS[(month - 1) as usize])
    };
    let quote = |text: &str| {
        let short: String = text.chars().take(80).collect();
        format!("`{short}{}`", if text.chars().count() > 80 { "…" } else { "" })
    };
    let mut parts: Vec<String> = fix.steps.iter().map(|step| quote(step)).collect();
    if let Some(worked) = &fix.worked {
        parts.push(quote(worked));
    }
    let ran = match parts.len() {
        0 => String::new(),
        1 => parts[0].clone(),
        _ => format!("{}, then {}", parts[..parts.len() - 1].join(", "), parts[parts.len() - 1]),
    };
    format!("cortexOS: last time {} failed ({when}), you ran {ran}.", quote(&command_key(&fix.command)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_ignore_flags_paths_and_wrappers() {
        assert_eq!(command_key("cargo build --release"), "cargo build");
        assert_eq!(command_key("C:\\Tools\\npm.exe install --save left-pad"), "npm install");
        assert_eq!(command_key("sudo apt install ripgrep"), "apt install");
        assert_eq!(command_key("RUST_LOG=debug cargo test"), "cargo test");
        assert_eq!(command_key("python ./scripts/run.py"), "python");
        assert_eq!(command_key("git push -u origin main"), "git push");
    }

    #[test]
    fn finds_what_fixed_the_last_failure() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let project = directory.path().join("harbour").display().to_string();
        let run = |text: &str, exit: i32, at: i64, cwd: &str| {
            let start = at.to_string();
            crate::linux_capture::capture_command(&record, text, cwd, exit, &start, &start).unwrap();
        };
        // An episode elsewhere, then one here: failure, two steps, a different command works.
        run("cargo build", 101, 1_000, "/other");
        run("cargo update", 0, 1_100, "/other");
        run("cargo build", 0, 1_200, "/other");
        run("cargo build", 101, 5_000, &project);
        run("rustup update", 0, 5_100, &project);
        run("cargo clean", 0, 5_200, &project);
        run("cargo build --locked", 0, 5_300, &project);
        // A failure that simply worked on retry teaches nothing.
        run("git push", 1, 6_000, &project);
        run("git push", 0, 6_010, &project);

        let fix = record.past_fix("cargo build --release", Some(&project), 9_000).unwrap().expect("a fix");
        assert_eq!(fix.steps, ["rustup update", "cargo clean"]);
        assert_eq!(fix.worked.as_deref(), Some("cargo build --locked"));
        assert_eq!(
            hint_line(&fix),
            "cortexOS: last time `cargo build` failed (1 Jan), you ran `rustup update`, `cargo clean`, then `cargo build --locked`."
        );
        // Asked from another folder: the newest episode anywhere is fine.
        assert_eq!(record.past_fix("cargo build", Some("/elsewhere"), 9_000).unwrap().unwrap().failed_at, 5_000);
        // The failure being asked about is never its own answer.
        assert!(record.past_fix("cargo build", Some(&project), 5_000).unwrap().unwrap().cwd.as_deref() == Some("/other"));
        assert!(record.past_fix("git push", Some(&project), 9_000).unwrap().is_none());
        assert!(record.past_fix("make", None, 9_000).unwrap().is_none());
    }
}
