//! What every spawned agent used, kept in the record so the app, the CLI and other agents read
//! the same numbers. Savings are measured against one honest baseline: the same tokens priced at
//! the strongest enabled model, which is what every call would have used with no routing.

use crate::Record;
use rusqlite::{OptionalExtension, Result, params};
use serde_json::{Value, json};

pub struct CallRow<'a> {
    pub run_id: i64,
    pub agent: &'a str,
    pub role: &'a str,
    pub model: &'a str,
    pub level: u8,
    pub task: &'a str,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub exact: bool,
    pub cost_usd: f64,
    pub baseline_usd: f64,
    pub millis: u64,
    pub status: &'a str,
    pub cached: bool,
}

fn preview(text: &str) -> String {
    let flat = crate::secret_screen::mask(&text.split_whitespace().collect::<Vec<_>>().join(" ")).into_owned();
    flat.chars().take(300).collect()
}

impl Record {
    pub fn cortex_start_run(&self, task: &str, project: Option<&str>, mode: &str, level: u8, now: i64) -> Result<i64> {
        self.writer.lock().unwrap().query_row(
            "INSERT INTO cortex_runs(started_at, task, project, mode, level) VALUES (?1, ?2, ?3, ?4, ?5) RETURNING id",
            params![now, preview(task), project, mode, level],
            |row| row.get(0),
        )
    }

    /// Remembers which git branch a run worked on, so spend can be read per feature.
    pub fn cortex_set_branch(&self, run: i64, branch: &str) -> Result<()> {
        self.writer.lock().unwrap().execute("INSERT OR REPLACE INTO cortex_run_branch(run_id, branch) VALUES (?1, ?2)", params![run, branch])?;
        Ok(())
    }

    /// Tokens and cost per git branch since `since`, biggest spender first.
    pub fn cortex_by_branch(&self, since: i64) -> Result<Vec<Value>> {
        self.read(|db| {
            let mut statement = db.prepare(
                "SELECT b.branch, COUNT(DISTINCT r.id), COALESCE(SUM(c.tokens_in + c.tokens_out), 0), COALESCE(SUM(c.cost_usd), 0), COALESCE(SUM(c.baseline_usd - c.cost_usd), 0)
                 FROM cortex_run_branch b JOIN cortex_runs r ON r.id = b.run_id LEFT JOIN cortex_calls c ON c.run_id = r.id
                 WHERE r.started_at >= ?1 GROUP BY b.branch ORDER BY 4 DESC",
            )?;
            statement.query_map([since], |row| Ok(json!({"branch": row.get::<_, String>(0)?, "runs": row.get::<_, i64>(1)?, "tokens": row.get::<_, i64>(2)?, "cost_usd": row.get::<_, f64>(3)?, "saved_usd": row.get::<_, f64>(4)?}))).and_then(|rows| rows.collect())
        })
    }

    pub fn cortex_finish_run(&self, run: i64, status: &str, now: i64) -> Result<()> {
        self.writer.lock().unwrap().execute("UPDATE cortex_runs SET finished_at = ?2, status = ?3 WHERE id = ?1", params![run, now, status])?;
        Ok(())
    }

    pub fn cortex_add_call(&self, row: &CallRow, now: i64) -> Result<i64> {
        self.writer.lock().unwrap().query_row(
            "INSERT INTO cortex_calls(run_id, agent, role, model, level, task, tokens_in, tokens_out, exact, cost_usd, baseline_usd, millis, status, cached, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15) RETURNING id",
            params![row.run_id, row.agent, row.role, row.model, row.level, preview(row.task), row.tokens_in as i64, row.tokens_out as i64,
                    row.exact, row.cost_usd, row.baseline_usd, row.millis as i64, row.status, row.cached, now],
            |row| row.get(0),
        )
    }

    pub fn cortex_cache_get(&self, key: &[u8]) -> Result<Option<(String, u64)>> {
        self.read(|db| {
            db.query_row("SELECT text, tokens_out FROM cortex_cache WHERE key = ?1", [key], |row| Ok((row.get(0)?, row.get::<_, i64>(1)? as u64))).optional()
        })
    }

    pub fn cortex_cache_put(&self, key: &[u8], text: &str, tokens_out: u64, now: i64) -> Result<()> {
        let writer = self.writer.lock().unwrap();
        writer.execute(
            "INSERT INTO cortex_cache(key, text, tokens_out, at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET text = excluded.text, tokens_out = excluded.tokens_out, at = excluded.at",
            params![key, text, tokens_out as i64, now],
        )?;
        // Keep the cache small: the newest 500 answers.
        writer.execute("DELETE FROM cortex_cache WHERE key NOT IN (SELECT key FROM cortex_cache ORDER BY at DESC LIMIT 500)", [])?;
        Ok(())
    }

    /// Dollars spent by calls since a time (cached calls cost nothing).
    pub fn cortex_spent_since(&self, since: i64) -> Result<f64> {
        self.read(|db| db.query_row("SELECT coalesce(sum(cost_usd), 0) FROM cortex_calls WHERE at >= ?1", [since], |row| row.get(0)))
    }

    /// Totals, per-model usage, per-day spend and the latest runs with every agent they spawned.
    /// Legacy failed attempts may contain a prompt estimate made without a provider response.
    /// Keep those rows, but exclude their estimates from reported usage.
    pub fn cortex_usage(&self, since: i64, recent: u32) -> Result<Value> {
        let totals = self.read(|db| {
            db.query_row(
                "SELECT count(DISTINCT run_id), count(*), coalesce(sum(tokens_in) FILTER (WHERE exact OR status = 'ok'),0), coalesce(sum(tokens_out) FILTER (WHERE exact OR status = 'ok'),0), coalesce(sum(cost_usd),0),
                        coalesce(sum(baseline_usd),0), coalesce(sum(cached),0), coalesce(sum(status != 'ok'),0)
                 FROM cortex_calls WHERE at >= ?1",
                [since],
                |row| {
                    let (cost, baseline): (f64, f64) = (row.get(4)?, row.get(5)?);
                    Ok(json!({"runs": row.get::<_, i64>(0)?, "calls": row.get::<_, i64>(1)?, "tokens_in": row.get::<_, i64>(2)?,
                              "tokens_out": row.get::<_, i64>(3)?, "cost_usd": cost, "baseline_usd": baseline, "saved_usd": (baseline - cost).max(0.0),
                              "cache_hits": row.get::<_, i64>(6)?, "failed_calls": row.get::<_, i64>(7)?}))
                },
            )
        })?;
        let by_model: Vec<Value> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT model, count(*), coalesce(sum(tokens_in) FILTER (WHERE exact OR status = 'ok'),0), coalesce(sum(tokens_out) FILTER (WHERE exact OR status = 'ok'),0), sum(cost_usd), sum(baseline_usd), sum(millis), sum(status != 'ok'), sum(cached)
                 FROM cortex_calls WHERE at >= ?1 GROUP BY model ORDER BY sum(cost_usd) DESC, count(*) DESC",
            )?;
            statement
                .query_map([since], |row| {
                    Ok(json!({"model": row.get::<_, String>(0)?, "calls": row.get::<_, i64>(1)?, "tokens_in": row.get::<_, i64>(2)?,
                              "tokens_out": row.get::<_, i64>(3)?, "cost_usd": row.get::<_, f64>(4)?, "baseline_usd": row.get::<_, f64>(5)?,
                              "millis": row.get::<_, i64>(6)?, "failed": row.get::<_, i64>(7)?, "cached": row.get::<_, i64>(8)?}))
                })?
                .collect()
        })?;
        let by_day: Vec<Value> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT date(at, 'unixepoch', 'localtime'), coalesce(sum(tokens_in + tokens_out) FILTER (WHERE exact OR status = 'ok'),0), sum(cost_usd), sum(baseline_usd)
                 FROM cortex_calls WHERE at >= ?1 GROUP BY 1 ORDER BY 1",
            )?;
            statement
                .query_map([since], |row| Ok(json!({"day": row.get::<_, String>(0)?, "tokens": row.get::<_, i64>(1)?, "cost_usd": row.get::<_, f64>(2)?, "baseline_usd": row.get::<_, f64>(3)?})))?
                .collect()
        })?;
        // Which level of work went to which model and role: the table to adjust routing from.
        let by_route: Vec<Value> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT level, role, model, count(*), coalesce(sum(tokens_in) FILTER (WHERE exact OR status = 'ok'),0), coalesce(sum(tokens_out) FILTER (WHERE exact OR status = 'ok'),0), sum(cost_usd), sum(baseline_usd), sum(status != 'ok'), sum(cached)
                 FROM cortex_calls WHERE at >= ?1 GROUP BY level, role, model ORDER BY level, role, sum(cost_usd) DESC",
            )?;
            statement
                .query_map([since], |row| {
                    Ok(json!({"level": row.get::<_, i64>(0)?, "role": row.get::<_, String>(1)?, "model": row.get::<_, String>(2)?, "calls": row.get::<_, i64>(3)?,
                              "tokens_in": row.get::<_, i64>(4)?, "tokens_out": row.get::<_, i64>(5)?, "cost_usd": row.get::<_, f64>(6)?,
                              "baseline_usd": row.get::<_, f64>(7)?, "failed": row.get::<_, i64>(8)?, "cached": row.get::<_, i64>(9)?}))
                })?
                .collect()
        })?;
        let runs: Vec<(i64, i64, Option<i64>, String, Option<String>, String, i64, String)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT id, started_at, finished_at, task, project, mode, level, status FROM cortex_runs WHERE started_at >= ?1 ORDER BY id DESC LIMIT ?2",
            )?;
            statement.query_map(params![since, recent], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?)))?.collect()
        })?;
        let mut recent_runs = Vec::new();
        for (id, started, finished, task, project, mode, level, status) in runs {
            let agents: Vec<Value> = self.read(|db| {
                let mut statement = db.prepare(
                    "SELECT agent, role, model, level, task,
                            CASE WHEN exact OR status = 'ok' THEN tokens_in ELSE 0 END,
                            CASE WHEN exact OR status = 'ok' THEN tokens_out ELSE 0 END,
                            cost_usd, millis, status, cached FROM cortex_calls WHERE run_id = ?1 ORDER BY id",
                )?;
                statement
                    .query_map([id], |row| {
                        Ok(json!({"agent": row.get::<_, String>(0)?, "role": row.get::<_, String>(1)?, "model": row.get::<_, String>(2)?, "level": row.get::<_, i64>(3)?,
                                  "task": row.get::<_, String>(4)?, "tokens_in": row.get::<_, i64>(5)?, "tokens_out": row.get::<_, i64>(6)?,
                                  "cost_usd": row.get::<_, f64>(7)?, "millis": row.get::<_, i64>(8)?, "status": row.get::<_, String>(9)?, "cached": row.get::<_, bool>(10)?}))
                    })?
                    .collect()
            })?;
            recent_runs.push(json!({"id": id, "started_at": started, "finished_at": finished, "task": task, "project": project, "mode": mode, "level": level, "status": status, "agents": agents}));
        }
        Ok(json!({"since": since, "totals": totals, "by_model": by_model, "by_route": by_route, "by_day": by_day, "recent_runs": recent_runs}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_failed_prompt_estimates_are_excluded_without_rewriting_rows() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let run = record.cortex_start_run("task", None, "eco", 1, 1000).unwrap();
        for (model, exact, status, tokens_in) in [
            ("failed", false, "error", 100),
            ("reported", true, "error", 10),
            ("estimate", false, "ok", 20),
        ] {
            record.cortex_add_call(&CallRow {
                run_id: run, agent: "worker", role: "worker", model, level: 1, task: "task",
                tokens_in, tokens_out: 0, exact, cost_usd: 0.0, baseline_usd: 0.0,
                millis: 0, status, cached: false,
            }, 1001).unwrap();
        }
        let report = record.cortex_usage(0, 1).unwrap();
        assert_eq!(report["totals"]["tokens_in"], 30);
        assert_eq!(report["totals"]["failed_calls"], 2);
        assert_eq!(report["by_day"][0]["tokens"], 30);
        for group in ["by_model", "by_route"] {
            let failed = report[group].as_array().unwrap().iter().find(|row| row["model"] == "failed").unwrap();
            assert_eq!(failed["tokens_in"], 0);
        }
        assert_eq!(report["recent_runs"][0]["agents"][0]["tokens_in"], 0);
        let saved: i64 = record.read(|db| db.query_row(
            "SELECT tokens_in FROM cortex_calls WHERE model = 'failed'", [], |row| row.get(0)
        )).unwrap();
        assert_eq!(saved, 100);
    }

    #[test]
    fn totals_savings_and_per_agent_rows_add_up() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let run = record.cortex_start_run("fix the bug, token ghp_abcdefghijklmnopqrstuvwxyz0123456789ABCD", Some("harbour"), "balanced", 2, 1000).unwrap();
        let row = |agent: &'static str, model: &'static str, cost: f64, cached: bool| CallRow {
            run_id: run, agent, role: "worker", model, level: 2, task: "t", tokens_in: 1000, tokens_out: 200, exact: true,
            cost_usd: cost, baseline_usd: 0.10, millis: 50, status: "ok", cached,
        };
        record.cortex_add_call(&row("a", "haiku", 0.01, false), 1001).unwrap();
        record.cortex_add_call(&row("b", "haiku", 0.0, true), 1002).unwrap();
        record.cortex_finish_run(run, "ok", 1003).unwrap();
        let report = record.cortex_usage(0, 5).unwrap();
        assert_eq!(report["totals"]["calls"], 2);
        assert_eq!(report["totals"]["tokens_in"], 2000);
        assert_eq!(report["totals"]["cache_hits"], 1);
        assert!((report["totals"]["saved_usd"].as_f64().unwrap() - 0.19).abs() < 1e-9);
        assert_eq!(report["by_model"][0]["model"], "haiku");
        assert_eq!(report["by_route"][0]["level"], 2);
        assert_eq!(report["by_route"][0]["role"], "worker");
        assert_eq!(report["by_route"][0]["calls"], 2);
        assert_eq!(report["by_route"][0]["cached"], 1);
        assert_eq!(report["recent_runs"][0]["agents"].as_array().unwrap().len(), 2);
        assert!(!report["recent_runs"][0]["task"].as_str().unwrap().contains("ghp_abcdefghij"), "{report:#}");
        assert!((record.cortex_spent_since(0).unwrap() - 0.01).abs() < 1e-9);
        record.cortex_cache_put(&[7; 32], "answer", 5, 1).unwrap();
        assert_eq!(record.cortex_cache_get(&[7; 32]).unwrap(), Some(("answer".into(), 5)));
        assert_eq!(record.cortex_cache_get(&[8; 32]).unwrap(), None);
    }
}

impl Record {
    pub fn cortex_add_cache_use(&self, run: i64, agent: &str, input_tokens: u64, cache_read: u64, cache_created: u64) -> Result<()> {
        self.writer.lock().unwrap().execute(
            "INSERT OR REPLACE INTO cortex_cache_use(run_id, agent, input_tokens, cache_read, cache_created) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![run, agent, input_tokens as i64, cache_read as i64, cache_created as i64],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn cortex_prefix_add(&self, run: i64, project: Option<&str>, rules: &str, brief: &str, handoff: &str, extra: &str, tokens: u64, now: i64) -> Result<()> {
        self.writer.lock().unwrap().execute(
            "INSERT OR REPLACE INTO cortex_prefix(run_id, project, rules, brief, handoff, extra, tokens, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![run, project, rules, brief, handoff, extra, tokens as i64, now],
        )?;
        Ok(())
    }

    /// Per recent run: shared-prefix size, which parts changed since the run before it in the same
    /// project, and (when the provider reports it) the share of prompt tokens served from its cache.
    pub fn cortex_cache_report(&self, limit: u32) -> Result<Vec<Value>> {
        self.read(|db| {
            let mut statement = db.prepare("SELECT run_id, COALESCE(project, ''), rules, brief, handoff, extra, tokens FROM cortex_prefix ORDER BY run_id DESC LIMIT ?1")?;
            let rows: Vec<(i64, String, String, String, String, String, i64)> = statement.query_map([limit + 20], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?.collect::<Result<_>>()?;
            let mut out = Vec::new();
            for (i, row) in rows.iter().enumerate().take(limit as usize) {
                let before = rows.iter().skip(i + 1).find(|p| p.1 == row.1);
                let changed: Vec<&str> = before.map_or(vec![], |p| [("rules", p.2 != row.2), ("brief", p.3 != row.3), ("handoff", p.4 != row.4), ("extra", p.5 != row.5)].into_iter().filter(|(_, c)| *c).map(|(n, _)| n).collect());
                let (input, read): (i64, i64) = db.query_row("SELECT COALESCE(SUM(input_tokens), 0), COALESCE(SUM(cache_read), 0) FROM cortex_cache_use WHERE run_id = ?1", [row.0], |r| Ok((r.get(0)?, r.get(1)?)))?;
                out.push(json!({"run": row.0, "prefix_tokens": row.6, "changed": changed, "first_in_project": before.is_none(), "prompt_tokens": input, "cache_read": read, "hit_percent": if input > 0 { Some(read * 100 / input) } else { None }}));
            }
            Ok(out)
        })
    }
}
