//! Spend forecast. Costs here are API-equivalent dollars (what the tokens would cost at list
//! price), not subscription usage, which no provider reports. They are still a good ruler for
//! "how fast am I burning, and will this task fit in what is left of today's budget".

use super::models::Config;
use crate::Record;

pub struct Forecast {
    pub spent_day: f64,
    pub per_hour: f64,
    pub remaining: Option<f64>,
    /// Unix time the daily budget runs out at the current pace.
    pub empty_at: Option<i64>,
}

pub fn forecast(record: &Record, config: &Config, now: i64) -> Forecast {
    let spent_day = record.cortex_spent_since(now - 86_400).unwrap_or(0.0);
    let per_hour = record.cortex_spent_since(now - 3 * 3600).unwrap_or(0.0) / 3.0;
    let remaining = config.budget_usd_day.map(|b| (b - spent_day).max(0.0));
    let empty_at = remaining.filter(|_| per_hour > 0.0).map(|r| now + (r / per_hour * 3600.0) as i64);
    Forecast { spent_day, per_hour, remaining, empty_at }
}

/// What a run at this difficulty level usually costs: the average of the last 30 such runs.
pub fn typical_cost(record: &Record, level: u8) -> Option<f64> {
    record
        .read(|db| {
            db.query_row(
                "SELECT AVG(s) FROM (SELECT SUM(c.cost_usd) AS s FROM cortex_runs r JOIN cortex_calls c ON c.run_id = r.id WHERE r.level = ?1 GROUP BY r.id ORDER BY r.id DESC LIMIT 30)",
                [level],
                |row| row.get::<_, Option<f64>>(0),
            )
        })
        .ok()
        .flatten()
}

/// A warning, when a task like this one probably will not fit in what is left of today's budget.
pub fn warn(record: &Record, config: &Config, level: u8, now: i64) -> Option<String> {
    let remaining = forecast(record, config, now).remaining?;
    let typical = typical_cost(record, level)?;
    (typical > remaining).then(|| format!("tasks this hard usually cost ${typical:.2}; only ${remaining:.2} is left of today's budget"))
}

pub fn describe(f: &Forecast, now: i64, offset_min: i64) -> String {
    let clock = |t: i64| {
        let m = (t + offset_min * 60).div_euclid(60).rem_euclid(1440);
        format!("{:02}:{:02}", m / 60, m % 60)
    };
    let mut out = format!("${:.2} in the last 24 h, ${:.2}/h over the last 3 h", f.spent_day, f.per_hour);
    match (f.remaining, f.empty_at) {
        (Some(r), Some(t)) => out.push_str(&format!("; ${r:.2} left today, empty around {} at this pace{}", clock(t), if t > now + 86_400 { " (not today)" } else { "" })),
        (Some(r), None) => out.push_str(&format!("; ${r:.2} left today, not burning right now")),
        _ => out.push_str("; no daily budget set (cortex-cli budget <dollars>)"),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_forecast_projects_when_the_budget_runs_out_and_warns_on_big_tasks() {
        let dir = tempfile::tempdir().unwrap();
        let record = Record::open(&dir.path().join("r.db")).unwrap();
        let now = 1_800_000_000;
        let run = record.cortex_start_run("big", None, "balanced", 3, now - 3600).unwrap();
        let row = |cost| crate::cortex::usage::CallRow { run_id: run, agent: "a", role: "worker", model: "m", level: 3, task: "t", tokens_in: 1, tokens_out: 1, exact: true, cost_usd: cost, baseline_usd: cost, millis: 1, status: "ok", cached: false };
        record.cortex_add_call(&row(3.0), now - 3600).unwrap();
        let config = Config { budget_usd_day: Some(5.0), ..Config::default() };
        let f = forecast(&record, &config, now);
        assert!((f.spent_day - 3.0).abs() < 1e-9 && (f.per_hour - 1.0).abs() < 1e-9);
        assert_eq!(f.empty_at, Some(now + 2 * 3600), "$2 left at $1/h");
        assert!(warn(&record, &config, 3, now).is_some(), "a level-3 run averages $3, only $2 is left");
        assert!(warn(&record, &config, 1, now).is_none(), "no history for level 1, so no warning");
    }
}
