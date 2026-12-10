//! Pilot: cortex-cli working through a backlog on its own.
//!
//! The loop: read the backlog and the skills, write a snapshot (the "mise"), have a scheduler
//! turn it into orders, check the orders, run them (each in its own git worktree, stages in
//! sequence, stages sharing a `group` in parallel), merge or hold the result, and go round again.
//!
//! Skills are `SKILL.md` files. One with a `schedule:` line (plain prose, not cron) is something the
//! scheduler may dispatch by itself; one without is only used when an order names it. Playbooks
//! (see `playbook.rs`) are ready-made stage lists for common jobs.

use super::conductor::git;
use super::held::{self, Held};
use super::models::Config;
use super::playbook;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct PilotConfig {
    /// `auto` merges finished work, `supervised` holds it for `/approve`, `manual` also waits for `pilot go` before running.
    pub mode: String,
    /// Orders worked on at once (each in its own worktree).
    pub max_parallel: usize,
    /// Extra attempts for an order whose stage failed.
    pub retries: u32,
    /// Seconds between rounds while the loop is waiting for work.
    pub poll_secs: u64,
    /// Where skills live, first match wins.
    pub skill_paths: Vec<String>,
    /// Markdown checklist used as the backlog when no adapter is set.
    pub backlog: String,
    /// Shell commands: `sync` prints one JSON item per line, `done` gets the item id as `$1`.
    pub adapter_sync: Option<String>,
    pub adapter_done: Option<String>,
    /// Prepend the short working principles to every stage.
    pub principles: bool,
}

impl Default for PilotConfig {
    fn default() -> Self {
        Self {
            mode: "supervised".into(),
            max_parallel: 2,
            retries: 1,
            poll_secs: 30,
            skill_paths: vec![".agents/skills".into(), ".claude/skills".into()],
            backlog: "brain/todos.md".into(),
            adapter_sync: None,
            adapter_done: None,
            principles: true,
        }
    }
}

// ───────────────────────── skills

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub schedule: Option<String>,
    pub body: String,
}

/// `SKILL.md` text: `---` frontmatter with name, description and an optional schedule, then the prompt.
pub fn parse_skill(text: &str) -> Option<Skill> {
    let rest = text.trim_start().strip_prefix("---")?;
    let (front, body) = rest.split_once("\n---")?;
    let (mut name, mut description, mut schedule) = (String::new(), String::new(), None);
    for line in front.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = v.trim().trim_matches(|c| c == '"' || c == '\'').to_owned();
        match k.trim() {
            "name" => name = v,
            "description" => description = v,
            "schedule" if !v.is_empty() => schedule = Some(v),
            _ => {}
        }
    }
    if name.is_empty() {
        return None;
    }
    Some(Skill { name, description, schedule, body: body.trim().to_owned() })
}

pub fn skills(project: &Path, cfg: &PilotConfig) -> Vec<Skill> {
    let mut found: Vec<Skill> = Vec::new();
    for path in &cfg.skill_paths {
        let root = if let Some(rest) = path.strip_prefix("~/") { std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(rest) } else { project.join(path) };
        let Ok(entries) = std::fs::read_dir(&root) else { continue };
        let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        dirs.sort();
        for dir in dirs {
            let Some(skill) = std::fs::read_to_string(dir.join("SKILL.md")).ok().and_then(|t| parse_skill(&t)) else { continue };
            if !found.iter().any(|s| s.name == skill.name) {
                found.push(skill);
            }
        }
    }
    found
}

// ───────────────────────── state

pub fn state_dir(project: &Path) -> PathBuf {
    let hash: String = Sha256::digest(project.display().to_string().as_bytes()).iter().take(4).map(|b| format!("{b:02x}")).collect();
    let base = Config::path().ok().map(|p| p.with_file_name("pilot")).unwrap_or_else(|| std::env::temp_dir().join("cortex-pilot"));
    let dir = base.join(hash);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

fn clip(text: &str, n: usize) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n { one } else { format!("{}…", one.chars().take(n).collect::<String>()) }
}

fn write_atomic(path: &Path, text: &str) {
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

// ───────────────────────── events

const KEEP_EVENTS: usize = 200;
const BRIEF_EVENTS: usize = 50;

/// Appends one event. The log keeps the newest 200.
pub fn emit(dir: &Path, kind: &str, payload: Value) {
    use std::io::Write;
    let path = dir.join("events.ndjson");
    let line = json!({"ts": now(), "type": kind, "payload": payload}).to_string();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{line}");
    }
    let all = events(dir, usize::MAX);
    if all.len() > KEEP_EVENTS + 50 {
        let keep: Vec<String> = all[all.len() - KEEP_EVENTS..].iter().map(Value::to_string).collect();
        write_atomic(&path, &(keep.join("\n") + "\n"));
    }
}

pub fn events(dir: &Path, last: usize) -> Vec<Value> {
    let all: Vec<Value> = std::fs::read_to_string(dir.join("events.ndjson")).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let skip = all.len().saturating_sub(last);
    all.into_iter().skip(skip).collect()
}

// ───────────────────────── backlog

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub title: String,
}

fn item_id(title: &str) -> String {
    Sha256::digest(title.trim().as_bytes()).iter().take(4).map(|b| format!("{b:02x}")).collect()
}

fn checkbox(line: &str) -> Option<(bool, &str)> {
    let t = line.trim_start().trim_start_matches(|c: char| c == '-' || c == '*' || c.is_ascii_digit() || c == '.').trim_start();
    let (done, rest) = if let Some(r) = t.strip_prefix("[ ]") { (false, r) } else if let Some(r) = t.strip_prefix("[x]").or_else(|| t.strip_prefix("[X]")) { (true, r) } else { return None };
    let title = rest.trim();
    (!title.is_empty()).then_some((done, title))
}

fn shell(project: &Path, script: &str, arg: Option<&str>) -> Result<String, String> {
    let mut c = std::process::Command::new("sh");
    c.current_dir(project).args(["-c", script, "sh"]);
    if let Some(a) = arg {
        c.arg(a);
    }
    let out = c.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(clip(&String::from_utf8_lossy(&out.stderr), 160));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Open backlog items, from the adapter's `sync` script (one JSON object per line with `id` and
/// `title`; `status: done` hides it) or from the markdown checklist.
pub fn backlog(project: &Path, cfg: &PilotConfig) -> Result<Vec<Item>, String> {
    if let Some(sync) = &cfg.adapter_sync {
        let out = shell(project, sync, None).map_err(|e| format!("adapter sync failed: {e}"))?;
        return Ok(out.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v["status"].as_str() != Some("done")).filter_map(|v| Some(Item { id: v["id"].as_str().map(str::to_owned).or_else(|| v["id"].as_i64().map(|n| n.to_string()))?, title: v["title"].as_str()?.to_owned() })).collect());
    }
    let text = std::fs::read_to_string(project.join(&cfg.backlog)).or_else(|_| std::fs::read_to_string(project.join("TODO.md"))).unwrap_or_default();
    Ok(text.lines().filter_map(checkbox).filter(|(done, _)| !done).map(|(_, t)| Item { id: item_id(t), title: t.to_owned() }).collect())
}

fn mark_done(project: &Path, cfg: &PilotConfig, id: &str) {
    if let Some(script) = &cfg.adapter_done {
        let _ = shell(project, script, Some(id));
        return;
    }
    for name in [cfg.backlog.as_str(), "TODO.md"] {
        let path = project.join(name);
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let mut changed = false;
        let lines: Vec<String> = text.lines().map(|l| match checkbox(l) {
            Some((false, t)) if !changed && item_id(t) == id => { changed = true; l.replacen("[ ]", "[x]", 1) }
            _ => l.to_owned(),
        }).collect();
        if changed {
            let _ = std::fs::write(&path, lines.join("\n") + "\n");
            return;
        }
    }
}

pub fn add_to_backlog(project: &Path, cfg: &PilotConfig, title: &str) -> Result<String, String> {
    let path = project.join(&cfg.backlog);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut text = std::fs::read_to_string(&path).unwrap_or_default();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("- [ ] {}\n", title.trim()));
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(item_id(title))
}

// ───────────────────────── orders

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Stage {
    pub skill: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub group: u32,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default = "pending")]
    pub status: String,
    #[serde(default)]
    pub result: String,
}

fn pending() -> String {
    "pending".into()
}

/// status: proposed (waiting for `pilot go`), pending, active, held (finished, waiting for approval),
/// completed, failed, cancelled.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Order {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub rationale: String,
    #[serde(default)]
    pub backlog_id: Option<String>,
    pub stages: Vec<Stage>,
    #[serde(default = "pending")]
    pub status: String,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub note: String,
}

pub fn load_orders(dir: &Path) -> Vec<Order> {
    std::fs::read_to_string(dir.join("orders.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save_orders(dir: &Path, orders: &[Order]) {
    write_atomic(&dir.join("orders.json"), &serde_json::to_string_pretty(orders).unwrap_or_default());
}

fn stage(skill: &str, prompt: &str, group: u32) -> Stage {
    Stage { skill: skill.into(), prompt: prompt.into(), group, model: None, status: pending(), result: String::new() }
}

/// The prompt a stage runs with: a skill's body (yours wins over the built-in), then the job.
fn stage_task(order: &Order, st: &Stage, skills: &[Skill], principles: bool) -> String {
    let body = skills.iter().find(|s| s.name == st.skill).map(|s| s.body.clone()).or_else(|| playbook::builtin(&st.skill).map(str::to_owned)).unwrap_or_default();
    let mut text = String::new();
    if principles {
        text.push_str(playbook::PRINCIPLES);
        text.push_str("\n\n");
    }
    if !body.is_empty() {
        text.push_str(&body);
        text.push_str("\n\n");
    }
    text.push_str(&format!("Job: {}\n", order.title));
    if !order.rationale.is_empty() {
        text.push_str(&format!("Why: {}\n", order.rationale));
    }
    if !st.prompt.is_empty() {
        text.push_str(&format!("{}\n", st.prompt));
    }
    // What earlier stages of this order found, so a later stage does not start cold.
    for done in order.stages.iter().filter(|s| s.status == "completed" && s.group < st.group && !s.result.is_empty()) {
        text.push_str(&format!("\nEarlier ({}): {}\n", done.skill, clip(&done.result, 600)));
    }
    text
}

/// Checks scheduler output against the skills that exist. Returns the orders that can run and a
/// note for each thing left out.
pub fn validate(raw: &Value, skills: &[Skill], taken: &[String]) -> (Vec<Order>, Vec<String>) {
    let (mut orders, mut notes) = (Vec::new(), Vec::new());
    for o in raw["orders"].as_array().cloned().unwrap_or_default() {
        let title = o["title"].as_str().unwrap_or_default().trim().to_owned();
        if title.is_empty() {
            notes.push("an order without a title was dropped".into());
            continue;
        }
        let backlog_id = o["backlog_id"].as_str().map(str::to_owned);
        if backlog_id.as_ref().is_some_and(|b| taken.contains(b)) {
            notes.push(format!("`{title}` already has an order"));
            continue;
        }
        let mut stages: Vec<Stage> = Vec::new();
        if let Some(name) = o["playbook"].as_str() {
            match playbook::stages(name, o["workers"].as_u64().unwrap_or(3) as usize) {
                Some(s) => stages = s,
                None => notes.push(format!("`{title}`: no playbook named {name}")),
            }
        }
        for s in o["stages"].as_array().cloned().unwrap_or_default() {
            let name = s["skill"].as_str().or_else(|| s["do"].as_str()).unwrap_or_default();
            if !skills.iter().any(|k| k.name == name) && playbook::builtin(name).is_none() {
                notes.push(format!("`{title}`: stage skill `{name}` is not registered, so the stage was dropped"));
                continue;
            }
            let mut st = stage(name, s["prompt"].as_str().unwrap_or_default(), s["group"].as_u64().unwrap_or(stages.len() as u64) as u32);
            st.model = s["model"].as_str().map(str::to_owned);
            stages.push(st);
        }
        if stages.is_empty() {
            notes.push(format!("`{title}` had no usable stages"));
            continue;
        }
        stages.sort_by_key(|s| s.group);
        let id = o["id"].as_str().map(str::to_owned).unwrap_or_else(|| format!("o{}", item_id(&format!("{title}{}", now()))));
        orders.push(Order { id, title, rationale: o["rationale"].as_str().unwrap_or_default().to_owned(), backlog_id, stages, status: pending(), attempts: 0, note: String::new() });
    }
    (orders, notes)
}

// ───────────────────────── snapshot and scheduler

pub fn mise(project: &Path, dir: &Path, cfg: &PilotConfig, config: &Config, skills: &[Skill], items: &[Item], orders: &[Order]) -> Value {
    let active: Vec<Value> = orders.iter().filter(|o| matches!(o.status.as_str(), "active" | "pending" | "proposed" | "held")).map(|o| json!({"id": o.id, "title": o.title, "status": o.status, "backlog_id": o.backlog_id})).collect();
    let history: Vec<Value> = orders.iter().rev().filter(|o| matches!(o.status.as_str(), "completed" | "failed")).take(10).map(|o| json!({"title": o.title, "status": o.status, "note": o.note})).collect();
    let mut warnings = Vec::new();
    if skills.iter().all(|s| s.schedule.is_none()) {
        warnings.push("no skill has a `schedule:` line, so the playbooks decide the stages");
    }
    json!({
        "project": project.display().to_string(),
        "mode": cfg.mode,
        "backlog": items,
        "active": active,
        "capacity": {"max_parallel": cfg.max_parallel, "free": cfg.max_parallel.saturating_sub(orders.iter().filter(|o| o.status == "active").count())},
        "recent_history": history,
        "task_types": skills.iter().filter(|s| s.schedule.is_some()).map(|s| json!({"skill": s.name, "description": s.description, "schedule": s.schedule})).collect::<Vec<_>>(),
        "playbooks": playbook::NAMES,
        "models": config.models.iter().filter(|m| m.enabled).map(|m| json!({"id": m.id, "levels": [m.min_level, m.max_level]})).collect::<Vec<_>>(),
        "recent_events": events(dir, BRIEF_EVENTS),
        "warnings": warnings,
    })
}

const SCHEDULER: &str = "You are the scheduler. You never touch code. Read the snapshot and decide which backlog items to start now. \
Reply with JSON only: {\"orders\":[{\"title\":\"...\",\"rationale\":\"one sentence\",\"backlog_id\":\"<id from the backlog>\",\"playbook\":\"<one of playbooks>\" , \"workers\":3,\"stages\":[{\"skill\":\"...\",\"prompt\":\"...\",\"group\":0}]}]}. \
Use either `playbook` or explicit `stages` (stages sharing a group run in parallel, groups run in order). Only use skills listed under task_types or the playbook stage names. Skip items that already have an active order. Start at most `capacity.free` orders. Empty list if nothing should start.";

pub fn parse_json_object(text: &str) -> Option<Value> {
    let (a, b) = (text.find('{')?, text.rfind('}')?);
    serde_json::from_str(text.get(a..=b)?).ok()
}

/// What to start when no model is asked or its answer is unusable: one order per backlog item, with
/// the playbook that fits its wording.
pub fn fallback(items: &[Item], taken: &[String], free: usize) -> Value {
    let orders: Vec<Value> = items.iter().filter(|i| !taken.contains(&i.id)).take(free).map(|i| {
        let pb = playbook::pick(&i.title);
        json!({"title": i.title, "rationale": format!("playbook `{pb}` fits the wording"), "backlog_id": i.id, "playbook": pb})
    }).collect();
    json!({"orders": orders})
}

// ───────────────────────── running

pub trait Runner: Sync {
    /// Runs one agent task in `cwd`. Returns (ok, text, run id).
    fn run(&self, task: &str, cwd: &Path, approval: &str, model: Option<&str>) -> Result<(bool, String, i64), String>;
    /// A one-shot question to the scheduler model. None when no model could answer.
    fn ask(&self, system: &str, prompt: &str) -> Option<String>;
}

pub struct Ctx<'a> {
    pub project: &'a Path,
    pub dir: &'a Path,
    pub cfg: &'a PilotConfig,
    pub skills: &'a [Skill],
    pub runner: &'a dyn Runner,
    pub log: &'a (dyn Fn(&str) + Sync),
    pub merge_lock: &'a Mutex<()>,
}

fn is_git(path: &Path) -> bool {
    git(path, &["rev-parse", "--git-dir"]).0
}

fn commit_all(dir: &Path, message: &str) -> bool {
    git(dir, &["add", "-A"]);
    if git(dir, &["status", "--porcelain"]).1.trim().is_empty() {
        return false;
    }
    git(dir, &["-c", "user.name=cortex pilot", "-c", "user.email=pilot@cortex.local", "commit", "-q", "-m", message]).0
}

fn worktree(repo: &Path, path: &Path, branch: &str) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(path);
    git(repo, &["worktree", "prune"]);
    git(repo, &["branch", "-D", branch]);
    let (ok, out) = git(repo, &["worktree", "add", "-q", "-b", branch, &path.display().to_string(), "HEAD"]);
    if ok { Ok(()) } else { Err(format!("could not make a worktree: {}", clip(&out, 120))) }
}

fn remove_worktree(repo: &Path, path: &Path, branch: &str) {
    git(repo, &["worktree", "remove", "--force", &path.display().to_string()]);
    git(repo, &["branch", "-D", branch]);
}

/// Runs the stages of one group. More than one in a group means parallel, each in a worktree of its
/// own that is merged back into the order's tree afterwards, one at a time.
fn run_group(ctx: &Ctx, order: &Order, tree: &Path, in_git: bool, idxs: &[usize], approval: &str) -> Vec<(usize, Result<(bool, String, i64), String>)> {
    let task_for = |i: usize| stage_task(order, &order.stages[i], ctx.skills, ctx.cfg.principles);
    if idxs.len() == 1 || !in_git {
        return idxs.iter().map(|&i| (i, ctx.runner.run(&task_for(i), tree, approval, order.stages[i].model.as_deref()))).collect();
    }
    let base = ctx.dir.join("wt");
    let results: Vec<(usize, String, std::path::PathBuf, Result<(bool, String, i64), String>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = idxs.iter().map(|&i| {
            let branch = format!("pilot/{}-s{i}", order.id);
            let path = base.join(format!("{}-s{i}", order.id));
            let task = task_for(i);
            let model = order.stages[i].model.clone();
            scope.spawn(move || {
                let made = worktree(tree, &path, &branch);
                let res = match made { Ok(()) => ctx.runner.run(&task, &path, approval, model.as_deref()), Err(e) => Err(e) };
                if res.is_ok() { commit_all(&path, &format!("pilot: stage {i}")); }
                (i, branch, path, res)
            })
        }).collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut out = Vec::new();
    for (i, branch, path, res) in results {
        let merged = match &res {
            Ok((true, _, _)) => {
                let (ok, msg) = git(tree, &["-c", "user.name=cortex pilot", "-c", "user.email=pilot@cortex.local", "merge", "--no-ff", "-q", "-m", &format!("pilot: stage {i}"), &branch]);
                if ok { Ok(()) } else { git(tree, &["merge", "--abort"]); Err(format!("stage {i} conflicted with a sibling stage: {}", clip(&msg, 100))) }
            }
            _ => Ok(()),
        };
        remove_worktree(tree, &path, &branch);
        out.push((i, match merged { Ok(()) => res, Err(e) => { emit(ctx.dir, "merge.conflict", json!({"order": order.id, "stage": i})); Ok((false, e, 0)) } }));
    }
    out
}

/// Works one order from where it stands. Finished stages are not redone on a retry.
pub fn run_order(ctx: &Ctx, order: &mut Order) {
    order.status = "active".into();
    emit(ctx.dir, "order.started", json!({"order": order.id, "title": order.title}));
    let in_git = is_git(ctx.project);
    let approval = if ctx.cfg.mode == "auto" { "edits" } else { "edits" };
    let branch = format!("pilot/{}", order.id);
    let tree = ctx.dir.join("wt").join(&order.id);
    if in_git {
        // Keep a retry's earlier work: only build the worktree if it is missing.
        if !tree.exists() {
            if let Err(e) = worktree(ctx.project, &tree, &branch) {
                order.status = "failed".into();
                order.note = e;
                emit(ctx.dir, "order.failed", json!({"order": order.id, "why": order.note}));
                return;
            }
        }
    }
    let workdir: &Path = if in_git { &tree } else { ctx.project };
    let mut groups: Vec<u32> = order.stages.iter().map(|s| s.group).collect();
    groups.dedup();
    let mut last_run = 0;
    for g in groups {
        let idxs: Vec<usize> = order.stages.iter().enumerate().filter(|(_, s)| s.group == g && s.status != "completed").map(|(i, _)| i).collect();
        if idxs.is_empty() {
            continue;
        }
        for &i in &idxs {
            order.stages[i].status = "active".into();
            (ctx.log)(&format!("  ▸ {} · {}", order.title, order.stages[i].skill));
        }
        let snapshot = order.clone();
        let results = run_group(ctx, &snapshot, workdir, in_git, &idxs, approval);
        let mut failed = false;
        for (i, res) in results {
            let (ok, text, run) = match res { Ok(r) => r, Err(e) => (false, e, 0) };
            if run != 0 { last_run = run; }
            order.stages[i].status = if ok { "completed" } else { "failed" }.into();
            order.stages[i].result = clip(&text, 1500);
            log_work(ctx.dir, &order.id, &order.stages[i], ok);
            emit(ctx.dir, if ok { "stage.completed" } else { "stage.failed" }, json!({"order": order.id, "skill": order.stages[i].skill, "summary": clip(&text, 200)}));
            failed |= !ok;
        }
        if in_git {
            commit_all(workdir, &format!("pilot: {}", clip(&order.title, 60)));
        }
        if failed {
            order.attempts += 1;
            let why = order.stages.iter().find(|s| s.status == "failed").map(|s| format!("{} failed: {}", s.skill, clip(&s.result, 120))).unwrap_or_default();
            if order.attempts <= ctx.cfg.retries {
                for s in order.stages.iter_mut().filter(|s| s.status == "failed") { s.status = pending(); }
                order.status = pending();
                order.note = format!("retrying after: {why}");
                emit(ctx.dir, "order.requeued", json!({"order": order.id, "why": why}));
            } else {
                order.status = "failed".into();
                order.note = why;
                emit(ctx.dir, "order.failed", json!({"order": order.id, "why": order.note}));
                if in_git { remove_worktree(ctx.project, &tree, &branch); }
            }
            return;
        }
    }
    finish_order(ctx, order, in_git, &tree, &branch, last_run);
}

fn finish_order(ctx: &Ctx, order: &mut Order, in_git: bool, tree: &Path, branch: &str, run: i64) {
    let done = |order: &mut Order, status: &str, note: String| {
        order.status = status.into();
        order.note = note;
    };
    if !in_git {
        done(order, "completed", "ran in place (not a git repository)".into());
    } else if git(ctx.project, &["diff", "--name-only", &format!("HEAD...{branch}")]).1.trim().is_empty() {
        remove_worktree(ctx.project, tree, branch);
        done(order, "completed", "no file changes".into());
    } else if ctx.cfg.mode == "auto" {
        let _guard = ctx.merge_lock.lock().unwrap_or_else(|e| e.into_inner());
        if !git(ctx.project, &["status", "--porcelain"]).1.trim().is_empty() {
            let h = Held { run: hold_id(order, run), task: order.title.clone(), repo: ctx.project.display().to_string(), branch: branch.into(), dir: tree.display().to_string(), merged: vec![] };
            held::save(&h);
            done(order, "held", "your checkout has uncommitted changes, so the result is held for /approve".into());
        } else {
            let (ok, msg) = git(ctx.project, &["-c", "user.name=cortex pilot", "-c", "user.email=pilot@cortex.local", "merge", "--no-ff", "-q", "-m", &format!("pilot: {}", clip(&order.title, 60)), branch]);
            if ok {
                remove_worktree(ctx.project, tree, branch);
                done(order, "completed", "merged".into());
            } else {
                git(ctx.project, &["merge", "--abort"]);
                emit(ctx.dir, "merge.conflict", json!({"order": order.id}));
                let h = Held { run: hold_id(order, run), task: order.title.clone(), repo: ctx.project.display().to_string(), branch: branch.into(), dir: tree.display().to_string(), merged: vec![] };
                held::save(&h);
                done(order, "held", format!("merge conflict, held for you: {}", clip(&msg, 100)));
            }
        }
    } else {
        let h = Held { run: hold_id(order, run), task: order.title.clone(), repo: ctx.project.display().to_string(), branch: branch.into(), dir: tree.display().to_string(), merged: vec![] };
        held::save(&h);
        done(order, "held", "finished; /held shows the diff, /approve merges it, /reject discards it".into());
    }
    emit(ctx.dir, if order.status == "failed" { "order.failed" } else { "order.completed" }, json!({"order": order.id, "status": order.status, "note": order.note}));
    if order.status == "completed" {
        if let Some(id) = &order.backlog_id {
            mark_done(ctx.project, ctx.cfg, id);
        }
    }
}

/// `/approve` finds held changes by run id; a pilot order without one gets a stable number of its own.
fn hold_id(order: &Order, run: i64) -> i64 {
    if run > 0 { run } else { i64::from_str_radix(&item_id(&order.id), 16).unwrap_or(1) }
}

fn log_work(dir: &Path, order: &str, st: &Stage, ok: bool) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("worklog.tsv")) {
        let _ = writeln!(f, "{}\t{}\t{}\t{}\t{}", now(), order, st.skill, if ok { "ok" } else { "failed" }, clip(&st.result, 160).replace('\t', " "));
    }
}

pub fn work_log(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("worklog.tsv")).unwrap_or_default()
}

// ───────────────────────── the real runner

/// Runs stages through the normal orchestration (routing, memory, tests) and asks the scheduler
/// question of the cheapest enabled model.
pub struct Real<'a> {
    pub record: &'a crate::Record,
    pub config: &'a Config,
    /// Where the scheduler runs: an empty folder, so it can never edit your code.
    pub scratch: PathBuf,
}

impl Runner for Real<'_> {
    fn run(&self, task: &str, cwd: &Path, _approval: &str, model: Option<&str>) -> Result<(bool, String, i64), String> {
        let mut config = self.config.clone();
        // The pilot already isolates and holds work; inside a stage agents just edit (or only read).
        let read_only = ["Do not edit files."].iter().any(|m| task.contains(m));
        config.set_approval(if read_only { "plan" } else { "edits" });
        config.isolate = false;
        if let Some(m) = model.filter(|m| config.models.iter().any(|x| x.id == *m)) {
            config.pinned = Some(m.to_owned());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let drain = std::thread::spawn(move || for _ in rx {});
        let result = super::persist::run(self.record, &config, task, cwd, &tx);
        drop(tx);
        let _ = drain.join();
        result.map(|r| (r.ok, r.text, r.run_id))
    }

    fn ask(&self, system: &str, prompt: &str) -> Option<String> {
        let enabled = || self.config.models.iter().filter(|m| m.enabled);
        // A model that edits files in its working folder is a last resort for a question.
        let spec = enabled().filter(|m| !m.edits).min_by_key(|m| m.max_level).or_else(|| enabled().min_by_key(|m| m.max_level))?;
        let _ = std::fs::create_dir_all(&self.scratch);
        super::providers::complete(spec, self.config, system, prompt, &self.scratch).ok().map(|c| c.text)
    }
}

// ───────────────────────── the loop

pub enum Round {
    Worked(usize),
    Idle,
}

/// One pass: sync the backlog, schedule, check, dispatch what is ready. Returns how many orders ran.
pub fn round(ctx: &Ctx, config: &Config) -> Result<Round, String> {
    let mut orders = load_orders(ctx.dir);
    let items = backlog(ctx.project, ctx.cfg)?;
    let taken: Vec<String> = orders.iter().filter(|o| o.status != "cancelled").filter_map(|o| o.backlog_id.clone()).collect();
    let free = ctx.cfg.max_parallel.saturating_sub(orders.iter().filter(|o| matches!(o.status.as_str(), "active")).count()).max(1);
    if items.iter().any(|i| !taken.contains(&i.id)) {
        let snapshot = mise(ctx.project, ctx.dir, ctx.cfg, config, ctx.skills, &items, &orders);
        write_atomic(&ctx.dir.join("mise.json"), &serde_json::to_string_pretty(&snapshot).unwrap_or_default());
        let asked = ctx.runner.ask(SCHEDULER, &snapshot.to_string()).and_then(|t| parse_json_object(&t));
        let raw = asked.clone().unwrap_or_else(|| fallback(&items, &taken, free));
        let (mut fresh, mut notes) = validate(&raw, ctx.skills, &taken);
        if fresh.is_empty() && asked.is_some() && !notes.is_empty() {
            // The scheduler's answer was unusable: fall back to the playbooks rather than stall.
            let (f, n) = validate(&fallback(&items, &taken, free), ctx.skills, &taken);
            fresh = f;
            notes.extend(n);
        }
        for n in notes {
            emit(ctx.dir, "order.dropped", json!({"why": n}));
            (ctx.log)(&format!("  ! {n}"));
        }
        for o in fresh.iter_mut().take(free) {
            if ctx.cfg.mode == "manual" { o.status = "proposed".into(); }
            emit(ctx.dir, "order.created", json!({"order": o.id, "title": o.title, "by": if asked.is_some() { "scheduler" } else { "playbook" }}));
            orders.push(o.clone());
        }
        save_orders(ctx.dir, &orders);
    }
    let ready: Vec<usize> = orders.iter().enumerate().filter(|(_, o)| o.status == "pending").map(|(i, _)| i).collect();
    if ready.is_empty() {
        return Ok(Round::Idle);
    }
    let mut count = 0;
    for chunk in ready.chunks(ctx.cfg.max_parallel.max(1)) {
        let mut batch: Vec<Order> = chunk.iter().map(|&i| orders[i].clone()).collect();
        std::thread::scope(|scope| {
            for o in batch.iter_mut() {
                scope.spawn(move || run_order(ctx, o));
            }
        });
        for (&i, o) in chunk.iter().zip(batch) {
            (ctx.log)(&format!("  {} {} — {}", if o.status == "failed" { "✗" } else { "✓" }, o.title, o.status));
            orders[i] = o;
            count += 1;
        }
        save_orders(ctx.dir, &orders);
    }
    Ok(Round::Worked(count))
}

fn lock_pid(dir: &Path) -> Option<u32> {
    let pid: u32 = std::fs::read_to_string(dir.join("pilot.lock")).ok()?.trim().parse().ok()?;
    std::process::Command::new("kill").args(["-0", &pid.to_string()]).output().ok().filter(|o| o.status.success()).map(|_| pid)
}

/// Runs rounds until nothing is left (or, with `once`, a single round).
pub fn run_loop(ctx: &Ctx, config: &Config, once: bool) -> Result<String, String> {
    if let Some(pid) = lock_pid(ctx.dir) {
        if pid != std::process::id() {
            return Err(format!("A pilot is already running here (pid {pid}). `cortex-cli pilot stop` ends it."));
        }
    }
    std::fs::write(ctx.dir.join("pilot.lock"), std::process::id().to_string()).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(ctx.dir.join("stop"));
    emit(ctx.dir, "loop.started", json!({"once": once}));
    let (mut total, mut idle_rounds) = (0, 0);
    let result = loop {
        if ctx.dir.join("stop").exists() { break Ok("stopped".to_owned()); }
        write_atomic(&ctx.dir.join("state"), "running");
        match round(ctx, config) {
            Ok(Round::Worked(n)) => { total += n; idle_rounds = 0; }
            Ok(Round::Idle) => idle_rounds += 1,
            Err(e) => break Err(e),
        }
        let waiting = load_orders(ctx.dir).iter().any(|o| matches!(o.status.as_str(), "proposed" | "pending"));
        if once || (idle_rounds >= 1 && !waiting && backlog(ctx.project, ctx.cfg).map(|b| b.is_empty()).unwrap_or(true)) {
            break Ok(if once { "one round done".to_owned() } else { "backlog empty".to_owned() });
        }
        if idle_rounds > 0 {
            write_atomic(&ctx.dir.join("state"), "idle");
            for _ in 0..ctx.cfg.poll_secs.max(1) {
                if ctx.dir.join("stop").exists() { break; }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
    };
    write_atomic(&ctx.dir.join("state"), "stopped");
    let _ = std::fs::remove_file(ctx.dir.join("pilot.lock"));
    emit(ctx.dir, "loop.stopped", json!({"orders_run": total}));
    result.map(|why| format!("{why}: {total} order(s) run"))
}

pub fn status(dir: &Path) -> String {
    let orders = load_orders(dir);
    let count = |s: &str| orders.iter().filter(|o| o.status == s).count();
    let state = if lock_pid(dir).is_some() { std::fs::read_to_string(dir.join("state")).unwrap_or_default() } else { "stopped".into() };
    format!("loop: {}\nactive {} · queued {} · proposed {} · held {} · completed {} · failed {}", state.trim(), count("active"), count("pending"), count("proposed"), count("held"), count("completed"), count("failed"))
}

/// Everything under the state folder except the log of past work.
pub fn reset(dir: &Path) -> Result<String, String> {
    if lock_pid(dir).is_some() {
        return Err("The pilot is running; stop it first".into());
    }
    for f in ["orders.json", "events.ndjson", "mise.json", "state"] {
        let _ = std::fs::remove_file(dir.join(f));
    }
    Ok("pilot state cleared (the work log and your backlog are kept)".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fake {
        calls: AtomicUsize,
        fail_first: bool,
        answer: Option<String>,
    }

    impl Runner for Fake {
        fn run(&self, task: &str, cwd: &Path, _a: &str, _m: Option<&str>) -> Result<(bool, String, i64), String> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            if self.fail_first && n == 0 {
                return Ok((false, "boom".into(), 1));
            }
            // Each task leaves its own file so parallel stages never collide.
            let name = format!("out-{n}.txt");
            std::fs::write(cwd.join(name), task).map_err(|e| e.to_string())?;
            Ok((true, "done".into(), 5))
        }
        fn ask(&self, _s: &str, _p: &str) -> Option<String> {
            self.answer.clone()
        }
    }

    fn sandbox() {
        static HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        let dir = HOME.get_or_init(|| tempfile::tempdir().unwrap());
        // Held changes and config live under the data home; keep tests out of the real one.
        unsafe { std::env::set_var("CORTEXOS_DATA_HOME", dir.path()) };
    }

    fn repo() -> tempfile::TempDir {
        sandbox();
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        assert!(git(p, &["init", "-q", "-b", "main"]).0);
        std::fs::create_dir_all(p.join("brain")).unwrap();
        std::fs::write(p.join("brain/todos.md"), "# todo\n- [ ] fix the login bug\n- [x] old thing\n- [ ] add a dark mode\n").unwrap();
        git(p, &["add", "."]);
        assert!(git(p, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "i"]).0);
        d
    }

    fn ctx<'a>(project: &'a Path, dir: &'a Path, cfg: &'a PilotConfig, runner: &'a dyn Runner, lock: &'a Mutex<()>) -> Ctx<'a> {
        Ctx { project, dir, cfg, skills: &[], runner, log: &|_| {}, merge_lock: lock }
    }

    #[test]
    fn skills_parse_and_the_first_path_wins() {
        let s = parse_skill("---\nname: review\ndescription: \"checks work\"\nschedule: After a change lands\n---\nLook hard.").unwrap();
        assert_eq!((s.name.as_str(), s.schedule.as_deref(), s.body.as_str()), ("review", Some("After a change lands"), "Look hard."));
        assert!(parse_skill("no frontmatter").is_none());
        let d = tempfile::tempdir().unwrap();
        for (dir, body) in [(".agents/skills/a", "first"), (".claude/skills/a", "second")] {
            std::fs::create_dir_all(d.path().join(dir)).unwrap();
            std::fs::write(d.path().join(dir).join("SKILL.md"), format!("---\nname: a\n---\n{body}")).unwrap();
        }
        let found = skills(d.path(), &PilotConfig::default());
        assert_eq!((found.len(), found[0].body.as_str()), (1, "first"));
    }

    #[test]
    fn backlog_reads_checkboxes_and_marks_items_done() {
        let d = repo();
        let cfg = PilotConfig::default();
        let items = backlog(d.path(), &cfg).unwrap();
        assert_eq!(items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["fix the login bug", "add a dark mode"]);
        mark_done(d.path(), &cfg, &items[0].id);
        assert_eq!(backlog(d.path(), &cfg).unwrap().len(), 1);
        let adapter = PilotConfig { adapter_sync: Some("printf '{\"id\":7,\"title\":\"from issues\"}\\n{\"id\":8,\"title\":\"closed\",\"status\":\"done\"}\\n'".into()), ..Default::default() };
        assert_eq!(backlog(d.path(), &adapter).unwrap(), vec![Item { id: "7".into(), title: "from issues".into() }]);
    }

    #[test]
    fn events_are_kept_and_trimmed() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..260 {
            emit(d.path(), "x", json!({"i": i}));
        }
        let all = events(d.path(), usize::MAX);
        assert!(all.len() <= KEEP_EVENTS + 50 && all.len() >= KEEP_EVENTS);
        assert_eq!(events(d.path(), 3).last().unwrap()["payload"]["i"], 259);
    }

    #[test]
    fn validation_drops_unknown_skills_and_duplicates() {
        let raw = json!({"orders": [
            {"title": "a", "backlog_id": "1", "stages": [{"skill": "nope"}]},
            {"title": "b", "backlog_id": "2", "stages": [{"skill": "execute"}]},
            {"title": "c", "backlog_id": "3", "playbook": "bugfix"},
            {"title": "d", "backlog_id": "taken", "playbook": "bugfix"},
            {"title": "e", "playbook": "unknown"},
        ]});
        let (orders, notes) = validate(&raw, &[], &["taken".into()]);
        assert_eq!(orders.iter().map(|o| o.title.as_str()).collect::<Vec<_>>(), ["b", "c"]);
        assert_eq!(notes.len(), 5, "{notes:?}");
    }

    #[test]
    fn supervised_orders_run_in_a_worktree_and_wait_for_approval() {
        let d = repo();
        let state = tempfile::tempdir().unwrap();
        let (cfg, lock) = (PilotConfig { mode: "supervised".into(), max_parallel: 1, ..Default::default() }, Mutex::new(()));
        let runner = Fake { calls: AtomicUsize::new(0), fail_first: false, answer: None };
        let c = ctx(d.path(), state.path(), &cfg, &runner, &lock);
        let Round::Worked(n) = round(&c, &Config::default()).unwrap() else { panic!("nothing ran") };
        assert!(n >= 1);
        let orders = load_orders(state.path());
        assert!(orders.iter().all(|o| o.status == "held"), "{:?}", orders.iter().map(|o| (&o.status, &o.note)).collect::<Vec<_>>());
        assert!(git(d.path(), &["status", "--porcelain"]).1.trim().is_empty(), "checkout untouched");
        assert!(held::find(None).is_some());
    }

    #[test]
    fn auto_merges_marks_the_item_done_and_retries_a_failed_stage() {
        let d = repo();
        let state = tempfile::tempdir().unwrap();
        let (cfg, lock) = (PilotConfig { mode: "auto".into(), max_parallel: 1, retries: 1, ..Default::default() }, Mutex::new(()));
        let runner = Fake { calls: AtomicUsize::new(0), fail_first: true, answer: Some(json!({"orders": [{"title": "fix the login bug", "backlog_id": item_id("fix the login bug"), "stages": [{"skill": "execute"}]}]}).to_string()) };
        let c = ctx(d.path(), state.path(), &cfg, &runner, &lock);
        let _ = round(&c, &Config::default()).unwrap();
        assert_eq!(load_orders(state.path())[0].status, "pending", "first attempt failed and was requeued");
        assert!(events(state.path(), 50).iter().any(|e| e["type"] == "order.requeued"));
        let _ = round(&c, &Config::default()).unwrap();
        let orders = load_orders(state.path());
        assert_eq!(orders[0].status, "completed", "{:?}", orders[0].note);
        assert!(std::fs::read_dir(d.path()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("out-")), "merged into the checkout");
        assert!(!backlog(d.path(), &cfg).unwrap().iter().any(|i| i.title == "fix the login bug"), "ticked off");
    }

    #[test]
    fn stages_in_one_group_run_in_parallel_and_merge_back() {
        let d = repo();
        let state = tempfile::tempdir().unwrap();
        let (cfg, lock) = (PilotConfig { mode: "auto".into(), ..Default::default() }, Mutex::new(()));
        let runner = Fake { calls: AtomicUsize::new(0), fail_first: false, answer: Some(json!({"orders": [{"title": "swarm it", "stages": [{"skill": "execute", "group": 0, "prompt": "a"}, {"skill": "execute", "group": 0, "prompt": "bb"}, {"skill": "review", "group": 1}]}]}).to_string()) };
        let c = ctx(d.path(), state.path(), &cfg, &runner, &lock);
        let _ = round(&c, &Config::default()).unwrap();
        let o = &load_orders(state.path())[0];
        assert_eq!((o.status.as_str(), o.stages.iter().filter(|s| s.status == "completed").count()), ("completed", 3), "{:?}", o.note);
        assert!(std::fs::read_dir(d.path()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("out-")).count() >= 3);
    }
}

/// `cortex-cli pilot ...`. Returns what to print.
pub fn command(record: &crate::Record, config: &Config, project: &Path, args: &[&str], log: &(dyn Fn(&str) + Sync)) -> Result<String, String> {
    let dir = state_dir(project);
    let cfg = &config.pilot;
    let skills = skills(project, cfg);
    let lock = Mutex::new(());
    let real = Real { record, config, scratch: dir.join("scratch") };
    let ctx = Ctx { project, dir: &dir, cfg, skills: &skills, runner: &real, log, merge_lock: &lock };
    let set_status = |id: &str, from: &[&str], to: &str| -> Result<String, String> {
        let mut orders = load_orders(&dir);
        let target = orders.iter_mut().filter(|o| from.contains(&o.status.as_str()) && (id.is_empty() || o.id == id)).collect::<Vec<_>>();
        if target.is_empty() { return Err(format!("no order to change{}", if id.is_empty() { "" } else { " with that id" })); }
        let n = target.len();
        for o in target { o.status = to.into(); o.attempts = 0; }
        save_orders(&dir, &orders);
        Ok(format!("{n} order(s) now {to}"))
    };
    match args.first().copied() {
        Some("start") => run_loop(&ctx, config, args.contains(&"--once")),
        Some("once") => run_loop(&ctx, config, true),
        None | Some("status") => Ok(status(&dir)),
        Some("stop") => { std::fs::write(dir.join("stop"), "").map_err(|e| e.to_string())?; Ok("asked the loop to stop after the current stage".into()) }
        Some("orders") => {
            let orders = load_orders(&dir);
            if orders.is_empty() { return Ok("no orders yet".into()); }
            Ok(orders.iter().map(|o| format!("{:<10} {:<9} {}{}\n    {}", o.id, o.status, o.title, if o.note.is_empty() { String::new() } else { format!("  ({})", o.note) }, o.stages.iter().map(|s| format!("{}[{}]{}", s.skill, s.group, match s.status.as_str() { "completed" => "✓", "failed" => "✗", "active" => "…", _ => "" })).collect::<Vec<_>>().join(" → "))).collect::<Vec<_>>().join("\n"))
        }
        Some("skills") => Ok(if skills.is_empty() { format!("no skills found under {} (built-in stages still work)", cfg.skill_paths.join(", ")) } else { skills.iter().map(|s| format!("{:<16} {}{}", s.name, s.description, s.schedule.as_ref().map(|t| format!("\n    schedule: {t}")).unwrap_or_default())).collect::<Vec<_>>().join("\n") }),
        Some("playbooks") => Ok(playbook::NAMES.iter().map(|n| format!("{n:<10} {}", playbook::stages(n, 3).unwrap().iter().map(|s| format!("{}[{}]", s.skill, s.group)).collect::<Vec<_>>().join(" → "))).collect::<Vec<_>>().join("\n")),
        Some("plan") => {
            let title = args[1..].join(" ");
            if title.is_empty() { return Err("pilot plan <job>".into()); }
            let name = playbook::pick(&title);
            Ok(format!("playbook {name}: {}", playbook::stages(name, 3).unwrap().iter().map(|s| format!("{}[{}]", s.skill, s.group)).collect::<Vec<_>>().join(" → ")))
        }
        Some("add") => {
            let title = args[1..].join(" ");
            if title.is_empty() { return Err("pilot add <job>".into()); }
            add_to_backlog(project, cfg, &title).map(|id| format!("added to {} ({id})", cfg.backlog))
        }
        Some(verb @ ("run" | "swarm" | "arena" | "feature" | "bugfix" | "refactor" | "review" | "research")) => {
            // One job now, outside the backlog: `pilot run <job>`, `pilot swarm 4 <job>`, `pilot arena 3 <job>`.
            let mut rest = &args[1..];
            let workers = rest.first().and_then(|n| n.parse::<usize>().ok()).inspect(|_| rest = &rest[1..]).unwrap_or(3);
            let title = rest.join(" ");
            if title.is_empty() { return Err(format!("pilot {verb} [workers] <job>")); }
            let name = if verb == "run" { playbook::pick(&title) } else { verb };
            if verb == "review" && title.is_empty() { return Err("pilot review <what to review>".into()); }
            let raw = json!({"orders": [{"title": title, "playbook": name, "workers": workers, "rationale": format!("playbook {name}")}]});
            let (fresh, notes) = validate(&raw, &skills, &[]);
            let mut orders = load_orders(&dir);
            orders.extend(fresh);
            save_orders(&dir, &orders);
            if cfg.mode == "manual" { if let Some(o) = orders.last_mut() { o.status = "proposed".into(); } save_orders(&dir, &orders); return Ok("queued; `pilot go` to start it".into()); }
            let _ = notes;
            run_loop(&ctx, config, true)
        }
        Some("go") => set_status(args.get(1).copied().unwrap_or(""), &["proposed"], "pending"),
        Some("retry") => set_status(args.get(1).copied().unwrap_or(""), &["failed"], "pending"),
        Some("drop") => { let id = args.get(1).copied().ok_or("pilot drop <order id>")?; set_status(id, &["proposed", "pending", "failed"], "cancelled") }
        Some("event") => match args.get(1).copied() {
            Some("emit") => {
                let kind = args.get(2).ok_or("pilot event emit <type> [json]")?;
                let payload = args.get(3).map(|p| serde_json::from_str::<Value>(p).map_err(|e| format!("payload is not JSON: {e}"))).transpose()?.unwrap_or(Value::Null);
                emit(&dir, kind, payload);
                Ok(format!("emitted {kind}; the scheduler sees it in the next snapshot"))
            }
            _ => Ok(events(&dir, 20).iter().map(|e| format!("{} {} {}", e["ts"], e["type"].as_str().unwrap_or(""), e["payload"])).collect::<Vec<_>>().join("\n")),
        },
        Some("mise") => { let items = backlog(project, cfg)?; Ok(serde_json::to_string_pretty(&mise(project, &dir, cfg, config, &skills, &items, &load_orders(&dir))).unwrap_or_default()) }
        Some("log") => Ok(work_log(&dir)),
        Some("reset") => reset(&dir),
        Some("mode") => Err("set it with `cortex-cli pilot-mode auto|supervised|manual`".into()),
        Some(other) => Err(format!("pilot {other}: try start, once, status, orders, skills, playbooks, plan, add, run, swarm, arena, go, retry, drop, event, mise, log, stop, reset")),
    }
}
