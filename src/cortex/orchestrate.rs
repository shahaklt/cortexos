//! The orchestration loop. A task is scored once. Light and standard tasks go straight to one
//! right-sized agent with no orchestrator, because planning is itself tokens. Heavy and frontier
//! tasks get a planner (an orchestrator-capable model sized to the task) that splits the work;
//! each subtask is scored on its own and sent to its own model; independent subtasks run in
//! parallel (those touching the same files never do); a failed subtask is retried once on a
//! stronger model; the planner combines the results. Every agent starts from the same shared
//! memory: the cortexOS brief for the request plus the project's last handoff.
//!
//! Token discipline: the shared brief goes first and is identical for every agent, so providers'
//! prompt caches hit; each agent keeps one model for its life; later agents see earlier results
//! only as short summaries; workers are told to answer tersely; identical read-only calls come
//! from an exact-match cache; and a daily budget stops runs before they start.

use super::difficulty::{Assessment, Level, Signals, assess};
use super::lean::{self, Tally};
use super::models::{Config, ModelSpec};
use super::providers::{self, Completion};
use super::router;
use super::{held, checkpoint, conductor, decisions, distill, focus, forecast, gate, replay, rules};
use crate::Record;
use crate::agent_memory::Event as Memory;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;

#[derive(Clone, Debug)]
pub enum Event {
    RunStarted { run: i64, level: Level, score: u8, reasons: Vec<String>, mode: String },
    Planned { subtasks: Vec<(String, String, u8)> },
    AgentStarted { agent: String, role: String, model: String, level: u8, task: String },
    AgentDone { agent: String, ok: bool, text: String, tokens_in: u64, tokens_out: u64, cost: f64, millis: u64, cached: bool },
    Finished { run: i64, ok: bool, text: String, cost: f64, baseline: f64, tokens: u64 },
    /// What an agent is doing or fetching: see `providers::Activity`. `memory` is the shared-memory fetch.
    Activity { agent: String, kind: String, detail: String },
    Note(String),
}

#[derive(Debug)]
pub struct RunResult {
    pub run_id: i64,
    pub ok: bool,
    pub text: String,
    pub cost: f64,
    pub baseline: f64,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub level: Level,
}

const WORKER_SYSTEM: &str = "You are one engineer on a team. Do exactly the task given. Use the shared memory only if it helps. \
Do not explore beyond the files the task names. Do not restate the task or narrate. Reply with the result: what changed, or the answer, in as few words as is clear.\n\
Write the smallest change that fully solves the task: no speculative features, no new abstractions, layers or config nobody asked for; reuse existing helpers and the standard library first; fix root causes, not symptoms. \
Never skip input validation at trust boundaries, security, or data-loss safeguards. For non-trivial logic add one small runnable check. \
If a 'Team right now' list is given, do not repeat or touch what teammates are doing.";
const REVIEW_SYSTEM: &str = "You check a draft answer written by a smaller model against the task. Reply with exactly OK if it is correct and complete. Otherwise reply with the full corrected answer, tersely.";
const SECOND_SYSTEM: &str = "You are asked for an independent second opinion. Do not edit anything. In at most 150 words say how you would do this task and the main risks.";
const COMPARE_SYSTEM: &str = "You compare two engineers' accounts of the same task. List only material disagreements (a different approach, or a risk one saw that the other missed), at most 4 bullets. Reply exactly 'none' if they agree.";
const PLANNER_SYSTEM: &str = "You plan work for a team of coding agents. Reply with JSON only, no prose.";
const SYNTH_SYSTEM: &str = "You combine the results of several engineers into one short final report for the user: what was done, anything that failed, what to check. No preamble.";

#[derive(Default)]
struct Ledger {
    cost: f64,
    baseline: f64,
    tokens_in: u64,
    tokens_out: u64,
    /// Estimated tokens the lean helpers kept out of prompts this run (never added to measured usage).
    saved: Tally,
}

struct Ctx<'a> {
    record: &'a Record,
    config: &'a Config,
    cwd: &'a Path,
    tx: &'a Sender<Event>,
    run: i64,
    ledger: &'a Mutex<Ledger>,
    /// Shared memory, identical for every agent so provider prompt caches hit.
    prefix: &'a str,
    /// What each agent in this run is doing, so teammates avoid overlap without asking each other.
    board: &'a Mutex<Vec<Row>>,
    client: &'a str,
    /// Which model each agent id last ran on (so a second opinion can pick a different one).
    models: &'a Mutex<HashMap<String, String>>,
    /// Isolation: each editing agent's worktree, keyed by subtask id.
    trees: &'a Mutex<HashMap<String, conductor::Branch>>,
    isolate: bool,
    wt_base: &'a Path,
    /// The run was split into two or more subtasks (the `subagent` role takes them).
    split: bool,
}

impl<'a> Ctx<'a> {
    fn with_cwd<'b>(&'b self, cwd: &'b Path) -> Ctx<'b>
    where
        'a: 'b,
    {
        Ctx { record: self.record, config: self.config, cwd, tx: self.tx, run: self.run, ledger: self.ledger, prefix: self.prefix, board: self.board, client: self.client, models: self.models, trees: self.trees, isolate: self.isolate, wt_base: self.wt_base, split: self.split }
    }
}

/// Whether a task touches something where a wrong move is expensive.
pub fn high_stakes(task: &str) -> bool {
    let t = task.to_lowercase();
    ["migrat", "schema", "auth", "password", "credential", "secret", "payment", "billing", "delete ", "drop table", "production", "security", "encrypt", "permission", "rm -rf", "database"].iter().any(|k| t.contains(k))
}

struct Row {
    id: String,
    task: String,
    files: Vec<String>,
    running: bool,
}

/// A few short lines on what other agents are doing right now: those in this run (exact) and
/// those other cortexOS-connected sessions logged in the last 20 minutes on this project.
fn team_note(ctx: &Ctx, me: &str) -> String {
    let mut lines: Vec<String> = ctx
        .board
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.id != me)
        .map(|r| format!("- {} ({}): {}{}", r.id, if r.running { "working" } else { "done" }, clip(&r.task, 70), if r.files.is_empty() { String::new() } else { format!(" [{}]", r.files.join(", ")) }))
        .collect();
    let project = ctx.cwd.to_str().and_then(|p| ctx.record.resolve_project(p).ok().flatten());
    let filter = crate::agent_memory::EventFilter { kind: Some("work"), project_id: project, since: now() - 1200, limit: 12, ..Default::default() };
    for event in ctx.record.agent_events(&filter, false).unwrap_or_default() {
        let client = event["client"].as_str().unwrap_or_default();
        if client != ctx.client && lines.len() < 8 {
            lines.push(format!("- {client}: {}", clip(event["text"].as_str().unwrap_or_default(), 90)));
        }
    }
    lines.join("\n")
}

fn log_work(ctx: &Ctx, summary: &str, files: &[String]) {
    let event = Memory { kind: "work", summary, outcome: None, files: files.iter().map(String::as_str).collect(), commands: vec![], next_steps: None, project_path: ctx.cwd.to_str() };
    let _ = ctx.record.log_agent_event(ctx.client, &event, now());
}

#[derive(Clone)]
struct Sub {
    id: String,
    task: String,
    files: Vec<String>,
    deps: Vec<String>,
    level: Level,
    /// Must change files (so a model that can edit), not just answer.
    edits: bool,
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

fn clip(text: &str, max: usize) -> String {
    let flat = text.trim();
    if flat.chars().count() <= max {
        flat.to_owned()
    } else {
        format!("{}…", flat.chars().take(max).collect::<String>())
    }
}

/// Uncommitted diff size, as a hint that the working tree is mid-change. Best effort.
fn diff_lines(cwd: &Path) -> usize {
    std::process::Command::new("git")
        .current_dir(cwd)
        .args(["diff", "--numstat"])
        .output()
        .ok()
        .map(|out| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|line| line.split_whitespace().take(2).filter_map(|n| n.parse::<usize>().ok()).sum::<usize>())
                .sum()
        })
        .unwrap_or(0)
}

/// Build the shared prompt prefix once for every agent in the run.
pub fn shared_context(record: &Record, config: &Config, task: &str, cwd: &Path) -> String {
    let (brief, handoff, _) = shared_parts(record, task, cwd, config.brief_tokens);
    clip(&format!("{brief}{handoff}"), config.brief_tokens * 4)
}

/// The two halves of the shared memory (brief, handoff), kept apart so a cache report can say which changed,
/// and the estimated tokens the handoff lost to repeat removal. `budget` is the brief budget for this task's level.
/// The personal profile rides inside the brief, so it is sent once.
fn shared_parts(record: &Record, task: &str, cwd: &Path, budget: usize) -> (String, String, usize) {
    let mut text = String::new();
    if let Ok(brief) = record.brief(task, budget, now())
        && !brief.trim().is_empty()
    {
        text.push_str("# Shared memory (cortexOS)\n");
        text.push_str(brief.trim());
        text.push('\n');
    }
    let brief_part = std::mem::take(&mut text);
    let project = cwd.to_str().and_then(|path| record.resolve_project(path).ok().flatten());
    let mut saved = 0;
    if let Some(handoff) = project.and_then(|id| record.latest_handoff(Some(id)).ok().flatten()) {
        let raw = clip(handoff["text"].as_str().unwrap_or_default(), 1200);
        let kept = lean::drop_repeats(&brief_part, &raw);
        saved = lean::tokens_saved(&raw, &kept);
        text.push_str("\n# Last handoff on this project\n");
        text.push_str(&kept);
        text.push('\n');
    }
    (brief_part, text, saved)
}

/// The worker's system prompt: the shared rules plus the reply style (`/terse`, or the project's `.cortex.json`).
fn worker_system(config: &Config) -> String {
    let style = lean::output_style_instruction(&config.output_style);
    if style.is_empty() { WORKER_SYSTEM.to_owned() } else { format!("{WORKER_SYSTEM} {style}") }
}

fn agent_call(ctx: &Ctx, agent: &str, role: &str, spec: &ModelSpec, level: Level, system: &str, prompt: &str, label: &str) -> Result<Completion, String> {
    if ctx.config.cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    let _ = ctx.tx.send(Event::AgentStarted { agent: agent.into(), role: role.into(), model: spec.id.clone(), level: level.number(), task: clip(label, 120) });
    ctx.models.lock().unwrap().insert(agent.to_owned(), spec.id.clone());
    replay::append(ctx.run, &serde_json::json!({"kind": "context", "agent": agent, "model": spec.id, "chars": system.len() + prompt.len(), "system": clip(system, 1500), "prompt": clip(prompt, 6000)}));
    let baseline = ctx.config.baseline();
    let price = |tokens_in: u64, tokens_out: u64| baseline.map_or(0.0, |m| m.cost(tokens_in, tokens_out));
    // Only read-only answers are cached: an editing agent's answer depends on the files it saw.
    let cacheable = !spec.edits || ctx.config.permission == "plan";
    let key = if spec.provider == "codex" {
        let effort = ctx.config.codex_effort.as_deref().filter(|_| ctx.config.pinned.as_deref() == Some(&spec.id));
        Sha256::digest(serde_json::json!([spec.id, spec.model, effort, system, prompt]).to_string().as_bytes())
    } else {
        Sha256::digest(format!("{}\n{}\n{}", spec.id, system, prompt).as_bytes())
    };
    if cacheable
        && let Ok(Some((text, tokens_out))) = ctx.record.cortex_cache_get(key.as_slice())
    {
        let tokens_in = providers::estimate_tokens(system) + providers::estimate_tokens(prompt);
        let _ = ctx.record.cortex_add_call(
            &crate::cortex::usage::CallRow { run_id: ctx.run, agent, role, model: &spec.id, level: level.number(), task: label, tokens_in: 0, tokens_out: 0, exact: true, cost_usd: 0.0, baseline_usd: price(tokens_in, tokens_out), millis: 0, status: "ok", cached: true },
            now(),
        );
        ctx.ledger.lock().unwrap().baseline += price(tokens_in, tokens_out);
        let _ = ctx.tx.send(Event::Activity { agent: agent.into(), kind: "cache".into(), detail: "answered from the cache, no tokens used".into() });
        let _ = ctx.tx.send(Event::AgentDone { agent: agent.into(), ok: true, text: text.clone(), tokens_in: 0, tokens_out: 0, cost: 0.0, millis: 0, cached: true });
        return Ok(Completion { text, tokens_in: 0, tokens_out: 0, exact: true, cost_usd: Some(0.0), millis: 0, cache_read: 0, cache_created: 0 });
    }
    let outcome = providers::complete_with(spec, ctx.config, system, prompt, ctx.cwd, &mut |a| {
        let _ = ctx.tx.send(Event::Activity { agent: agent.into(), kind: a.kind, detail: a.detail });
    });
    match outcome {
        Ok(done) => {
            let cost = done.cost_usd.unwrap_or_else(|| spec.cost(done.tokens_in, done.tokens_out));
            let base = price(done.tokens_in, done.tokens_out).max(cost);
            let _ = ctx.record.cortex_add_call(
                &crate::cortex::usage::CallRow { run_id: ctx.run, agent, role, model: &spec.id, level: level.number(), task: label, tokens_in: done.tokens_in, tokens_out: done.tokens_out, exact: done.exact, cost_usd: cost, baseline_usd: base, millis: done.millis, status: "ok", cached: false },
                now(),
            );
            {
                let mut ledger = ctx.ledger.lock().unwrap();
                ledger.cost += cost;
                ledger.baseline += base;
                ledger.tokens_in += done.tokens_in;
                ledger.tokens_out += done.tokens_out;
            }
            if done.cache_read > 0 || done.cache_created > 0 {
                let _ = ctx.record.cortex_add_cache_use(ctx.run, agent, done.tokens_in, done.cache_read, done.cache_created);
            }
            if cacheable && !done.text.trim().is_empty() {
                let _ = ctx.record.cortex_cache_put(key.as_slice(), &done.text, done.tokens_out, now());
            }
            let _ = ctx.tx.send(Event::AgentDone { agent: agent.into(), ok: true, text: done.text.clone(), tokens_in: done.tokens_in, tokens_out: done.tokens_out, cost, millis: done.millis, cached: false });
            Ok(done)
        }
        Err(error) => {
            let _ = ctx.record.cortex_add_call(
                &crate::cortex::usage::CallRow { run_id: ctx.run, agent, role, model: &spec.id, level: level.number(), task: label, tokens_in: 0, tokens_out: 0, exact: false, cost_usd: 0.0, baseline_usd: 0.0, millis: 0, status: "error", cached: false },
                now(),
            );
            let _ = ctx.tx.send(Event::AgentDone { agent: agent.into(), ok: false, text: error.clone(), tokens_in: 0, tokens_out: 0, cost: 0.0, millis: 0, cached: false });
            Err(error)
        }
    }
}

/// Reads the planner's JSON leniently: the first `{` to the last `}`.
fn parse_plan(text: &str, config: &Config, whole: Level) -> Option<Vec<Sub>> {
    let (start, end) = (text.find('{')?, text.rfind('}')?);
    let value: Value = serde_json::from_str(text.get(start..=end)?).ok()?;
    let strings = |v: &Value| v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>()).unwrap_or_default();
    let mut subs: Vec<Sub> = Vec::new();
    for (index, item) in value["subtasks"].as_array()?.iter().take(config.max_subtasks.max(1)).enumerate() {
        let task = item["task"].as_str()?.trim();
        if task.is_empty() {
            continue;
        }
        let id = item["id"].as_str().map(str::to_owned).filter(|id| !id.is_empty() && !subs.iter().any(|s| s.id == *id)).unwrap_or_else(|| format!("t{}", index + 1));
        // The planner knows the context, so its difficulty hint wins; without one, score the text.
        let level = item["level"].as_i64().map(Level::from_number).unwrap_or_else(|| assess(task, &Signals::default(), config.bias).level.min(whole));
        let files = strings(&item["files"]);
        let edits = item["edits"].as_bool().unwrap_or(!files.is_empty());
        subs.push(Sub { id, task: task.to_owned(), files, deps: strings(&item["deps"]), level, edits });
    }
    (!subs.is_empty()).then_some(subs)
}

fn worker(ctx: &Ctx, sub: &Sub, finished: &HashMap<String, Result<String, String>>) -> Result<String, String> {
    // File locks shared with every agent on this record: wait for files someone else holds.
    let (lock_project, holder) = (ctx.cwd.display().to_string(), format!("{}:{}", ctx.client, sub.id));
    if sub.edits && !sub.files.is_empty() {
        let (started, mut told) = (std::time::Instant::now(), false);
        loop {
            match ctx.record.lock_claim(&lock_project, &holder, &sub.files, now()) {
                Ok(conflicts) if !conflicts.is_empty() => {
                    if !told {
                        let _ = ctx.tx.send(Event::Note(format!("{} waits: {} is held by {}", sub.id, conflicts[0].0, conflicts[0].1)));
                        told = true;
                    }
                    if started.elapsed().as_secs() >= ctx.config.lock_wait_secs || ctx.config.cancel.load(Ordering::Relaxed) {
                        return Err(format!("files locked by {}", conflicts[0].1));
                    }
                    std::thread::sleep(std::time::Duration::from_secs(2));
                }
                _ => break,
            }
        }
    }
    // Isolation: this agent edits its own worktree.
    let tree = if ctx.isolate && sub.edits {
        match conductor::prepare(ctx.cwd, ctx.wt_base, ctx.run, &sub.id) {
            Ok(branch) => {
                let dir = branch.dir.clone();
                ctx.trees.lock().unwrap().insert(sub.id.clone(), branch);
                Some(dir)
            }
            Err(error) => {
                let _ = ctx.tx.send(Event::Note(format!("{}: no isolated worktree ({}); editing in place", sub.id, clip(&error, 80))));
                None
            }
        }
    } else {
        None
    };
    let inner;
    let c: &Ctx = match &tree {
        Some(dir) => {
            inner = ctx.with_cwd(dir);
            &inner
        }
        None => ctx,
    };
    let result = worker_run(c, sub, finished);
    let _ = ctx.record.lock_release(&holder);
    result
}

fn worker_run(ctx: &Ctx, sub: &Sub, finished: &HashMap<String, Result<String, String>>) -> Result<String, String> {
    let mut prompt = String::new();
    if !ctx.prefix.is_empty() {
        prompt.push_str(ctx.prefix);
        prompt.push_str("\n\n");
    }
    let have: Vec<&str> = sub.deps.iter().filter(|d| matches!(finished.get(*d), Some(Ok(_)))).map(String::as_str).collect();
    if !have.is_empty() {
        let _ = ctx.tx.send(Event::Activity { agent: sub.id.clone(), kind: "memory".into(), detail: format!("results of {}", have.join(", ")) });
    }
    for dep in &sub.deps {
        if let Some(Ok(result)) = finished.get(dep) {
            // Earlier results reach later agents compressed: errors, paths and decisions kept, noise cut.
            let short = lean::compress_handoff(result, 200);
            ctx.ledger.lock().unwrap().saved.add("compress_handoff", lean::tokens_saved(result, &short));
            prompt.push_str(&format!("# Result of {dep}\n{short}\n\n"));
        }
    }
    if ctx.config.focus {
        let note = focus::note(ctx.cwd, &sub.task);
        if !note.is_empty() {
            prompt.push_str(&note);
            prompt.push_str("\n\n");
        }
    }
    if sub.edits {
        let team = team_note(ctx, &sub.id);
        if !team.is_empty() {
            prompt.push_str(&format!("# Team right now\n{team}\n\n"));
        }
        ctx.board.lock().unwrap().push(Row { id: sub.id.clone(), task: sub.task.clone(), files: sub.files.clone(), running: true });
        log_work(ctx, &format!("{} working on: {}", sub.id, clip(&sub.task, 160)), &sub.files);
    }
    prompt.push_str(&format!("# Your task ({})\n{}", sub.id, sub.task));
    let mut result = worker_call(ctx, sub, &prompt);
    if sub.edits {
        if let Some(row) = ctx.board.lock().unwrap().iter_mut().find(|r| r.id == sub.id) {
            row.running = false;
        }
        if let Ok(text) = &result {
            log_work(ctx, &format!("{} finished: {}", sub.id, clip(text, 160)), &sub.files);
        }
    }
    if let Ok(text) = &result
        && ctx.config.second_opinion
        && high_stakes(&sub.task)
        && let Some(differs) = second_opinion(ctx, sub, text)
    {
        result = Ok(format!("{text}\n\n{differs}"));
    }
    result
}

/// An independent plan from a different model, compared with what was done; only disagreements come back.
fn second_opinion(ctx: &Ctx, sub: &Sub, answer: &str) -> Option<String> {
    let first = ctx.models.lock().unwrap().get(&sub.id).cloned()?;
    let other = ctx.config.pick_for(sub.level, &[first.clone()], false).filter(|m| m.id != first)?;
    let mut prompt = String::new();
    if !ctx.prefix.is_empty() {
        prompt.push_str(ctx.prefix);
        prompt.push_str("\n\n");
    }
    prompt.push_str(&format!("# Task\n{}", sub.task));
    let plan = agent_call(ctx, &format!("{}·2nd", sub.id), "second opinion", other, sub.level, SECOND_SYSTEM, &prompt, &sub.task).ok()?.text;
    let judge = ctx.config.models.iter().find(|m| m.enabled && m.in_per_mtok == 0.0 && m.out_per_mtok == 0.0 && !m.edits).unwrap_or(other);
    let compare = format!("# Task\n{}\n\n# Engineer A did\n{}\n\n# Engineer B would\n{}", clip(&sub.task, 400), clip(answer, 1200), clip(&plan, 800));
    let verdict = agent_call(ctx, &format!("{}·cmp", sub.id), "compare", judge, Level::Light, COMPARE_SYSTEM, &compare, "compare approaches").ok()?.text;
    (!verdict.trim().to_lowercase().starts_with("none") && !verdict.trim().is_empty()).then(|| format!("Second opinion ({}) disagrees:\n{}", other.id, verdict.trim()))
}

fn worker_call(ctx: &Ctx, sub: &Sub, prompt: &str) -> Result<String, String> {
    let system = worker_system(ctx.config);
    let mut level = sub.level;
    // Read-only work slightly above what a free local model covers: it drafts, the stronger model
    // only checks, and answers "OK" (a few output tokens) when the draft is right.
    if !sub.edits
        && ctx.config.speculate
        && let Some(local) = ctx.config.models.iter().filter(|m| m.enabled && !m.edits && m.in_per_mtok == 0.0 && m.out_per_mtok == 0.0).max_by_key(|m| m.max_level)
        && level.number() > local.max_level
        && level.number() <= local.max_level + 1
        && let Some(strong) = ctx.config.pick_for(level, &[], false).filter(|m| m.id != local.id)
        && let Ok(draft) = agent_call(ctx, &format!("{}·draft", sub.id), "draft", local, level, &system, prompt, &sub.task)
        && !draft.text.trim().is_empty()
    {
        let check = format!("{prompt}\n\n# Draft answer from a smaller model\n{}\n\nIf the draft is correct and complete, reply with exactly OK. Otherwise reply with the full corrected answer.", draft.text);
        if let Ok(review) = agent_call(ctx, &sub.id, "reviewer", strong, level, REVIEW_SYSTEM, &check, &sub.task) {
            let answer = review.text.trim();
            if answer.eq_ignore_ascii_case("ok") {
                let _ = ctx.tx.send(Event::Note(format!("{}: the draft from {} was accepted; {} only read it", sub.id, local.id, strong.id)));
                return Ok(draft.text);
            }
            if !answer.is_empty() {
                return Ok(review.text);
            }
        }
    }
    let mut avoid: Vec<String> = Vec::new();
    loop {
        // Fixed roles first: subtasks of a split run go to the subagent model, the rest to primary;
        // after a failure, the fallback model.
        let by_role = if ctx.config.pinned.is_some() { None } else if avoid.is_empty() {
            if ctx.split { ctx.config.role("subagent", &avoid) } else { ctx.config.role("primary", &avoid) }
        } else {
            ctx.config.role("fallback", &avoid)
        };
        let Some(spec) = by_role.or_else(|| ctx.config.pick_for(level, &avoid, sub.edits)) else { return Err("no enabled model can take this".into()) };
        match agent_call(ctx, &sub.id, "worker", spec, level, &system, prompt, &sub.task) {
            Ok(done) if !done.text.trim().is_empty() => return Ok(done.text),
            failure => {
                // One retry on a stronger model, as a fresh call: a switch mid-session would lose the cache.
                let reason = failure.err().unwrap_or_else(|| "empty answer".into());
                if ctx.config.cancel.load(Ordering::Relaxed) {
                    return Err("cancelled".into());
                }
                if spec.provider == "codex" && ctx.config.pinned.as_deref() == Some(&spec.id) {
                    return Err(reason);
                }
                avoid.push(spec.id.clone());
                let next = level.up();
                if avoid.len() > 1 || ctx.config.pick_for(next, &avoid, sub.edits).is_none() {
                    return Err(reason);
                }
                let _ = ctx.tx.send(Event::Note(format!("{}: {} failed ({reason}); retrying on a stronger model", sub.id, spec.id)));
                level = next;
            }
        }
    }
}

pub fn run(record: &Record, config: &Config, task: &str, cwd: &Path, tx: &Sender<Event>) -> Result<RunResult, String> {
    run_inner(record, config, task, cwd, tx, None)
}

/// Continues the newest unfinished run from its checkpoint: finished subtasks are not redone.
pub fn resume(record: &Record, config: &Config, cwd: &Path, tx: &Sender<Event>) -> Result<RunResult, String> {
    let cp = checkpoint::newest(record).ok_or("nothing to resume: no run was left unfinished")?;
    resume_from(record, config, cwd, tx, cp)
}

/// Continues from a given checkpoint (also used by replay to restart from an earlier step).
pub fn resume_from(record: &Record, config: &Config, cwd: &Path, tx: &Sender<Event>, cp: checkpoint::Checkpoint) -> Result<RunResult, String> {
    let (task, dir) = (cp.task.clone(), Path::new(&cp.cwd).to_path_buf());
    run_inner(record, config, &task, if dir.is_dir() { &dir } else { cwd }, tx, Some(cp))
}

fn save_checkpoint(record: &Record, key: &str, run: i64, task: &str, cwd: &Path, level: Level, subs: &[Sub], finished: &HashMap<String, Result<String, String>>) {
    let cp = checkpoint::Checkpoint {
        run,
        task: task.to_owned(),
        cwd: cwd.display().to_string(),
        level: level.number(),
        subs: subs.iter().map(|s| checkpoint::SubSave { id: s.id.clone(), task: s.task.clone(), files: s.files.clone(), deps: s.deps.clone(), level: s.level.number(), edits: s.edits }).collect(),
        done: finished.iter().filter_map(|(k, v)| v.as_ref().ok().map(|t| (k.clone(), t.clone()))).collect(),
        at: now(),
        key: key.to_owned(),
    };
    checkpoint::save(&cp);
    record.run_checkpoint_put(&cp);
    replay::append(run, &serde_json::json!({"kind": "checkpoint", "cp": cp}));
}

fn changed_before_dirty(before: &[String]) -> bool {
    !before.is_empty()
}

fn run_inner(record: &Record, config: &Config, task: &str, cwd: &Path, tx: &Sender<Event>, resume: Option<checkpoint::Checkpoint>) -> Result<RunResult, String> {
    let task = task.trim();
    if task.is_empty() {
        return Err("Give me a task".into());
    }
    // A `.cortex.json` in the project changes mode, permissions, pinned model and test command.
    let project_rules = rules::load(cwd);
    let mut owned = config.clone();
    if let Some((r, _)) = &project_rules {
        rules::apply(r, &mut owned);
    }
    let config = &owned;
    let changed_before = gate::changed_files(cwd);
    if config.models.iter().all(|m| !m.enabled) {
        return Err("No models are enabled. Run `cortex-cli models` to see them.".into());
    }
    if let Some(limit) = config.budget_usd_day {
        let spent = record.cortex_spent_since(now() - 86_400).map_err(|e| e.to_string())?;
        if spent >= limit {
            return Err(format!("Daily budget reached (${spent:.2} of ${limit:.2}). Raise it with `cortex-cli budget <dollars>`."));
        }
    }
    let Assessment { score, level: rule_level, mut reasons } = assess(task, &Signals { diff_lines: diff_lines(cwd) }, config.bias);
    let routed = router::route(config, task, &Assessment { score, level: rule_level, reasons: vec![] });
    let level = routed.level;
    if !routed.note.is_empty() {
        reasons.insert(0, format!("{}: {}", routed.by, routed.note));
    }
    let project = cwd.to_str().map(str::to_owned);
    let run = record.cortex_start_run(task, project.as_deref(), &config.mode, level.number(), now()).map_err(|e| e.to_string())?;
    // Everything below also goes to the run's replay log.
    let (log_tx, log_rx) = std::sync::mpsc::channel::<Event>();
    let outer = tx.clone();
    let forwarder = std::thread::spawn(move || {
        for event in log_rx {
            replay::append(run, &replay::event_json(&event));
            let _ = outer.send(event);
        }
    });
    let tx = &log_tx;
    let cp_key = format!("{}-{run}", now());
    let _ = tx.send(Event::RunStarted { run, level, score, reasons, mode: config.mode.clone() });
    if let Some(warning) = forecast::warn(record, config, level.number(), now()) {
        let _ = tx.send(Event::Note(warning));
    }
    let branch = gate::git(cwd, &["rev-parse", "--abbrev-ref", "HEAD"]).trim().to_owned();
    if !branch.is_empty() && branch != "HEAD" {
        let _ = record.cortex_set_branch(run, &branch);
    }
    // The brief budget follows the task's level: easy tasks get a smaller shared memory.
    let budget = lean::brief_budget(level, config.brief_tokens);
    let (brief_part, handoff_part, handoff_saved) = shared_parts(record, task, cwd, budget);
    let mut prefix = clip(&format!("{brief_part}{handoff_part}"), budget * 4);
    if !config.extra_context.trim().is_empty() {
        prefix = format!("{prefix}\n\n{}", config.extra_context.trim()).trim().to_owned();
    }
    if let Some((r, _)) = &project_rules {
        let text = rules::context(r);
        if !text.is_empty() {
            prefix = format!("{prefix}\n\n{text}").trim().to_owned();
        }
    }
    let project_id = cwd.to_str().and_then(|p| record.resolve_project(p).ok().flatten());
    let conflicting = decisions::conflicts(record, project_id, task, now());
    for line in &conflicting {
        let _ = tx.send(Event::Note(format!("heads up: {line}")));
    }
    if !conflicting.is_empty() {
        prefix = format!("{prefix}\n\n# Recorded decisions this task may go against\n- {}\nIf the task really requires going against one, say so first in your answer instead of silently doing it.", conflicting.join("\n- ")).trim().to_owned();
    }
    {
        let hash = |t: &str| Sha256::digest(t.as_bytes()).iter().take(6).map(|b| format!("{b:02x}")).collect::<String>();
        let rules_text = project_rules.as_ref().map(|(r, _)| rules::context(r)).unwrap_or_default();
        let _ = record.cortex_prefix_add(run, project.as_deref(), &hash(&rules_text), &hash(&brief_part), &hash(&handoff_part), &hash(config.extra_context.trim()), providers::estimate_tokens(&prefix), now());
    }
    let _ = tx.send(Event::Activity {
        agent: "memory".into(),
        kind: "memory".into(),
        detail: if prefix.is_empty() { "nothing relevant in cortexOS yet".into() } else { format!("shared memory from cortexOS, about {} tokens, given to every agent", providers::estimate_tokens(&prefix)) },
    });
    let mut saved = Tally::default();
    saved.add("drop_repeats", handoff_saved);
    let ledger = Mutex::new(Ledger { saved, ..Ledger::default() });
    let board = Mutex::new(Vec::new());
    let client = format!("cortex-cli/run{run}");
    let models = Mutex::new(HashMap::new());
    let trees = Mutex::new(HashMap::new());
    let wt_base = Config::path().map(|p| p.with_file_name("worktrees")).unwrap_or_else(|_| std::env::temp_dir().join("cortex-worktrees"));
    let in_git = !gate::git(cwd, &["rev-parse", "--git-dir"]).trim().is_empty();
    let ask = config.approval == "ask";
    if ask && !in_git {
        return Err("Approval mode `ask` holds changes on a git branch, so this folder needs to be a git repository. Use `/approval edits` here, or `git init`.".into());
    }
    let isolate = (config.isolate || ask) && in_git;
    let mut ctx = Ctx { record, config, cwd, tx, run, ledger: &ledger, prefix: &prefix, board: &board, client: &client, models: &models, trees: &trees, isolate: false, wt_base: &wt_base, split: false };

    // Easy work skips the planner: planning is tokens too.
    let planner = if level >= Level::Heavy { config.pick_orchestrator(level) } else { None };
    let mut subs: Vec<Sub> = vec![Sub { id: "main".into(), task: task.to_owned(), files: vec![], deps: vec![], level, edits: routed.edits }];
    if let (Some(planner), None) = (planner, &resume) {
        let mut prompt = String::new();
        if !prefix.is_empty() {
            prompt.push_str(&prefix);
            prompt.push_str("\n\n");
        }
        prompt.push_str(&format!(
            "# Task\n{task}\n\nSplit it into at most {} subtasks that different engineers can do, in parallel where they do not depend on each other. \
Reply with JSON only: {{\"subtasks\":[{{\"id\":\"a\",\"task\":\"self-contained instruction\",\"files\":[\"paths it will touch\"],\"deps\":[\"ids it needs first\"],\"level\":1,\"edits\":true}}]}} \
where level is 1 (trivial) to 4 (hard). Use a single subtask if the work is not separable.",
            config.max_subtasks
        ));
        match agent_call(&ctx, "planner", "orchestrator", planner, level, PLANNER_SYSTEM, &prompt, task) {
            Ok(done) => match parse_plan(&done.text, config, level) {
                Some(plan) => subs = plan,
                None => {
                    let _ = tx.send(Event::Note("the planner's reply was not a plan; running the task as one piece".into()));
                }
            },
            Err(error) => {
                let _ = tx.send(Event::Note(format!("planning failed ({error}); running the task as one piece")));
            }
        }
    }
    ctx.isolate = isolate && (ask || subs.iter().filter(|s| s.edits).count() >= 2);
    ctx.split = subs.len() >= 2;
    let mut finished: HashMap<String, Result<String, String>> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    if let Some(cp) = &resume {
        subs = cp.subs.iter().map(|s| Sub { id: s.id.clone(), task: s.task.clone(), files: s.files.clone(), deps: s.deps.clone(), level: Level::from_number(s.level as i64), edits: s.edits }).collect();
        for sub in &subs {
            if let Some(text) = cp.done.get(&sub.id) {
                finished.insert(sub.id.clone(), Ok(text.clone()));
                order.push(sub.id.clone());
            }
        }
        let _ = tx.send(Event::Note(format!("resuming: {} of {} subtasks were already done", order.len(), subs.len())));
    }
    save_checkpoint(record, &cp_key, run, task, cwd, level, &subs, &finished);
    let _ = tx.send(Event::Planned { subtasks: subs.iter().map(|s| (s.id.clone(), clip(&s.task, 100), s.level.number())).collect() });

    let all_ids: HashSet<String> = subs.iter().map(|s| s.id.clone()).collect();
    let mut pending: Vec<Sub> = subs.iter().filter(|s| !finished.contains_key(&s.id)).cloned().collect();
    while !pending.is_empty() {
        if config.cancel.load(Ordering::Relaxed) {
            for sub in pending.drain(..) {
                order.push(sub.id.clone());
                finished.insert(sub.id, Err("cancelled".into()));
            }
            break;
        }
        let mut claimed: HashSet<String> = HashSet::new();
        let (mut wave, mut rest): (Vec<Sub>, Vec<Sub>) = (Vec::new(), Vec::new());
        for sub in pending {
            let ready = sub.deps.iter().all(|dep| finished.contains_key(dep) || !all_ids.contains(dep));
            let clash = sub.files.iter().any(|file| claimed.contains(file));
            if ready && !clash && wave.len() < config.parallel.max(1) {
                claimed.extend(sub.files.iter().cloned());
                wave.push(sub);
            } else {
                rest.push(sub);
            }
        }
        if wave.is_empty() {
            // A dependency cycle: break it by running the first one.
            wave.push(rest.remove(0));
        }
        pending = rest;
        let results: Vec<(String, Result<String, String>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = wave.iter().map(|sub| scope.spawn(|| (sub.id.clone(), worker(&ctx, sub, &finished)))).collect();
            handles.into_iter().map(|h| h.join().unwrap_or_else(|_| ("?".into(), Err("agent crashed".into())))).collect()
        });
        for (id, result) in results {
            order.push(id.clone());
            finished.insert(id, result);
        }
        save_checkpoint(record, &cp_key, run, task, cwd, level, &subs, &finished);
    }

    // Isolated agents: merge their branches one at a time, testing after each.
    let mut integrated = false;
    let mut isolation_notes: Vec<String> = Vec::new();
    if ctx.isolate {
        let mut ready: Vec<conductor::Branch> = Vec::new();
        for id in &order {
            let Some(branch) = trees.lock().unwrap().remove(id) else { continue };
            if finished.get(id).is_some_and(|r| r.is_ok()) && conductor::commit_all(&branch.dir, &format!("cortex: {id}")) {
                ready.push(branch);
            } else {
                conductor::cleanup(cwd, &branch);
            }
        }
        let leftovers: Vec<conductor::Branch> = trees.lock().unwrap().drain().map(|(_, b)| b).collect();
        for branch in &leftovers {
            conductor::cleanup(cwd, branch);
        }
        if !ready.is_empty() {
            let limit = std::time::Duration::from_secs(300);
            let mut check = |dir: &Path| match gate::test_command(config, dir).filter(|_| config.test_gate) {
                Some(mut command) => gate::run(&mut command, limit, &config.cancel),
                None => (true, String::new()),
            };
            match conductor::integrate(cwd, &wt_base, run, &ready, &mut check) {
                Ok(done) => {
                    for branch in &ready {
                        if done.merged.contains(&branch.id) {
                            conductor::cleanup(cwd, branch);
                        }
                    }
                    for (id, why) in &done.dropped {
                        isolation_notes.push(format!("⚠ {id} was left out: {why} (its branch cortex/{run}-{id} is kept)"));
                    }
                    if ask {
                        if done.merged.is_empty() {
                            isolation_notes.push("nothing to approve: no agent changed any files".into());
                        } else {
                            let h = held::Held { run, task: task.to_owned(), repo: cwd.display().to_string(), branch: done.branch.clone(), dir: done.dir.display().to_string(), merged: done.merged.clone() };
                            held::save(&h);
                            let files = held::files(&h);
                            isolation_notes.push(format!("{} branch(es) merged and tested on `{}` in {}: merge it when ready; held for your approval, nothing changed in your checkout.\n{}\n/approve (all), /approve <file>, or /reject", done.merged.len(), done.branch, done.dir.display(), held::stat(&h).trim_end()));
                            let _ = files;
                        }
                    } else {
                    match conductor::land(cwd, &done) {
                        Ok(true) => isolation_notes.push(format!("merged {} agent branch(es) into your checkout after testing each", done.merged.len())),
                        Ok(false) => isolation_notes.push(format!("{} branch(es) merged and tested on `{}` in {}: merge it when ready (your checkout has uncommitted changes or nothing merged)", done.merged.len(), done.branch, done.dir.display())),
                        Err(error) => isolation_notes.push(format!("could not merge into your checkout: {}", clip(&error, 120))),
                    }
                    }
                    integrated = true;
                }
                Err(error) => isolation_notes.push(format!("could not integrate agent branches: {}", clip(&error, 160))),
            }
        }
    }

    // Checks on what the editing agents left behind.
    let mut checks: Vec<String> = isolation_notes;
    let mut tests_failed = false;
    let edited = subs.iter().any(|s| s.edits) && finished.values().any(|r| r.is_ok()) && !config.cancel.load(Ordering::Relaxed);
    let changed_now = if edited { gate::changed_files(cwd) } else { vec![] };
    if !changed_now.is_empty() {
        if let Some((r, _)) = &project_rules {
            let fresh: Vec<String> = changed_now.iter().filter(|f| !changed_before.contains(f)).cloned().collect();
            let bad = rules::violations(r, &fresh);
            if !bad.is_empty() {
                checks.push(format!("⚠ edited protected files: {} (undo with `git checkout -- <file>`)", bad.join(", ")));
            }
        }
        if config.test_gate
            && !integrated
            && let Some(mut command) = gate::test_command(config, cwd)
        {
            let _ = tx.send(Event::Note("running the project's tests".into()));
            let limit = std::time::Duration::from_secs(300);
            let (passed, tail) = gate::run(&mut command, limit, &config.cancel);
            if passed {
                checks.push("tests passed".into());
            } else {
                let _ = tx.send(Event::Note("tests failed; one fix attempt".into()));
                let fix = Sub { id: "fix".into(), task: "fix the failing tests".into(), files: vec![], deps: vec![], level: level.max(Level::Standard), edits: true };
                let prompt = format!("{}\n\n# Tests failed after the changes\n{tail}\n\n# Your task (fix)\nFix this failure with the smallest change. Do not weaken or delete tests.", prefix);
                let fixed = worker_call(&ctx, &fix, &prompt).is_ok();
                let (again, tail2) = match gate::test_command(config, cwd) {
                    Some(mut c) => gate::run(&mut c, limit, &config.cancel),
                    None => (false, String::new()),
                };
                if again {
                    checks.push(format!("tests failed at first, passed after a fix{}", if fixed { "" } else { " (fix agent reported an error)" }));
                } else {
                    tests_failed = true;
                    checks.push(format!("✗ tests still failing:\n{}", tail2.trim()));
                }
            }
        }
        let diff = gate::git(cwd, &["diff", "HEAD"]);
        let mut found = gate::scan_diff(&diff);
        if let Some(review) = gate::model_review(config, &diff, cwd) {
            found.push(format!("local review: {review}"));
        }
        if !found.is_empty() {
            checks.push(format!("review found:\n- {}", found.join("\n- ")));
        }
    }

    let failed: Vec<&String> = order.iter().filter(|id| finished[*id].is_err()).collect();
    let text = if subs.len() > 1 {
        let mut report = String::new();
        for id in &order {
            match &finished[id] {
                Ok(result) => report.push_str(&format!("## {id}\n{}\n\n", clip(result, 1500))),
                Err(error) => report.push_str(&format!("## {id}\nFAILED: {error}\n\n")),
            }
        }
        match planner {
            Some(planner) if failed.len() < subs.len() => {
                let prompt = format!("# Task\n{task}\n\n# Results\n{report}");
                agent_call(&ctx, "planner", "orchestrator", planner, level, SYNTH_SYSTEM, &prompt, "combine results").map(|d| d.text).unwrap_or(report)
            }
            _ => report,
        }
    } else {
        match &finished["main"] {
            Ok(text) => text.clone(),
            Err(error) => format!("FAILED: {error}"),
        }
    };
    if !integrated && !changed_before_dirty(&changed_before) && config.approval != "plan" {
        let stat = gate::git(cwd, &["diff", "--shortstat"]);
        if !stat.trim().is_empty() {
            checks.push(format!("changed:{}", stat.trim_end()));
        }
    }
    if config.approval == "auto" && !integrated && failed.is_empty() && !tests_failed && !checks.iter().any(|c| c.starts_with("⚠ edited protected")) {
        if !changed_before.is_empty() {
            checks.push("auto mode left the changes uncommitted: your checkout already had uncommitted changes".into());
        } else if !gate::changed_files(cwd).is_empty() {
            gate::git(cwd, &["add", "-A"]);
            let message = format!("cortex: {}", task.chars().take(60).collect::<String>());
            let committed = std::process::Command::new("git").current_dir(cwd).args(["-c", "user.name=cortex", "-c", "user.email=cortex@local", "commit", "-q", "-m", &message]).output().map(|o| o.status.success()).unwrap_or(false);
            if committed {
                checks.push(format!("committed {} (undo with `git revert HEAD`)", gate::git(cwd, &["rev-parse", "--short", "HEAD"]).trim()));
            }
        }
    }
    for check in &checks {
        let kind = if check.starts_with("⚠ edited protected files") { "protected_files" } else if check.starts_with('✗') { "tests_failing" } else if check.starts_with("review found") { "review" } else if check.starts_with('⚠') { "branch_dropped" } else if check.contains("branch(es) merged and tested on") { "merge_ready" } else { continue };
        let bad: Vec<String> = if kind == "protected_files" { check.split(": ").nth(1).and_then(|f| f.split(" (undo").next()).map(|f| f.split(", ").map(str::to_owned).collect()).unwrap_or_default() } else { vec![] };
        record.cortex_approval_add(run, kind, &clip(check.lines().next().unwrap_or_default(), 120), check, &bad, &cwd.display().to_string(), now());
    }
    if text.contains("Second opinion (") {
        record.cortex_approval_add(run, "disagreement", "A second model disagrees", text.split("Second opinion (").nth(1).unwrap_or_default(), &[], "", now());
    }
    let text = if checks.is_empty() { text } else { format!("{text}\n\n{}", checks.join("\n")) };
    let ok = failed.is_empty() && !tests_failed;
    let ledger = ledger.into_inner().unwrap();
    if !ledger.saved.is_empty() {
        let path = record.savings_path();
        let mut total = Tally::load(&path);
        total.merge(&ledger.saved);
        let _ = total.save(&path);
    }
    let files: Vec<&str> = subs.iter().flat_map(|s| s.files.iter().map(String::as_str)).collect();
    let _ = record.log_agent_event(
        "cortex-cli",
        &Memory {
            kind: "handoff",
            summary: &format!("{} → {}", clip(task, 300), clip(&text, 800)),
            outcome: Some(if ok { "success" } else if failed.len() < subs.len() { "partial" } else { "failure" }),
            files,
            commands: vec![],
            next_steps: None,
            project_path: project.as_deref(),
        },
        now(),
    );
    if ok {
        checkpoint::remove(run);
        record.run_checkpoint_done(&cp_key);
        if let Some(old) = &resume {
            checkpoint::remove(old.run);
            record.run_checkpoint_done(&old.key);
        }
    }
    let _ = record.cortex_finish_run(run, if ok { "ok" } else { "failed" }, now());
    if ok {
        for name in distill::run(record, config, now()) {
            let _ = tx.send(Event::Note(format!("noticed a repeated kind of task and wrote the skill {name} (synced to your devices)")));
        }
    }
    let _ = tx.send(Event::Finished { run, ok, text: text.clone(), cost: ledger.cost, baseline: ledger.baseline, tokens: ledger.tokens_in + ledger.tokens_out });
    drop(log_tx);
    let _ = forwarder.join();
    // With cloud sync on, the run log goes to the bucket and the local copy is removed.
    if record.cloud_configured()
        && let (Ok(store), Some(file)) = (record.cloud_store(), replay::path(run))
        && file.exists()
        && let Err(error) = record.cloud_archive_runlog(&store, run, &file)
    {
        eprintln!("cloud: could not archive run {run}: {error}");
    }
    Ok(RunResult { run_id: run, ok, text, cost: ledger.cost, baseline: ledger.baseline, tokens_in: ledger.tokens_in, tokens_out: ledger.tokens_out, level })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cortex::models::Config;
    use std::sync::mpsc::channel;

    /// A fake model: answers a planning request with a two-subtask plan, anything else with an echo.
    fn fake(directory: &Path) -> String {
        let script = directory.join("model.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\nin=$(cat)\ncase \"$in\" in\n*'\"subtasks\"'*) echo '{\"subtasks\":[{\"id\":\"a\",\"task\":\"rename a variable\",\"files\":[\"x.rs\"],\"level\":1},{\"id\":\"b\",\"task\":\"design the storage layer\",\"files\":[\"y.rs\"],\"level\":3},{\"id\":\"c\",\"task\":\"touch x again\",\"files\":[\"x.rs\"],\"deps\":[\"a\"],\"level\":1}]}';;\n*FAILME*) echo 'boom' >&2; exit 1;;\n*) echo \"done: $(echo \"$in\" | tail -1 | cut -c1-40)\";;\nesac\n",
        )
        .unwrap();
        format!("sh {}", script.display())
    }

    fn command(id: &str, level: (u8, u8), price: f64, orchestrator: bool, line: &str) -> ModelSpec {
        ModelSpec { id: id.into(), provider: "command".into(), model: String::new(), command: Some(line.into()), base_url: None, key_env: None, min_level: level.0, max_level: level.1, in_per_mtok: price, out_per_mtok: price, orchestrator, edits: false, enabled: true, effort: None }
    }

    #[test]
    fn roles_override_cost_picking_and_subtasks_go_to_the_subagent() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let line = fake(directory.path());
        let config = Config {
            models: vec![command("cheap", (1, 2), 1.0, false, &line), command("big", (3, 4), 20.0, true, &line)],
            primary: Some("big".into()),
            subagent: Some("cheap".into()),
            ..Config::default()
        };
        let (tx, rx) = channel();
        let task = "Redesign the whole codebase's storage layer end to end: find the race condition, optimize performance, and migrate from scratch";
        let result = run(&record, &config, task, directory.path(), &tx).unwrap();
        assert!(result.ok, "{result:?}");
        let started: Vec<(String, String)> = rx.try_iter().filter_map(|e| match e { Event::AgentStarted { agent, model, .. } => Some((agent, model)), _ => None }).collect();
        let model_of = |agent: &str| started.iter().find(|(a, _)| a == agent).map(|(_, m)| m.clone()).unwrap();
        assert_eq!(model_of("planner"), "big");
        // Subtask b is level 3, which cost-based picking gives to "big"; the subagent role overrides that.
        assert_eq!(model_of("a"), "cheap");
        assert_eq!(model_of("b"), "cheap");
        assert_eq!(model_of("c"), "cheap");
    }

    #[test]
    fn plans_routes_each_subtask_by_level_runs_them_and_remembers() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let line = fake(directory.path());
        let config = Config { models: vec![command("cheap", (1, 2), 1.0, false, &line), command("big", (3, 4), 20.0, true, &line)], ..Config::default() };
        let (tx, rx) = channel();
        let task = "Redesign the whole codebase's storage layer end to end: find the race condition, optimize performance, and migrate from scratch";
        let result = run(&record, &config, task, directory.path(), &tx).unwrap();
        assert!(result.ok, "{result:?}");
        let events: Vec<Event> = rx.try_iter().collect();
        let started: Vec<(String, String)> = events.iter().filter_map(|e| match e { Event::AgentStarted { agent, model, .. } => Some((agent.clone(), model.clone())), _ => None }).collect();
        let model_of = |agent: &str| started.iter().find(|(a, _)| a == agent).map(|(_, m)| m.clone()).unwrap();
        assert_eq!(model_of("planner"), "big");
        assert_eq!(model_of("a"), "cheap");
        assert_eq!(model_of("b"), "big");
        assert_eq!(model_of("c"), "cheap");
        // planner + three workers + the combining call
        assert_eq!(started.len(), 5, "{started:?}");
        let usage = record.cortex_usage(0, 5).unwrap();
        assert_eq!(usage["totals"]["calls"], 5);
        assert!(usage["totals"]["saved_usd"].as_f64().unwrap() > 0.0, "{usage:#}");
        // The run left a handoff in the shared memory for the next agent.
        let handoff = record.latest_handoff(None).unwrap().expect("handoff");
        assert!(handoff["text"].as_str().unwrap().contains("outcome: success"));
        // Each editing agent announced what it works on, where other agents (and the next run) can see it.
        let work = record.agent_events(&crate::agent_memory::EventFilter { kind: Some("work"), since: 0, limit: 20, ..Default::default() }, false).unwrap();
        assert!(work.iter().filter(|e| e["text"].as_str().unwrap_or("").contains("working on")).count() >= 3, "{work:?}");
        // Same task again. The first run added to the shared memory, so prompts that include it
        // changed and rightly miss the cache; any prompt that did not change is answered from it.
        let (tx, rx) = channel();
        run(&record, &config, task, directory.path(), &tx).unwrap();
        let cached = rx.try_iter().filter(|e| matches!(e, Event::AgentDone { cached: true, .. })).count();
        assert!(cached >= 1, "cached {cached}");
    }

    #[test]
    fn easy_tasks_skip_the_planner_and_failures_escalate_once() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let line = fake(directory.path());
        let config = Config { models: vec![command("cheap", (1, 2), 1.0, false, &format!("{line}")), command("big", (3, 4), 20.0, true, &line)], ..Config::default() };
        let (tx, rx) = channel();
        let result = run(&record, &config, "rename the variable x in src/a.rs", directory.path(), &tx).unwrap();
        assert!(result.ok);
        let roles: Vec<String> = rx.try_iter().filter_map(|e| match e { Event::AgentStarted { role, .. } => Some(role), _ => None }).collect();
        assert_eq!(roles, vec!["worker".to_owned()], "no planner for a light task");

        // The cheap model fails on this prompt; a stronger model gets a fresh try.
        let failing = Config { models: vec![command("cheap", (1, 2), 1.0, false, "echo boom >&2; exit 1"), command("big", (3, 4), 20.0, true, &line)], ..Config::default() };
        let (tx, rx) = channel();
        let result = run(&record, &failing, "rename the variable y in src/b.rs", directory.path(), &tx).unwrap();
        assert!(result.ok && result.text.starts_with("done:"), "{result:?}");
        assert!(rx.try_iter().any(|e| matches!(e, Event::Note(note) if note.contains("retrying"))));
        let report = record.cortex_usage(0, 1).unwrap();
        let attempts = report["recent_runs"][0]["agents"].as_array().unwrap();
        assert_eq!(attempts.len(), 2);
        assert_eq!(attempts[0]["status"], "error");
        assert_eq!(attempts[0]["tokens_in"], 0);
        assert_eq!(attempts[1]["tokens_in"], result.tokens_in);
    }

    #[test]
    fn the_daily_budget_stops_a_run_before_it_starts() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let line = fake(directory.path());
        let config = Config { models: vec![command("cheap", (1, 4), 1_000_000.0, true, &line)], budget_usd_day: Some(0.000001), ..Config::default() };
        let (tx, _rx) = channel();
        run(&record, &config, "rename x in a.rs", directory.path(), &tx).unwrap();
        let error = run(&record, &config, "rename y in b.rs", directory.path(), &tx).unwrap_err();
        assert!(error.contains("Daily budget"), "{error}");
    }

    #[test]
    fn plans_parse_leniently_and_fall_back_when_they_do_not() {
        let config = Config::default();
        let plan = parse_plan("Sure!\n```json\n{\"subtasks\":[{\"task\":\"one\"},{\"id\":\"z\",\"task\":\"two\",\"level\":9}]}\n```", &config, Level::Frontier).unwrap();
        assert_eq!((plan[0].id.as_str(), plan[1].id.as_str(), plan[1].level), ("t1", "z", Level::Frontier));
        assert!(parse_plan("no plan here", &config, Level::Heavy).is_none());
        assert!(parse_plan("{\"subtasks\":[]}", &config, Level::Heavy).is_none());
    }

    #[test]
    fn the_profile_reaches_agents_once_in_the_shared_prefix() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let mut profile = crate::cortex::profile::Profile::default();
        profile.set("editor", "neovim");
        profile.save(&record.profile_path()).unwrap();
        let (brief, handoff, _) = shared_parts(&record, "fix the parser", directory.path(), 300);
        let prefix = format!("{brief}{handoff}");
        assert_eq!(prefix.matches("Profile:").count(), 1, "{prefix}");
        assert!(prefix.contains("editor: neovim"));
    }
}
