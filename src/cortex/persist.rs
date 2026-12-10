//! Persistence: a run that fails, or whose answer is "I can't", is not the end. The task goes
//! round again with the blocker named and a different way of attacking it, on a stronger model
//! from the second retry on, until something works or the attempts run out.
//!
//! Each retry takes a different angle (an idea borrowed from the parallel-frames ADHD skills:
//! the same problem seen from several sides beats the same try repeated).

use super::models::Config;
use super::orchestrate::{Event, RunResult, run as run_once};
use crate::Record;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::mpsc::Sender;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct PersistConfig {
    /// Total tries per task, the first included. 1 turns persistence off.
    pub attempts: u32,
    /// Add the "find a way" line to every task, not just to retries.
    pub always_push: bool,
}

impl Default for PersistConfig {
    fn default() -> Self {
        Self { attempts: 5, always_push: true }
    }
}

const PUSH: &str = "\n\n(Find a way. If something is missing, install or build it. If a route is blocked, research online and take another. Do not answer that it cannot be done; report what you did and what worked.)";

/// The angle for each retry, in order.
const ANGLES: [&str; 5] = [
    "Name the exact blocker (the error, the missing permission, the missing tool), then go around it.",
    "Research it online first: search the web, read the docs and issue threads for how others solved this, then apply what you find.",
    "Build the missing capability: write a small script or tool, install a package (brew, pip, npm, cargo), drive the app with AppleScript/osascript, a shell command, or an HTTP API.",
    "Cut it into the smallest steps you can, do the first one that works, then the next. Partial progress you can verify beats a perfect plan.",
    "Start over with a different approach entirely: another language, tool, API, or file format that makes this easy.",
];

/// Phrases that mean the agent declined or gave up even though the run technically finished.
pub fn gave_up(text: &str) -> bool {
    let t = text.to_lowercase();
    let head: String = t.chars().take(400).collect();
    [
        "i can't", "i cannot", "i can not", "i'm unable", "i am unable", "unable to ", "i'm not able", "not able to",
        "i don't have access", "i do not have access", "isn't possible", "is not possible", "no way to", "i'm sorry, but",
        "i apologize, but", "beyond my ability", "i won't be able", "not something i can",
    ].iter().any(|p| head.contains(p))
}

pub fn retry_task(task: &str, attempt: u32, last: &str) -> String {
    let angle = ANGLES[(attempt as usize - 1).min(ANGLES.len() - 1)];
    let said: String = last.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(500).collect();
    format!("{task}\n\nAttempt {attempt} did not get there. What happened: {said}\n\nDo not give up and do not tell me it cannot be done. This attempt: {angle}{PUSH}")
}

fn strongest(config: &Config) -> Option<String> {
    config.models.iter().filter(|m| m.enabled).max_by_key(|m| m.max_level).map(|m| m.id.clone())
}

fn worth_retrying(error: &str) -> bool {
    let e = error.to_lowercase();
    !(e.contains("budget") || e.contains("no models are enabled") || e.contains("give me a task"))
}

/// Runs the task, going round again while it fails or gives up. The last result is returned.
pub fn run(record: &Record, config: &Config, task: &str, cwd: &Path, tx: &Sender<Event>) -> Result<RunResult, String> {
    let attempts = config.persist.attempts.max(1);
    let first = if config.persist.always_push && attempts > 1 && config.permission != "plan" { format!("{task}{PUSH}") } else { task.to_owned() };
    let (mut next, mut tried) = (first, 0);
    let mut best: Option<Result<RunResult, String>> = None;
    while tried < attempts {
        let mut cfg = config.clone();
        if tried >= 2 {
            if let Some(m) = strongest(config) { cfg.pinned = Some(m); }
        }
        let result = run_once(record, &cfg, &next, cwd, tx);
        tried += 1;
        let (done, said) = match &result {
            Ok(r) => (r.ok && !gave_up(&r.text), r.text.clone()),
            Err(e) => (false, e.clone()),
        };
        let stop = done || tried >= attempts || config.cancel.load(std::sync::atomic::Ordering::Relaxed) || result.as_ref().err().is_some_and(|e| !worth_retrying(e));
        best = Some(result);
        if stop { break; }
        let _ = tx.send(Event::Note(format!("attempt {tried} of {attempts} fell short; trying a different way")));
        next = retry_task(task, tried, &said);
    }
    best.unwrap_or_else(|| Err("no attempt ran".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn giving_up_is_noticed_only_near_the_start_of_an_answer() {
        assert!(gave_up("I'm sorry, but I can't open that app."));
        assert!(gave_up("Unable to reach the server."));
        assert!(!gave_up("Done. The script handles the case where it can't find a file by retrying."));
        assert!(!gave_up(&format!("{} I cannot", "all good ".repeat(80))));
    }

    #[test]
    fn each_retry_names_the_blocker_and_takes_a_new_angle() {
        let a = retry_task("open the settings", 1, "I can't do that");
        let b = retry_task("open the settings", 2, "still no");
        assert!(a.contains("I can't do that") && a.contains("exact blocker") && a.contains("Do not give up"));
        assert!(b.contains("Research it online"));
        assert!(retry_task("x", 99, "y").contains("different approach entirely"), "the last angle repeats");
        assert!(!worth_retrying("Daily budget reached") && worth_retrying("timed out"));
    }
}
