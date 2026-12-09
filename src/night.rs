//! Night mode, modelled on sleepytoken (erkamyaman/sleepytoken): while you sleep, spend leftover
//! subscription usage on work you started and dropped, then leave a morning report.
//!
//! What it does differently: ideas come from the cortexOS record (your projects, what agents
//! logged about them, whether the last run left work undone) plus each project's git state,
//! work you told it to drop is skipped, and every task runs through cortex-cli's router so easy
//! parts cost the least usage.
//!
//! Keeping usage for the morning. Claude and Codex count usage in rolling windows (5 hours) that
//! start at your first message. A window opened at time t is empty again at t + 5 h. So a new
//! window is only opened if it ends before your wake time (7:00 means nothing new starts after
//! 02:00), work never runs past the wake time, and when an agent reports its limit the night
//! waits for that window to end instead of retrying. Weekly limits are not visible to us; the
//! `max_tasks` cap is the guard for those. Limits: no provider tells us how much is left, so we
//! plan with windows, not percentages.
//!
//! Safety: work happens in a git worktree on a branch `night/<date>-<project>`, never in your
//! checkout; agents are told never to push, publish, deploy, message anyone or spend money, and
//! Claude has `git push` and `gh` blocked at the tool level. Nothing is merged for you.

use crate::Record;
use crate::cortex::models::Config;
use crate::cortex::orchestrate;
use crate::agent_memory::EventFilter;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NightConfig {
    pub enabled: bool,
    /// Local time the night may begin and must end, `HH:MM`.
    pub start: String,
    pub wake: String,
    /// Most tasks in one night: the guard for weekly limits we cannot see.
    pub max_tasks: usize,
    /// Length of the provider's usage window.
    pub window_hours: i64,
    /// Project names or folders never to touch.
    pub skip: Vec<String>,
}

impl Default for NightConfig {
    fn default() -> NightConfig {
        NightConfig { enabled: false, start: "23:00".into(), wake: "07:00".into(), max_tasks: 4, window_hours: 5, skip: vec![] }
    }
}

// ───────────────────────── time

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

pub fn minutes(clock: &str) -> Option<i64> {
    let (h, m) = clock.trim().split_once(':')?;
    let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some(h * 60 + m)
}

/// The first moment after `now` when the local clock reads `minute_of_day`.
pub fn next_occurrence(now: i64, offset_min: i64, minute_of_day: i64) -> i64 {
    let day = (now + offset_min * 60).div_euclid(86_400);
    let candidate = day * 86_400 + minute_of_day * 60 - offset_min * 60;
    if candidate > now { candidate } else { candidate + 86_400 }
}

/// Whether the local clock is inside the night (which may cross midnight).
pub fn in_night(now: i64, offset_min: i64, start: i64, wake: i64) -> bool {
    let clock = (now + offset_min * 60).div_euclid(60).rem_euclid(1440);
    (clock - start).rem_euclid(1440) < (wake - start).rem_euclid(1440)
}

/// `YYYY-MM-DD` of the local day a night began on (the night counts as the day it starts).
fn night_date(now: i64, offset_min: i64, wake: i64) -> String {
    let days = (now + offset_min * 60 - wake * 60).div_euclid(86_400);
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", if m <= 2 { y + 1 } else { y }, m, d)
}

// ───────────────────────── budget

/// The usage window state across the night.
#[derive(Default, Debug, PartialEq)]
pub struct Windows {
    pub opened_at: Option<i64>,
}

impl Windows {
    /// May a task start at `now`? Returns the time it must stop by: the end of the open window, or of
    /// a new one, but only if that is no later than `wake`. `None` means: start nothing more.
    pub fn plan(&mut self, now: i64, wake: i64, window: i64) -> Option<i64> {
        if let Some(opened) = self.opened_at.filter(|o| now < o + window) {
            return Some((opened + window).min(wake));
        }
        if now + window <= wake {
            self.opened_at = Some(now);
            return Some(now + window);
        }
        None
    }

    /// When the open window empties again (a provider said limit reached: nothing is gained before).
    pub fn ends_at(&self, window: i64) -> Option<i64> {
        self.opened_at.map(|o| o + window)
    }
}

pub fn hit_limit(text: &str) -> bool {
    let lower = text.to_lowercase();
    ["usage limit", "limit reached", "rate limit", "rate-limit", "quota", "too many requests", "out of credits", "out of usage", "resource_exhausted", "hit your limit"].iter().any(|p| lower.contains(p))
}

// ───────────────────────── ideas

#[derive(Debug, Clone, Serialize)]
pub struct Idea {
    pub project: String,
    pub path: String,
    pub score: i64,
    pub why: Vec<String>,
}

#[derive(Default, Debug)]
pub struct Signals {
    pub age_days: i64,
    pub dirty: i64,
    pub todos: i64,
    pub unfinished_handoff: bool,
    pub todo_events: i64,
    pub clean_finish: bool,
    pub dropped: bool,
}

/// How worth continuing a project is; `None` for projects to leave alone (active today, ancient,
/// told to drop, or nothing left to do).
pub fn score(s: &Signals) -> Option<(i64, Vec<String>)> {
    if s.dropped || s.age_days < 2 || s.age_days > 180 {
        return None;
    }
    let mut why = vec![];
    let mut total = (40 - s.age_days / 3).max(0);
    if s.dirty > 0 {
        total += s.dirty.min(10) * 2;
        why.push(format!("{} uncommitted changes", s.dirty));
    }
    if s.todos > 0 {
        total += s.todos.min(20);
        why.push(format!("{} TODO/FIXME left in the code", s.todos));
    }
    if s.unfinished_handoff {
        total += 30;
        why.push("an agent's last run on it ended partial or failed".into());
    }
    if s.todo_events > 0 {
        total += (s.todo_events * 8).min(24);
        why.push(format!("{} open to-dos logged in cortexOS", s.todo_events));
    }
    if s.clean_finish && s.dirty == 0 && s.todos < 3 && s.todo_events == 0 {
        total -= 20;
    }
    why.push(format!("last commit {} days ago", s.age_days));
    (total >= 25).then_some((total, why))
}

const DROP_PHRASES: [&str; 11] = ["drop this", "dropped", "abandon", "scrap", "cancel", "no longer", "won't build", "wont build", "shelve", "not worth", "give up"];

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    Command::new("git").arg("-C").arg(dir).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
}

/// Unfinished projects, best first. Reads the record's projects and their git folders; changes nothing.
pub fn mine(record: &Record, config: &Config, now: i64) -> Vec<Idea> {
    let rows: Vec<(i64, String, String)> = record
        .read(|db| {
            let mut statement = db.prepare("SELECT id, name, root_paths FROM projects WHERE status = 'active'")?;
            statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect()
        })
        .unwrap_or_default();
    let events = |project: i64, kind: &str, limit: u32| record.agent_events(&EventFilter { kind: Some(kind), project_id: Some(project), since: now - 180 * 86_400, limit, ..Default::default() }, false).unwrap_or_default();
    let mut ideas = vec![];
    for (id, name, roots) in rows {
        let Some(path) = serde_json::from_str::<Vec<String>>(&roots).unwrap_or_default().into_iter().map(PathBuf::from).find(|p| p.join(".git").exists()) else { continue };
        let shown = path.display().to_string();
        if config.night.skip.iter().any(|s| !s.is_empty() && (name.to_lowercase().contains(&s.to_lowercase()) || shown.contains(s.as_str()))) {
            continue;
        }
        let Some(last) = git(&path, &["log", "-1", "--format=%ct"]).and_then(|t| t.parse::<i64>().ok()) else { continue };
        let said_drop = ["decision", "lesson"].iter().flat_map(|k| events(id, k, 30)).any(|e| {
            let text = e["text"].as_str().unwrap_or_default().to_lowercase();
            DROP_PHRASES.iter().any(|p| text.contains(p))
        });
        let handoff = events(id, "handoff", 1).into_iter().next().and_then(|e| e["text"].as_str().map(str::to_lowercase)).unwrap_or_default();
        let signals = Signals {
            age_days: (now - last) / 86_400,
            dirty: git(&path, &["status", "--porcelain"]).map_or(0, |s| s.lines().count() as i64),
            todos: git(&path, &["grep", "-I", "-c", "-E", "TODO|FIXME|todo!\\(|unimplemented!"]).map_or(0, |s| s.lines().filter_map(|l| l.rsplit(':').next()?.parse::<i64>().ok()).sum()),
            unfinished_handoff: handoff.contains("outcome: partial") || handoff.contains("outcome: failure"),
            todo_events: events(id, "todo", 10).len() as i64,
            clean_finish: handoff.contains("outcome: success"),
            dropped: said_drop,
        };
        if let Some((score, why)) = score(&signals) {
            ideas.push(Idea { project: name, path: shown, score, why });
        }
    }
    ideas.sort_by(|a, b| b.score.cmp(&a.score));
    ideas
}

// ───────────────────────── the night

fn data_dir() -> Result<PathBuf, String> {
    Config::path().map_err(|e| e.to_string()).map(|p| p.with_file_name("night"))
}

fn slug(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    s.trim_matches('-').to_owned()
}

pub struct TaskResult {
    pub idea: Idea,
    pub branch: String,
    pub dir: PathBuf,
    pub ok: bool,
    pub summary: String,
    pub tokens: u64,
    pub saved: f64,
}

const RULES: &str = "Rules for this overnight task: you are in a git worktree on its own branch. Commit your work in small steps. \
Never push, open pull requests or issues, publish, deploy, send messages, sign up for anything, spend money, read secrets, or change anything outside this folder. \
Do the smallest useful next increment of the unfinished work, not a rewrite. Nobody is awake to answer questions: decide yourself and note the decision. \
Before you stop, write what is done and what is next in NIGHT_NOTES.md.";

pub struct Options {
    pub dry_run: bool,
    /// Treat this moment as the start (tests and `--until` runs).
    pub wake_at: Option<i64>,
}

/// One night. Returns the report text. Safe to call twice: a lock file stops a second run the same night.
pub fn run(record: &Arc<Record>, base: &Config, options: &Options, log: &dyn Fn(&str)) -> Result<String, String> {
    let offset = crate::habits::local_utc_offset_minutes();
    let (start_m, wake_m) = (minutes(&base.night.start).ok_or("bad start time")?, minutes(&base.night.wake).ok_or("bad wake time")?);
    let now = unix_now();
    let wake = options.wake_at.unwrap_or_else(|| next_occurrence(now, offset, wake_m));
    let _ = start_m;
    let date = night_date(now, offset, wake_m);
    let dir = data_dir()?.join(&date);
    let ideas = mine(record, base, now);
    log(&format!("{} unfinished projects found", ideas.len()));
    if options.dry_run {
        return Ok(ideas.iter().map(|i| format!("{:>3}  {}  {}\n       {}", i.score, i.project, i.path, i.why.join("; "))).collect::<Vec<_>>().join("\n"));
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let lock = dir.join(".lock");
    if std::fs::OpenOptions::new().write(true).create_new(true).open(&lock).is_err() {
        return Err(format!("tonight's run already started ({})", lock.display()));
    }
    let mut config = base.clone();
    config.guard = true;
    config.mode = "eco".into();
    config.permission = "acceptEdits".into();
    let window = base.night.window_hours * 3600;
    let mut windows = Windows::default();
    let mut results: Vec<TaskResult> = vec![];
    for idea in ideas.into_iter().take(base.night.max_tasks) {
        let mut now = unix_now();
        if now >= wake {
            break;
        }
        let deadline = loop {
            match windows.plan(now, wake, window) {
                Some(d) => break Some(d),
                None => break None,
            }
        };
        let Some(deadline) = deadline else {
            log("no usage window can finish before wake time: stopping so the morning's usage is untouched");
            break;
        };
        let branch = format!("night/{date}-{}", slug(&idea.project));
        let tree = dir.join(slug(&idea.project));
        if git(Path::new(&idea.path), &["worktree", "add", "-b", &branch, &tree.display().to_string()]).is_none() {
            log(&format!("{}: could not create a worktree, skipped", idea.project));
            continue;
        }
        log(&format!("{}: working until {}", idea.project, deadline));
        let task = format!("Continue the unfinished work on the project \"{}\". Why it was picked: {}.\nThe owner's own checkout at {} may hold uncommitted work on this: read it for context, never modify it.\n\n{RULES}", idea.project, idea.why.join("; "), idea.path);
        let finished = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&config.cancel);
        cancel.store(false, Ordering::Relaxed);
        let timer = {
            let finished = Arc::clone(&finished);
            std::thread::spawn(move || {
                while !finished.load(Ordering::Relaxed) {
                    if unix_now() >= deadline {
                        cancel.store(true, Ordering::Relaxed);
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            })
        };
        let (tx, _rx) = channel();
        let outcome = orchestrate::run(record, &config, &task, &tree, &tx);
        finished.store(true, Ordering::Relaxed);
        let _ = timer.join();
        let _ = git(&tree, &["add", "-A"]);
        let _ = git(&tree, &["-c", "user.name=cortex night", "-c", "user.email=night@cortex.local", "commit", "-m", "cortex night: checkpoint"]);
        let (ok, summary, tokens, saved) = match &outcome {
            Ok(r) => (r.ok, r.text.clone(), r.tokens_in + r.tokens_out, (r.baseline - r.cost).max(0.0)),
            Err(e) => (false, e.clone(), 0, 0.0),
        };
        results.push(TaskResult { idea, branch, dir: tree, ok, summary: summary.clone(), tokens, saved });
        now = unix_now();
        if !ok && hit_limit(&summary) {
            // The window is spent. Wait for it to empty, but only if that happens before wake time.
            match windows.ends_at(window).filter(|end| *end < wake) {
                Some(end) => {
                    log("limit reached: waiting for the window to reset");
                    while unix_now() < end { std::thread::sleep(std::time::Duration::from_secs(30)); }
                    windows.opened_at = None;
                }
                None => {
                    log("limit reached and the reset is after wake time: stopping");
                    break;
                }
            }
        }
        let _ = now;
    }
    let saved: Vec<Saved> = results.iter().map(|r| Saved { project: r.idea.project.clone(), repo: r.idea.path.clone(), branch: r.branch.clone(), dir: r.dir.display().to_string(), ok: r.ok, status: "pending".into() }).collect();
    let _ = std::fs::write(dir.join("tasks.json"), serde_json::to_string_pretty(&saved).unwrap_or_default());
    let report = report(&date, &results);
    let _ = std::fs::write(dir.join("REPORT.md"), &report);
    Ok(report)
}

pub fn report(date: &str, results: &[TaskResult]) -> String {
    let done = results.iter().filter(|r| r.ok).count();
    let mut out = format!("# Night {date}\n\n{done} of {} tasks finished. Nothing was pushed or merged.\n\n", results.len());
    for r in results {
        out.push_str(&format!(
            "## {} {}\n- why: {}\n- branch `{}` in `{}` (repo: `{}`)\n- {} tokens, saved ${:.2} by routing\n- result: {}\n- keep: `git -C {} merge {}`; discard: `git -C {} worktree remove --force {}`\n\n",
            if r.ok { "✓" } else { "✗" }, r.idea.project, r.idea.why.join("; "), r.branch, r.dir.display(), r.idea.path, r.tokens, r.saved,
            r.summary.chars().take(600).collect::<String>().replace('\n', " "), r.idea.path, r.branch, r.idea.path, r.dir.display()
        ));
    }
    out
}

/// One night task, kept so it can be reviewed and merged or discarded the next morning.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Saved {
    pub project: String,
    pub repo: String,
    pub branch: String,
    pub dir: String,
    pub ok: bool,
    /// `pending`, `kept` or `discarded`.
    pub status: String,
}

fn latest_tasks() -> Result<(PathBuf, Vec<Saved>), String> {
    let mut days: Vec<PathBuf> = std::fs::read_dir(data_dir()?).map_err(|_| "no night has run yet".to_owned())?.flatten().map(|e| e.path()).filter(|p| p.join("tasks.json").exists()).collect();
    days.sort();
    let file = days.pop().ok_or("no night has run yet")?.join("tasks.json");
    let tasks = serde_json::from_str(&std::fs::read_to_string(&file).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok((file, tasks))
}

/// What each night task changed, numbered from 1, with its status.
pub fn review() -> Result<Vec<(usize, Saved, String)>, String> {
    let (_, tasks) = latest_tasks()?;
    Ok(tasks.into_iter().enumerate().map(|(i, t)| {
        let stat = git(Path::new(&t.repo), &["diff", "--shortstat", &format!("HEAD...{}", t.branch)]).unwrap_or_default();
        (i + 1, t, if stat.is_empty() { "no changes".into() } else { stat })
    }).collect())
}

/// Keeps task `n`: merges its branch into your current branch if your checkout is clean (otherwise
/// the branch stays for you to merge), then removes the worktree. Or, with `keep` false, throws it away.
pub fn decide(n: usize, keep: bool) -> Result<String, String> {
    decide_in(&latest_tasks()?.0, n, keep)
}

fn decide_in(file: &Path, n: usize, keep: bool) -> Result<String, String> {
    let mut tasks: Vec<Saved> = serde_json::from_str(&std::fs::read_to_string(file).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let task = tasks.get_mut(n.checked_sub(1).ok_or("numbers start at 1")?).ok_or("no such task")?;
    if task.status != "pending" {
        return Err(format!("task {n} is already {}", task.status));
    }
    let repo = Path::new(&task.repo);
    let remove_tree = || git(repo, &["worktree", "remove", "--force", &task.dir]);
    let message = if keep {
        if git(repo, &["status", "--porcelain"]).is_some_and(|s| !s.is_empty()) {
            remove_tree();
            format!("{}: your checkout has uncommitted changes, so nothing was merged. The branch `{}` is kept: `git merge {}` when ready.", task.project, task.branch, task.branch)
        } else if Command::new("git").arg("-C").arg(repo).args(["merge", "--no-ff", "-m", &format!("cortex night: {}", task.project), &task.branch]).output().is_ok_and(|o| o.status.success()) {
            remove_tree();
            git(repo, &["branch", "-d", &task.branch]);
            format!("{}: merged into your current branch", task.project)
        } else {
            git(repo, &["merge", "--abort"]);
            remove_tree();
            format!("{}: merging conflicts with your branch; nothing changed. The branch `{}` is kept for you to merge by hand.", task.project, task.branch)
        }
    } else {
        remove_tree();
        git(repo, &["branch", "-D", &task.branch]);
        format!("{}: discarded", task.project)
    };
    task.status = if keep { "kept" } else { "discarded" }.into();
    std::fs::write(file, serde_json::to_string_pretty(&tasks).unwrap_or_default()).map_err(|e| e.to_string())?;
    Ok(message)
}

pub fn latest_report() -> Result<String, String> {
    let dir = data_dir()?;
    let mut days: Vec<PathBuf> = std::fs::read_dir(&dir).map_err(|_| "no night has run yet".to_owned())?.flatten().map(|e| e.path()).filter(|p| p.join("REPORT.md").exists()).collect();
    days.sort();
    days.last().map(|d| std::fs::read_to_string(d.join("REPORT.md")).map_err(|e| e.to_string())).unwrap_or_else(|| Err("no night has run yet".into()))
}

/// The cortexOS background tick: start tonight's run when the clock enters the night. Quiet otherwise.
pub fn tick(record: &Arc<Record>) {
    let Ok(config) = Config::load() else { return };
    if !config.night.enabled {
        return;
    }
    let (Some(start), Some(wake)) = (minutes(&config.night.start), minutes(&config.night.wake)) else { return };
    if in_night(unix_now(), crate::habits::local_utc_offset_minutes(), start, wake) {
        match run(record, &config, &Options { dry_run: false, wake_at: None }, &|m| eprintln!("Night: {m}")) {
            Ok(_) | Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_math_handles_midnight_and_time_zones() {
        assert_eq!(minutes("07:30"), Some(450));
        assert_eq!(minutes("25:00"), None);
        // 2026-12-10 03:00 UTC, in UTC-5 it is 22:00 on the 9th; next 07:00 local is 12:00 UTC on the 10th.
        let now = 1_796_871_600; // 2026-12-10T03:00:00Z
        assert_eq!(next_occurrence(now, -300, 420), now + 9 * 3600);
        assert!(!in_night(now, -300, 23 * 60, 7 * 60), "22:00 local is before the 23:00 start");
        assert!(in_night(now + 3 * 3600, -300, 23 * 60, 7 * 60), "01:00 local is inside 23:00-07:00");
        assert_eq!(night_date(now + 3 * 3600, -300, 420), "2026-12-09");
    }

    #[test]
    fn a_new_window_only_opens_if_it_ends_before_wake() {
        let (wake, w) = (7 * 3600, 5 * 3600);
        let mut windows = Windows::default();
        assert_eq!(windows.plan(1 * 3600, wake, w), Some(6 * 3600), "01:00 + 5h ends 06:00, before 07:00");
        assert_eq!(windows.plan(3 * 3600, wake, w), Some(6 * 3600), "inside the open window");
        let mut late = Windows::default();
        assert_eq!(late.plan(3 * 3600, wake, w), None, "03:00 + 5h would end at 08:00, after wake");
        assert_eq!(windows.plan(6 * 3600 + 1, wake, w), None, "window over and a new one would pass wake");
    }

    #[test]
    fn a_night_task_can_be_merged_or_discarded_from_the_morning_review() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let g = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&repo).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap().status.success(), "{args:?}");
        g(&["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a"), "1").unwrap();
        g(&["add", "."]);
        g(&["commit", "-qm", "base"]);
        let mut tasks = vec![];
        for name in ["keepme", "dropme"] {
            let tree = dir.path().join(name);
            g(&["worktree", "add", "-q", "-b", &format!("night/{name}"), tree.to_str().unwrap()]);
            std::fs::write(tree.join(format!("{name}.txt")), "work").unwrap();
            assert!(Command::new("git").arg("-C").arg(&tree).args(["add", "."]).output().unwrap().status.success());
            assert!(Command::new("git").arg("-C").arg(&tree).args(["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", name]).output().unwrap().status.success());
            tasks.push(Saved { project: name.into(), repo: repo.display().to_string(), branch: format!("night/{name}"), dir: tree.display().to_string(), ok: true, status: "pending".into() });
        }
        let file = dir.path().join("tasks.json");
        std::fs::write(&file, serde_json::to_string(&tasks).unwrap()).unwrap();
        assert!(decide_in(&file, 1, true).unwrap().contains("merged"));
        assert!(repo.join("keepme.txt").exists(), "kept work is now in the checkout");
        assert!(decide_in(&file, 2, false).unwrap().contains("discarded"));
        assert!(!repo.join("dropme.txt").exists());
        assert!(!dir.path().join("dropme").exists(), "its worktree is gone");
        assert!(decide_in(&file, 1, true).is_err(), "a task is decided once");
    }

    #[test]
    fn limit_messages_are_recognised() {
        assert!(hit_limit("You've hit your usage limit. Resets 3am"));
        assert!(hit_limit("Error 429: Too Many Requests"));
        assert!(!hit_limit("renamed the helper and added a test"));
    }

    #[test]
    fn dropped_new_active_and_finished_projects_are_left_alone() {
        let stalled = Signals { age_days: 20, dirty: 3, todos: 5, unfinished_handoff: true, ..Default::default() };
        assert!(score(&stalled).is_some());
        assert!(score(&Signals { dropped: true, ..stalled_clone(&stalled) }).is_none(), "told to drop");
        assert!(score(&Signals { age_days: 0, ..stalled_clone(&stalled) }).is_none(), "worked on today");
        assert!(score(&Signals { age_days: 400, ..stalled_clone(&stalled) }).is_none(), "ancient");
        assert!(score(&Signals { age_days: 20, clean_finish: true, ..Default::default() }).is_none(), "finished cleanly, nothing left");
    }

    fn stalled_clone(s: &Signals) -> Signals {
        Signals { age_days: s.age_days, dirty: s.dirty, todos: s.todos, unfinished_handoff: s.unfinished_handoff, todo_events: s.todo_events, clean_finish: s.clean_finish, dropped: s.dropped }
    }

    #[test]
    fn mining_finds_an_old_dirty_repo_and_honours_skip_and_drop() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("harbour");
        std::fs::create_dir(&repo).unwrap();
        let sh = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&repo).args(args).output().unwrap().status.success());
        sh(&["init", "-q"]);
        std::fs::write(repo.join("a.rs"), "// TODO: a\n// TODO: b\n// TODO: c\n// FIXME: d\n// FIXME: e\n").unwrap();
        sh(&["add", "."]);
        let old = "2026-10-01T00:00:00";
        assert!(Command::new("git").arg("-C").arg(&repo).args(["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"]).env("GIT_COMMITTER_DATE", old).env("GIT_AUTHOR_DATE", old).output().unwrap().status.success());
        for f in ["b.rs", "c.rs", "d.rs"] {
            std::fs::write(repo.join(f), "wip").unwrap();
        }
        let record = Record::open(&dir.path().join("r.db")).unwrap();
        record.writer.lock().unwrap().execute("INSERT INTO projects (id, name, root_paths, status) VALUES (1, 'Harbour', ?1, 'active')", [serde_json::json!([repo.display().to_string()]).to_string()]).unwrap();
        let now = 1_796_871_600;
        let ideas = mine(&record, &Config::default(), now);
        assert_eq!(ideas.len(), 1, "{ideas:?}");
        assert!(ideas[0].why.iter().any(|w| w.contains("TODO")) && ideas[0].why.iter().any(|w| w.contains("uncommitted")));

        let mut skip = Config::default();
        skip.night.skip = vec!["harbour".into()];
        assert!(mine(&record, &skip, now).is_empty());

        let decision = crate::agent_memory::Event { kind: "decision", summary: "Harbour is dropped, not worth finishing", outcome: None, files: vec![], commands: vec![], next_steps: None, project_path: repo.to_str() };
        record.log_agent_event("test", &decision, now - 86_400).unwrap();
        assert!(mine(&record, &Config::default(), now).is_empty(), "a decision to drop it wins");
    }
}
