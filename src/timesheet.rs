//! Automatic timesheets: active time per project per day, split by device and app.
//!
//! Each five-minute moment (from this device and linked ones) counts its active seconds (300
//! minus idle) toward one project:
//! 1. the project capture attributed the moment to (this device only);
//! 2. otherwise the project most of that moment's entries belong to (files saved, commands run,
//!    agent work in the project's folders);
//! 3. otherwise a project whose name appears in the moment's main window title;
//! 4. otherwise "(no project)".
//! Within a moment the active time is split across apps by their foreground seconds. Days are
//! local days. Nothing is stored; the sheet is built from the record when asked for.

use crate::Record;
use rusqlite::{Result, params};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

pub const NO_PROJECT: &str = "(no project)";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TimesheetRow {
    /// Local day, YYYY-MM-DD.
    pub day: String,
    pub project: String,
    /// "this device" or the linked device's name.
    pub device: String,
    pub app: String,
    pub seconds: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Timesheet {
    pub start: i64,
    pub end: i64,
    pub rows: Vec<TimesheetRow>,
    /// Seconds per project, most first.
    pub projects: Vec<(String, i64)>,
    pub total_seconds: i64,
}

/// YYYY-MM-DD for days since 1970-01-01 (Howard Hinnant's civil-from-days).
pub fn civil_day(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

impl Timesheet {
    /// CSV with a header: day,project,device,app,hours (two decimals).
    pub fn csv(&self) -> String {
        let field = |text: &str| {
            if text.contains([',', '"', '\n']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text.to_owned() }
        };
        let mut out = String::from("day,project,device,app,hours\n");
        for row in &self.rows {
            out.push_str(&format!("{},{},{},{},{:.2}\n", row.day, field(&row.project), field(&row.device), field(&row.app), row.seconds as f64 / 3600.0));
        }
        out
    }
}

impl Record {
    pub fn timesheet(&self, start: i64, end: i64, utc_offset_minutes: i64) -> Result<Timesheet> {
        let names: HashMap<i64, String> = self.read(|db| {
            let mut statement = db.prepare("SELECT id, name FROM projects WHERE status != 'archived'")?;
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect()
        })?;
        // Moments: (start, device, active seconds, title, captured project, apps with seconds).
        type Moment = (i64, Option<String>, i64, String, Option<i64>, Vec<(String, i64)>);
        let mut moments: Vec<Moment> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT m.start, NULL, 300 - m.idle_seconds, m.dominant_title, m.project_id, m.dominant_app,
                        (SELECT json_group_array(json_array(a.app, a.seconds)) FROM moment_apps a WHERE a.moment_start = m.start)
                 FROM moments m WHERE m.start >= ?1 AND m.start < ?2 AND m.idle_seconds < 300
                 UNION ALL
                 SELECT d.start, d.device, 300 - d.idle_seconds, d.dominant_title, NULL, d.dominant_app, d.apps_json
                 FROM device_moments d WHERE d.start >= ?1 AND d.start < ?2 AND d.idle_seconds < 300",
            )?;
            statement
                .query_map(params![start, end], |row| {
                    let dominant: String = row.get(5)?;
                    let apps: Vec<(String, i64)> = serde_json::from_str::<Vec<(String, i64)>>(&row.get::<_, Option<String>>(6)?.unwrap_or_default())
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|(_, seconds)| *seconds > 0)
                        .collect();
                    let apps = if apps.is_empty() && !dominant.is_empty() { vec![(dominant, 1)] } else { apps };
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, apps))
                })?
                .collect()
        })?;
        moments.sort_by_key(|moment| moment.0);
        // The project most entries in each five-minute window belong to.
        let by_entries: HashMap<i64, i64> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT occurred_at - occurred_at % 300, project, count(*) FROM (
                     SELECT e.occurred_at, COALESCE(e.project_id, a.project_id) AS project FROM entries e
                     LEFT JOIN auto_tags a ON a.entry_id = e.id AND a.state = 'applied'
                     WHERE e.occurred_at >= ?1 AND e.occurred_at < ?2 AND e.tombstoned = 0)
                 WHERE project IS NOT NULL
                 GROUP BY 1, 2 ORDER BY 1, 3 DESC",
            )?;
            let mut best = HashMap::new();
            for row in statement.query_map(params![start, end], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))? {
                let (window, project) = row?;
                best.entry(window).or_insert(project);
            }
            Ok(best)
        })?;
        let mut by_name: Vec<(String, String)> = names.values().filter(|name| name.chars().count() >= 3).map(|name| (name.to_lowercase(), name.clone())).collect();
        by_name.sort_by(|a, b| b.0.len().cmp(&a.0.len()));

        let offset = utc_offset_minutes * 60;
        let mut totals: BTreeMap<(String, String, String, String), i64> = BTreeMap::new();
        for (at, device, active, title, captured, apps) in moments {
            let project = captured
                .or_else(|| by_entries.get(&at).copied())
                .and_then(|id| names.get(&id).cloned())
                .or_else(|| {
                    let title = title.to_lowercase();
                    by_name.iter().find(|(lower, _)| title.contains(lower.as_str())).map(|(_, name)| name.clone())
                })
                .unwrap_or_else(|| NO_PROJECT.to_owned());
            let day = civil_day((at + offset).div_euclid(86_400));
            let device = device.unwrap_or_else(|| "this device".to_owned());
            let weight: i64 = apps.iter().map(|(_, seconds)| seconds).sum::<i64>().max(1);
            for (app, seconds) in apps {
                *totals.entry((day.clone(), project.clone(), device.clone(), app)).or_default() += active * seconds / weight;
            }
        }
        let mut sheet = Timesheet { start, end, ..Timesheet::default() };
        let mut per_project: HashMap<String, i64> = HashMap::new();
        for ((day, project, device, app), seconds) in totals {
            if seconds <= 0 {
                continue;
            }
            *per_project.entry(project.clone()).or_default() += seconds;
            sheet.total_seconds += seconds;
            sheet.rows.push(TimesheetRow { day, project, device, app, seconds });
        }
        sheet.projects = per_project.into_iter().collect();
        sheet.projects.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        Ok(sheet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribution, Entry, Tier};

    #[test]
    fn days_are_civil_dates() {
        assert_eq!(civil_day(0), "1970-01-01");
        assert_eq!(civil_day(20_790), "2026-12-03");
        assert_eq!(civil_day(19_782), "2024-02-29");
    }

    #[test]
    fn attributes_moments_to_projects_and_splits_by_app() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let harbour = directory.path().join("harbour");
        {
            let writer = record.writer.lock().unwrap();
            writer.execute("INSERT INTO projects (name, root_paths, status) VALUES ('Harbour', ?1, 'active'), ('Thesis', '[]', 'active')",
                [serde_json::json!([harbour.display().to_string()]).to_string()]).unwrap();
            // Moment 1: a file saved under Harbour's folder; 200 s in Code, 100 s in a browser, 60 s idle.
            writer.execute("INSERT INTO moments (start, end, dominant_app, dominant_title, titles_json, screenshot_ids, keystrokes, idle_seconds)
                            VALUES (3000, 3300, 'Code', 'main.rs', '[]', '[]', 0, 60)", []).unwrap();
            writer.execute("INSERT INTO moment_apps VALUES (3000, 'Code', 200), (3000, 'chrome', 100)", []).unwrap();
            // Moment 2: the title names Thesis.
            writer.execute("INSERT INTO moments (start, end, dominant_app, dominant_title, titles_json, screenshot_ids, keystrokes, idle_seconds)
                            VALUES (3300, 3600, 'WINWORD', 'Thesis draft.docx - Word', '[]', '[]', 0, 0)", []).unwrap();
            // Moment 3, on a linked laptop: nothing to go on.
            writer.execute("INSERT INTO device_moments VALUES ('laptop', 3600, 'Spotify', 'Music', 0, '[[\"Spotify\", 300]]')", []).unwrap();
        }
        record.import(&[Entry { source: "file-events", source_ref: "x", kind: "file-edit", default_tier: Tier::Activity,
            attribution: Attribution { file: Some(&harbour.join("main.rs")), ..Attribution::default() }, occurred_at: 3010, content: "main.rs" }]).unwrap();

        let sheet = record.timesheet(0, 10_000, 0).unwrap();
        let projects: Vec<(&str, i64)> = sheet.projects.iter().map(|(name, seconds)| (name.as_str(), *seconds)).collect();
        assert_eq!(projects, [(NO_PROJECT, 300), ("Thesis", 300), ("Harbour", 240)]);
        let seconds = |project: &str, app: &str| sheet.rows.iter().filter(|r| r.project == project && r.app == app).map(|r| r.seconds).sum::<i64>();
        assert_eq!((seconds("Harbour", "Code"), seconds("Harbour", "chrome")), (160, 80), "240 active seconds split 2:1");
        assert_eq!(seconds("Thesis", "WINWORD"), 300);
        assert_eq!(sheet.rows.iter().find(|r| r.app == "Spotify").map(|r| (r.project.as_str(), r.device.as_str())), Some((NO_PROJECT, "laptop")));
        assert_eq!(sheet.total_seconds, 840);
        let csv = sheet.csv();
        assert!(csv.starts_with("day,project,device,app,hours\n1970-01-01,(no project),laptop,Spotify,0.08\n"), "{csv}");
    }
}
