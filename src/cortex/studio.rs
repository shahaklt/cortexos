//! Everything the desktop "Cortex Studio" draws, as one JSON snapshot (plus the few actions it
//! can take). Reads only what cortexOS already records, so it costs no tokens and no new capture.
//! The brain map's regions are a fixed vocabulary shared with the QML: planning, coding,
//! research, review, testing, memory.

use super::models::Config;
use super::{forecast, replay};
use crate::Record;
use rusqlite::{Result, params};
use serde_json::{Value, json};

pub const REGIONS: [&str; 6] = ["planning", "coding", "research", "review", "testing", "memory"];

/// The brain region an agent's work belongs to.
pub fn region_for(role: &str, task: &str) -> &'static str {
    let t = format!("{role} {task}").to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if has(&["plan", "orchestrat", "design", "architect", "decompose"]) {
        "planning"
    } else if has(&["test", "fix the failing", "ci "]) {
        "testing"
    } else if has(&["review", "audit", "compare", "second opinion", "reviewer"]) {
        "review"
    } else if has(&["research", "search", "read", "explain", "find", "investigate", "summar", "draft"]) {
        "research"
    } else if has(&["memory", "note", "remember", "handoff", "decision"]) {
        "memory"
    } else {
        "coding"
    }
}

fn rows(record: &Record, sql: &str, args: &[&dyn rusqlite::ToSql], f: impl Fn(&rusqlite::Row) -> Result<Value>) -> Vec<Value> {
    record
        .read(|db| {
            let mut statement = db.prepare(sql)?;
            statement.query_map(args, |r| f(r))?.collect()
        })
        .unwrap_or_default()
}

impl Record {
    pub fn cortex_approval_add(&self, run: i64, kind: &str, title: &str, detail: &str, files: &[String], cwd: &str, now: i64) {
        let _ = self.writer.lock().unwrap().execute(
            "INSERT INTO cortex_approvals(run_id, kind, title, detail, files, cwd, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![run, kind, title, detail, serde_json::to_string(files).unwrap_or_default(), cwd, now],
        );
    }

    pub fn cortex_log_read(&self, entry_id: i64, client: &str, now: i64) {
        let _ = self.writer.lock().unwrap().execute("INSERT INTO cortex_reads(entry_id, client, at) VALUES (?1, ?2, ?3)", params![entry_id, client, now]);
    }

    pub fn cortex_log_skill_use(&self, name: &str, client: &str, now: i64) {
        let _ = self.writer.lock().unwrap().execute("INSERT INTO cortex_skill_use(name, client, at) VALUES (?1, ?2, ?3)", params![name, client, now]);
    }
}

/// Recent calls as lanes: one lane per agent id per run, each a bar from start to end.
fn lanes(record: &Record, from: i64, to: i64) -> Vec<Value> {
    rows(
        record,
        "SELECT run_id, agent, role, model, level, task, tokens_in + tokens_out, millis, status, cached, at FROM cortex_calls WHERE at >= ?1 AND at <= ?2 ORDER BY at LIMIT 400",
        &[&from, &to],
        |r| {
            let (role, task): (String, String) = (r.get(2)?, r.get(5)?);
            let (end, ms): (i64, i64) = (r.get(10)?, r.get(7)?);
            Ok(json!({"run": r.get::<_, i64>(0)?, "agent": r.get::<_, String>(1)?, "role": role, "model": r.get::<_, String>(3)?, "level": r.get::<_, i64>(4)?,
                      "task": task, "tokens": r.get::<_, i64>(6)?, "start": end - ms / 1000, "end": end, "status": r.get::<_, String>(8)?, "cached": r.get::<_, i64>(9)? != 0,
                      "region": region_for(&role, &task)}))
        },
    )
}

/// The task graph of a run: from its replay checkpoint when this device has the log, else flat.
fn run_graph(record: &Record, run: i64) -> Value {
    let calls = rows(record, "SELECT agent, role, model, level, task, tokens_in + tokens_out, millis, status, at FROM cortex_calls WHERE run_id = ?1 ORDER BY at", &[&run], |r| {
        let (role, task): (String, String) = (r.get(1)?, r.get(4)?);
        Ok(json!({"id": r.get::<_, String>(0)?, "role": role, "model": r.get::<_, String>(2)?, "level": r.get::<_, i64>(3)?, "task": task,
                  "tokens": r.get::<_, i64>(5)?, "ms": r.get::<_, i64>(6)?, "status": r.get::<_, String>(7)?, "at": r.get::<_, i64>(8)?, "region": region_for(&role, &task)}))
    });
    let (mut deps, mut files) = (json!({}), json!({}));
    let mut steps = 0;
    if let Ok(log) = replay::load(run) {
        steps = log.len();
        if let Some(cp) = log.iter().rev().find(|l| l["kind"] == "checkpoint") {
            for s in cp["cp"]["subs"].as_array().into_iter().flatten() {
                let id = s["id"].as_str().unwrap_or_default();
                deps[id] = s["deps"].clone();
                files[id] = s["files"].clone();
            }
        }
    }
    json!({"run": run, "calls": calls, "deps": deps, "files": files, "replay_steps": steps})
}

fn spend(record: &Record, since: i64) -> Value {
    json!(rows(
        record,
        "SELECT date(at, 'unixepoch', 'localtime'), model, sum(cost_usd), sum(baseline_usd), sum(tokens_in + tokens_out), count(*) FROM cortex_calls WHERE at >= ?1 GROUP BY 1, 2 ORDER BY 1",
        &[&since],
        |r| Ok(json!({"day": r.get::<_, String>(0)?, "model": r.get::<_, String>(1)?, "cost": r.get::<_, f64>(2)?, "baseline": r.get::<_, f64>(3)?, "tokens": r.get::<_, i64>(4)?, "calls": r.get::<_, i64>(5)?}))
    ))
}

/// Projects as stars: activity, last touched, how unfinished, and which others were worked on the same days.
fn constellation(record: &Record, config: &Config, now: i64) -> Value {
    let since = now - 60 * 86_400;
    let stars = rows(
        record,
        "SELECT p.id, p.name, count(e.id), coalesce(max(e.occurred_at), 0) FROM projects p LEFT JOIN entries e ON e.project_id = p.id AND e.tombstoned = 0 AND e.occurred_at >= ?1
         WHERE p.status = 'active' GROUP BY p.id ORDER BY count(e.id) DESC LIMIT 40",
        &[&since],
        |r| Ok(json!({"id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "entries": r.get::<_, i64>(2)?, "last": r.get::<_, i64>(3)?})),
    );
    let ideas = crate::night::mine(record, config, now);
    let stars: Vec<Value> = stars
        .into_iter()
        .map(|mut s| {
            let unfinished = ideas.iter().find(|i| i.project == s["name"].as_str().unwrap_or_default()).map(|i| i.score).unwrap_or(0);
            s["unfinished"] = json!(unfinished);
            s["dim"] = json!(s["last"].as_i64().unwrap_or(0) < now - 14 * 86_400);
            s
        })
        .collect();
    let links = rows(
        record,
        "SELECT a.project_id, b.project_id, count(DISTINCT date(a.occurred_at, 'unixepoch')) FROM entries a JOIN entries b ON date(a.occurred_at, 'unixepoch') = date(b.occurred_at, 'unixepoch') AND a.project_id < b.project_id
         WHERE a.occurred_at >= ?1 AND a.project_id IS NOT NULL AND b.project_id IS NOT NULL AND a.tombstoned = 0 AND b.tombstoned = 0 GROUP BY 1, 2 HAVING count(DISTINCT date(a.occurred_at, 'unixepoch')) >= 3 ORDER BY 3 DESC LIMIT 60",
        &[&since],
        |r| Ok(json!({"a": r.get::<_, i64>(0)?, "b": r.get::<_, i64>(1)?, "days": r.get::<_, i64>(2)?})),
    );
    json!({"stars": stars, "links": links})
}

/// Skills as plants: versions grown, times used, last use.
fn garden(record: &Record, now: i64) -> Value {
    let uses = |name: &str| -> (i64, i64) {
        record.read(|db| db.query_row("SELECT count(*), coalesce(max(at), 0) FROM cortex_skill_use WHERE name = ?1", [name], |r| Ok((r.get(0)?, r.get(1)?)))).unwrap_or((0, 0))
    };
    let versions = |name: &str| -> i64 {
        record.read(|db| db.query_row("SELECT count(*) FROM entries WHERE source = 'skills' AND kind = 'skill' AND source_ref = ?1", [name], |r| r.get(0))).unwrap_or(1)
    };
    json!(record.skills().unwrap_or_default().into_iter().map(|row| {
        let (n, last) = uses(&row.bundle.name);
        json!({"name": row.bundle.name, "description": row.bundle.description, "auto": row.bundle.name.starts_with("auto-"), "versions": versions(&row.bundle.name),
               "uses": n, "last_used": last, "age_days": (now - row.at) / 86_400})
    }).collect::<Vec<_>>())
}

fn region_of(source: &str, kind: &str) -> &'static str {
    match (source, kind) {
        ("git", _) | ("terminal", _) | ("shell", _) | ("file", _) => "coding",
        ("browser", _) | ("web", _) | ("reading", _) | ("searches", _) => "research",
        (_, k) if k.contains("decision") || k.contains("handoff") => "planning",
        (_, k) if k.contains("test") || k.contains("failure") => "testing",
        ("agent", _) => "review",
        _ => "memory",
    }
}

fn heat_from(record: &Record, sql: &str, args: &[&dyn rusqlite::ToSql]) -> Value {
    let mut out = json!({"planning": 0, "coding": 0, "research": 0, "review": 0, "testing": 0, "memory": 0});
    for row in rows(record, sql, args, |r| Ok(json!([r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?]))) {
        let region = region_of(row[0].as_str().unwrap_or_default(), row[1].as_str().unwrap_or_default());
        out[region] = json!(out[region].as_i64().unwrap_or(0) + row[2].as_i64().unwrap_or(0));
    }
    out
}

/// Brain-map heat: how much of the last `days` of records falls in each region, by source and kind.
fn heat(record: &Record, since: i64) -> Value {
    heat_from(record, "SELECT source, kind, count(*) FROM entries WHERE occurred_at >= ?1 AND tombstoned = 0 GROUP BY 1, 2", &[&since])
}

/// Where a search's matches live on the map, and any recorded decision the query goes against.
pub fn memory_heat(record: &Record, config: &Config, query: &str, now: i64) -> Value {
    let words: Vec<String> = query.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 2).map(|w| format!("\"{w}\"")).collect();
    let heat = if words.is_empty() {
        heat(record, now - 30 * 86_400)
    } else {
        let fts = words.join(" ");
        heat_from(record, "SELECT source, kind, count(*) FROM entries WHERE tombstoned = 0 AND id IN (SELECT rowid FROM entry_search WHERE entry_search MATCH ?1 LIMIT 2000) GROUP BY 1, 2", &[&fts])
    };
    let _ = config;
    json!({"heat": heat, "conflicts": super::decisions::conflicts(record, None, query, now)})
}

/// How scattered the last three hours were: app switches per hour among five-minute moments.
fn focus_weather(record: &Record, now: i64) -> Value {
    let apps: Vec<String> = record
        .read(|db| {
            let mut s = db.prepare("SELECT dominant_app FROM moments WHERE start >= ?1 ORDER BY start")?;
            s.query_map([now - 3 * 3600], |r| r.get::<_, String>(0))?.collect()
        })
        .unwrap_or_default();
    let switches = apps.windows(2).filter(|w| w[0] != w[1]).count();
    let per_hour = switches as f64 / 3.0;
    let kind = if apps.len() < 3 { "quiet" } else if per_hour < 3.0 { "clear" } else if per_hour < 8.0 { "cloudy" } else { "storm" };
    json!({"kind": kind, "switches_per_hour": per_hour, "moments": apps.len()})
}

pub fn snapshot(record: &Record, config: &Config, now: i64, days: i64) -> Value {
    let days = days.clamp(1, 90);
    let since = now - days * 86_400;
    let running: Vec<Value> = {
        let filter = crate::agent_memory::EventFilter { kind: Some("work"), since: now - 1200, limit: 60, ..Default::default() };
        let events = record.agent_events(&filter, false).unwrap_or_default();
        let mut open: Vec<Value> = Vec::new();
        for e in events.iter().rev() {
            let text = e["text"].as_str().unwrap_or_default();
            let text = text.strip_prefix("work: ").unwrap_or(text);
            let client = e["client"].as_str().unwrap_or_default();
            if let Some((id, task)) = text.split_once(" working on: ") {
                open.push(json!({"client": client, "id": id, "task": task, "region": region_for("", task), "at": e["occurred_at"].clone()}));
            } else if let Some((id, _)) = text.split_once(" finished: ") {
                open.retain(|o| !(o["client"] == client && o["id"] == id));
            }
        }
        open
    };
    let f = forecast::forecast(record, config, now);
    let recent_runs = rows(record, "SELECT id, task, status, started_at, coalesce(finished_at, 0), level, coalesce(project, '') FROM cortex_runs ORDER BY id DESC LIMIT 12", &[], |r| {
        Ok(json!({"id": r.get::<_, i64>(0)?, "task": r.get::<_, String>(1)?, "status": r.get::<_, String>(2)?, "start": r.get::<_, i64>(3)?, "end": r.get::<_, i64>(4)?, "level": r.get::<_, i64>(5)?, "project": r.get::<_, String>(6)?}))
    });
    let graph = recent_runs.first().and_then(|r| r["id"].as_i64()).map(|id| run_graph(record, id)).unwrap_or(Value::Null);
    let approvals = rows(record, "SELECT id, run_id, kind, title, detail, files, at FROM cortex_approvals WHERE status = 'pending' ORDER BY id DESC LIMIT 30", &[], |r| {
        Ok(json!({"id": r.get::<_, i64>(0)?, "run": r.get::<_, i64>(1)?, "kind": r.get::<_, String>(2)?, "title": r.get::<_, String>(3)?, "detail": r.get::<_, String>(4)?,
                  "files": serde_json::from_str::<Value>(&r.get::<_, String>(5)?).unwrap_or_default(), "at": r.get::<_, i64>(6)?}))
    });
    let night = {
        let cutoff = now - 36 * 3600;
        json!({"enabled": config.night.enabled, "recent": rows(record, "SELECT id, task, status, started_at FROM cortex_runs WHERE started_at >= ?1 AND project IS NOT NULL ORDER BY id", &[&cutoff], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "task": r.get::<_, String>(1)?, "status": r.get::<_, String>(2)?, "at": r.get::<_, i64>(3)?}))),
               "report": crate::night::latest_report().unwrap_or_default().chars().take(4000).collect::<String>(),
               "tasks": crate::night::review().unwrap_or_default().into_iter().map(|(n, t, stat)| json!({"n": n, "project": t.project, "branch": t.branch, "ok": t.ok, "status": t.status, "stat": stat})).collect::<Vec<_>>()})
    };
    let cloud = record.cloud_status();
    json!({
        "now": now, "days": days, "regions": REGIONS,
        "running": running,
        "recent_calls": lanes(record, now - 900, now),
        "lanes": lanes(record, now - 24 * 3600, now),
        "runs": recent_runs, "graph": graph,
        "spend": spend(record, since),
        "forecast": {"spent_day": f.spent_day, "per_hour": f.per_hour, "remaining": f.remaining, "empty_at": f.empty_at, "budget": config.budget_usd_day},
        "constellation": constellation(record, config, now),
        "garden": garden(record, now),
        "approvals": approvals,
        "night": night,
        "heat": heat(record, since),
        "cloud": cloud,
        "focus": focus_weather(record, now),
    })
}

/// The run graph for any run (the Theatre's picker).
pub fn run(record: &Record, run: i64) -> Value {
    run_graph(record, run)
}

/// Who has seen one entry: where it came from, which agents read it, whether it travels to other devices.
pub fn lens(record: &Record, entry: i64) -> Result<Value> {
    let (source, kind, tier, device, at): (String, String, i64, Option<String>, i64) = record.read(|db| {
        db.query_row("SELECT source, kind, tier, device, occurred_at FROM entries WHERE id = ?1", [entry], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
    })?;
    let readers = rows(record, "SELECT client, count(*), max(at) FROM cortex_reads WHERE entry_id = ?1 GROUP BY client", &[&entry], |r| Ok(json!({"client": r.get::<_, String>(0)?, "times": r.get::<_, i64>(1)?, "last": r.get::<_, i64>(2)?})));
    Ok(json!({"id": entry, "source": source, "kind": kind, "tier": tier, "origin": device.unwrap_or_else(|| "this device".into()), "at": at, "readers": readers,
              "travels": record.cloud_configured() || !record.link_list().unwrap_or_default().is_empty(), "cloud": record.cloud_configured()}))
}

/// Deletes an entry everywhere: the tombstone is logged and propagates to linked devices and the cloud.
pub fn forget(record: &Record, entry: i64) -> Result<usize> {
    record.writer.lock().unwrap().execute("UPDATE entries SET tombstoned = 1 WHERE id = ?1 AND tombstoned = 0", [entry])
}

/// Resolves an approval. `revert` restores the files a run was warned about (uncommitted changes only).
pub fn decide(record: &Record, id: i64, action: &str) -> Result<String, String> {
    let (kind, files, cwd): (String, String, String) = record
        .read(|db| db.query_row("SELECT kind, files, cwd FROM cortex_approvals WHERE id = ?1 AND status = 'pending'", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))))
        .map_err(|_| "No such pending approval".to_owned())?;
    if kind == "merge_ready" {
        // A change held by approval mode `ask`: approve merges it, revert discards it.
        let run: i64 = record.read(|db| db.query_row("SELECT run_id FROM cortex_approvals WHERE id = ?1", [id], |r| r.get(0))).map_err(|e| e.to_string())?;
        let held = super::held::find(Some(run)).ok_or("Those changes are no longer held")?;
        let status = match action {
            "approve" => { super::held::approve(&held, &[])?; "approved" }
            "revert" => { super::held::reject(&held); "reverted" }
            _ => return Err("Action is approve or revert".into()),
        };
        record.writer.lock().unwrap().execute("UPDATE cortex_approvals SET status = ?2 WHERE id = ?1", params![id, status]).map_err(|e| e.to_string())?;
        return Ok(status.to_owned());
    }
    let status = match action {
        "approve" => "approved",
        "revert" => {
            let files: Vec<String> = serde_json::from_str(&files).unwrap_or_default();
            if kind != "protected_files" || files.is_empty() || cwd.is_empty() {
                return Err("Only edits to protected files can be reverted here".into());
            }
            let ok = std::process::Command::new("git").current_dir(&cwd).arg("checkout").arg("--").args(&files).output().map(|o| o.status.success()).unwrap_or(false);
            if !ok {
                return Err("git could not restore those files (they may already be committed)".into());
            }
            "reverted"
        }
        _ => return Err("Action is approve or revert".into()),
    };
    record.writer.lock().unwrap().execute("UPDATE cortex_approvals SET status = ?2 WHERE id = ?1", params![id, status]).map_err(|e| e.to_string())?;
    Ok(status.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> (tempfile::TempDir, Record) {
        let dir = tempfile::tempdir().unwrap();
        let r = Record::open(&dir.path().join("r.db")).unwrap();
        (dir, r)
    }

    #[test]
    fn work_maps_to_brain_regions() {
        assert_eq!(region_for("planner", "split the task"), "planning");
        assert_eq!(region_for("worker", "fix the failing tests"), "testing");
        assert_eq!(region_for("reviewer", "check it"), "review");
        assert_eq!(region_for("worker", "research how routers work"), "research");
        assert_eq!(region_for("worker", "add a button"), "coding");
    }

    #[test]
    fn the_snapshot_has_every_section_and_running_agents_come_from_the_board() {
        let (_d, r) = record();
        fn ev(s: &str) -> crate::agent_memory::Event<'_> { crate::agent_memory::Event { kind: "work", summary: s, outcome: None, files: vec![], commands: vec![], next_steps: None, project_path: None } }
        r.log_agent_event("cortex-cli/run1", &ev("a working on: refactor the parser"), 1000).unwrap();
        r.log_agent_event("cortex-cli/run1", &ev("b working on: write tests"), 1001).unwrap();
        r.log_agent_event("cortex-cli/run1", &ev("a finished: done"), 1002).unwrap();
        let s = snapshot(&r, &Config::default(), 1100, 7);
        for key in ["running", "lanes", "runs", "graph", "spend", "forecast", "constellation", "garden", "approvals", "night", "heat", "cloud", "focus"] {
            assert!(s.get(key).is_some(), "missing {key}");
        }
        let running = s["running"].as_array().unwrap();
        assert_eq!(running.len(), 1, "{running:?}");
        assert_eq!(running[0]["id"], "b");
        assert_eq!(running[0]["region"], "testing");
    }

    #[test]
    fn memory_heat_follows_a_search_and_flags_decision_conflicts() {
        let (_d, r) = record();
        let imp = |src: &str, kind: &str, text: &str| { r.import(&[crate::Entry { source: src, source_ref: text, kind, default_tier: crate::Tier::Authored, attribution: Default::default(), occurred_at: 5, content: text }]).unwrap(); };
        imp("git", "commit", "parser refactor commit");
        imp("browser", "page", "parser combinators article");
        imp("notes", "note", "grocery list");
        let h = memory_heat(&r, &Config::default(), "parser", 100);
        assert_eq!(h["heat"]["coding"], 1);
        assert_eq!(h["heat"]["research"], 1);
        assert_eq!(h["heat"]["memory"], 0, "the unrelated note is not lit");
        let ev = crate::agent_memory::Event { kind: "decision", summary: "We use SQLite, not Postgres", outcome: None, files: vec![], commands: vec![], next_steps: None, project_path: None };
        r.log_agent_event("t", &ev, 50).unwrap();
        assert_eq!(memory_heat(&r, &Config::default(), "add a postgres pool", 100)["conflicts"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn approvals_can_be_approved_and_protected_edits_reverted() {
        let (d, r) = record();
        let repo = d.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let git = |a: &[&str]| assert!(std::process::Command::new("git").current_dir(&repo).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(a).output().unwrap().status.success());
        git(&["init", "-q"]);
        std::fs::write(repo.join("Cargo.lock"), "one").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "i"]);
        std::fs::write(repo.join("Cargo.lock"), "two").unwrap();
        r.cortex_approval_add(1, "protected_files", "edited Cargo.lock", "", &["Cargo.lock".into()], repo.to_str().unwrap(), 10);
        r.cortex_approval_add(1, "review", "found a thing", "", &[], "", 11);
        assert!(decide(&r, 2, "revert").is_err(), "only protected-file edits can be reverted");
        assert_eq!(decide(&r, 1, "revert").unwrap(), "reverted");
        assert_eq!(std::fs::read_to_string(repo.join("Cargo.lock")).unwrap(), "one");
        assert_eq!(decide(&r, 2, "approve").unwrap(), "approved");
        assert!(decide(&r, 2, "approve").is_err(), "already decided");
        assert!(snapshot(&r, &Config::default(), 100, 7)["approvals"].as_array().unwrap().is_empty());
    }

    #[test]
    fn the_lens_shows_readers_and_forget_deletes_the_entry() {
        let (_d, r) = record();
        let id = r.import(&[crate::Entry { source: "notes", source_ref: "n", kind: "note", default_tier: crate::Tier::Authored, attribution: Default::default(), occurred_at: 5, content: "my secret plan" }]).unwrap()[0];
        r.cortex_log_read(id, "claude-code", 10);
        r.cortex_log_read(id, "claude-code", 11);
        let l = lens(&r, id).unwrap();
        assert_eq!(l["readers"][0]["client"], "claude-code");
        assert_eq!(l["readers"][0]["times"], 2);
        assert_eq!(forget(&r, id).unwrap(), 1);
        let gone: i64 = r.read(|db| db.query_row("SELECT count(*) FROM entries WHERE id = ?1 AND tombstoned = 0", [id], |r| r.get(0))).unwrap();
        assert_eq!(gone, 0);
    }
}
