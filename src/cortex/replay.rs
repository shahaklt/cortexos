//! Time-travel replay. Every run writes what happened to `events/<run>.jsonl`: each event, the
//! exact context every agent started with, and a checkpoint after planning and after every wave.
//! `cortex-cli replay <run>` shows the timeline, `--step N` shows one step in full (what that
//! agent knew and answered), and `--from W --sub ID --say "..."` restarts the run from the state
//! after wave W with a changed instruction for one subtask (and what depended on it), keeping
//! everything that finished earlier.

use super::checkpoint::Checkpoint;
use super::models::Config;
use super::orchestrate::Event;
use serde_json::{Value, json};
use std::path::PathBuf;

fn dir() -> Option<PathBuf> {
    Config::path().ok().map(|p| p.with_file_name("events"))
}

fn millis() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or_default()
}

/// Appends one line to a run's log. Best effort: a full disk must not stop a run.
pub fn append(run: i64, line: &Value) {
    use std::io::Write;
    let Some(dir) = dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    let mut line = line.clone();
    line["t"] = json!(millis());
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(format!("{run}.jsonl"))) {
        let _ = file.write_all(format!("{line}\n").as_bytes());
    }
}

pub fn event_json(event: &Event) -> Value {
    match event {
        Event::RunStarted { run, level, score, reasons, mode } => json!({"kind": "start", "run": run, "level": level.name(), "score": score, "reasons": reasons, "mode": mode}),
        Event::Planned { subtasks } => json!({"kind": "plan", "subtasks": subtasks}),
        Event::AgentStarted { agent, role, model, level, task } => json!({"kind": "agent_start", "agent": agent, "role": role, "model": model, "level": level, "task": task}),
        Event::Activity { agent, kind, detail } => json!({"kind": "activity", "agent": agent, "what": kind, "detail": detail}),
        Event::AgentDone { agent, ok, text, tokens_in, tokens_out, cost, millis, cached } => json!({"kind": "agent_done", "agent": agent, "ok": ok, "text": text, "tokens_in": tokens_in, "tokens_out": tokens_out, "cost": cost, "ms": millis, "cached": cached}),
        Event::Note(note) => json!({"kind": "note", "text": note}),
        Event::Finished { run, ok, text, cost, baseline, tokens } => json!({"kind": "finish", "run": run, "ok": ok, "text": text, "cost": cost, "baseline": baseline, "tokens": tokens}),
    }
}

/// Run numbers that have a log, newest first.
pub fn runs() -> Vec<i64> {
    let mut found: Vec<i64> = dir().and_then(|d| std::fs::read_dir(d).ok()).map(|d| d.flatten().filter_map(|e| e.path().file_stem()?.to_str()?.parse().ok()).collect()).unwrap_or_default();
    found.sort_unstable_by(|a, b| b.cmp(a));
    found
}

pub fn path(run: i64) -> Option<PathBuf> {
    dir().map(|d| d.join(format!("{run}.jsonl")))
}

pub fn parse(text: &str) -> Vec<Value> {
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// A run's log from this device, or from the cloud bucket when it was archived there.
pub fn load_any(record: &crate::Record, run: i64) -> Result<Vec<Value>, String> {
    load(run).or_else(|first| {
        let store = record.cloud_store().map_err(|_| first.clone())?;
        match record.cloud_get_runlog(&store, run) {
            Ok(Some(text)) => Ok(parse(&text)),
            _ => Err(first),
        }
    })
}

pub fn load(run: i64) -> Result<Vec<Value>, String> {
    let text = std::fs::read_to_string(dir().ok_or("no data folder")?.join(format!("{run}.jsonl"))).map_err(|_| format!("no log for run {run}"))?;
    Ok(text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
}

fn summary(line: &Value) -> String {
    let s = |k: &str| line[k].as_str().unwrap_or_default().to_owned();
    let clip = |t: String, n: usize| t.chars().take(n).collect::<String>().replace('\n', " ");
    match line["kind"].as_str().unwrap_or_default() {
        "start" => format!("run started: difficulty {} ({}), {} mode", line["score"], s("level"), s("mode")),
        "plan" => format!("plan: {} subtasks", line["subtasks"].as_array().map_or(0, Vec::len)),
        "agent_start" => format!("{} starts on {} (L{}): {}", s("agent"), s("model"), line["level"], clip(s("task"), 70)),
        "context" => format!("{} was given {} chars of context", s("agent"), line["chars"]),
        "activity" => format!("{} {}: {}", s("agent"), s("what"), clip(s("detail"), 80)),
        "agent_done" => format!("{} {}: {}", s("agent"), if line["ok"].as_bool().unwrap_or(false) { "done" } else { "FAILED" }, clip(s("text"), 80)),
        "note" => format!("note: {}", clip(s("text"), 90)),
        "checkpoint" => "checkpoint saved (a run can restart from here)".into(),
        "finish" => format!("finished: {} tokens", line["tokens"]),
        other => other.to_owned(),
    }
}

/// A numbered timeline, with seconds since the first step.
pub fn render(lines: &[Value]) -> String {
    let t0 = lines.first().and_then(|l| l["t"].as_i64()).unwrap_or(0);
    lines.iter().enumerate().map(|(i, l)| format!("{:>3}  +{:>6.1}s  {}", i + 1, (l["t"].as_i64().unwrap_or(t0) - t0) as f64 / 1000.0, summary(l))).collect::<Vec<_>>().join("\n")
}

pub fn detail(lines: &[Value], step: usize) -> Option<String> {
    lines.get(step.checked_sub(1)?).map(|l| serde_json::to_string_pretty(l).unwrap_or_default().replace("\\n", "\n"))
}

/// The checkpoint saved as the `wave`-th one (0 = right after planning).
pub fn checkpoint_at(lines: &[Value], wave: usize) -> Option<Checkpoint> {
    lines.iter().filter(|l| l["kind"] == "checkpoint").nth(wave).and_then(|l| serde_json::from_value(l["cp"].clone()).ok())
}

/// Changes one subtask's instruction and forgets its result, and the results of everything that
/// depended on it, so a restart redoes exactly those.
pub fn restart_point(mut cp: Checkpoint, sub: Option<&str>, say: &str) -> Result<Checkpoint, String> {
    let target = match sub {
        Some(id) => id.to_owned(),
        None if cp.subs.len() == 1 => cp.subs[0].id.clone(),
        None => return Err("which subtask? give --sub <id>".into()),
    };
    if !cp.subs.iter().any(|s| s.id == target) {
        return Err(format!("no subtask {target}"));
    }
    let mut redo = vec![target.clone()];
    loop {
        let more: Vec<String> = cp.subs.iter().filter(|s| !redo.contains(&s.id) && s.deps.iter().any(|d| redo.contains(d))).map(|s| s.id.clone()).collect();
        if more.is_empty() {
            break;
        }
        redo.extend(more);
    }
    for id in &redo {
        cp.done.remove(id);
    }
    if let Some(s) = cp.subs.iter_mut().find(|s| s.id == target) {
        if !say.trim().is_empty() {
            s.task = format!("{}\n\nChange of instruction: {}", s.task, say.trim());
        }
    }
    Ok(cp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cortex::checkpoint::SubSave;
    use std::collections::HashMap;

    fn cp() -> Checkpoint {
        let sub = |id: &str, deps: &[&str]| SubSave { id: id.into(), task: format!("task {id}"), files: vec![], deps: deps.iter().map(|d| d.to_string()).collect(), level: 1, edits: true };
        Checkpoint { run: 1, task: "t".into(), cwd: ".".into(), level: 2, subs: vec![sub("a", &[]), sub("b", &["a"]), sub("c", &[])], done: HashMap::from([("a".into(), "A".into()), ("b".into(), "B".into()), ("c".into(), "C".into())]), at: 0, key: String::new() }
    }

    #[test]
    fn a_restart_redoes_the_changed_subtask_and_what_depended_on_it() {
        let restarted = restart_point(cp(), Some("a"), "use a hashmap").unwrap();
        assert!(!restarted.done.contains_key("a") && !restarted.done.contains_key("b"), "b depended on a");
        assert_eq!(restarted.done.get("c").map(String::as_str), Some("C"), "independent work is kept");
        assert!(restarted.subs[0].task.contains("Change of instruction: use a hashmap"));
        assert!(restart_point(cp(), None, "x").is_err(), "several subtasks need --sub");
        assert!(restart_point(cp(), Some("zzz"), "x").is_err());
    }

    #[test]
    fn the_timeline_numbers_steps_and_checkpoints_can_be_picked() {
        let lines = vec![json!({"kind": "start", "score": 40, "level": "standard", "mode": "balanced", "t": 1000}), json!({"kind": "checkpoint", "cp": serde_json::to_value(cp()).unwrap(), "t": 1500}), json!({"kind": "agent_done", "agent": "a", "ok": true, "text": "done it", "t": 3000})];
        let text = render(&lines);
        assert!(text.contains("  1  +   0.0s  run started") && text.contains("  3  +   2.0s  a done: done it"), "{text}");
        assert_eq!(checkpoint_at(&lines, 0).unwrap().subs.len(), 3);
        assert!(checkpoint_at(&lines, 1).is_none());
        assert!(detail(&lines, 3).unwrap().contains("done it"));
    }
}
