//! Your best hours: when you actually do focused work, learned from your own history.
//!
//! A five-minute moment is focused when it is active (under a minute idle) and one app has at
//! least 80% of its foreground time. Deep focus is a run of three or more focused moments in a
//! row (15 minutes or more) on the same device. Games don't count as work. Over the last weeks
//! this gives, per weekday and local hour, the average deep-focus minutes per week and the average
//! number of apps per active moment (switching). The best slots are where deep focus is highest,
//! counting only slots with focus in at least two different weeks. This week is compared with
//! the usual week.

use crate::Record;
use rusqlite::{Result, params};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

const FOCUS_SHARE: f64 = 0.8;
const RUN: usize = 3;
const WEEK: i64 = 7 * 86_400;
const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Slot {
    pub weekday: &'static str,
    pub hour: u8,
    /// Average deep-focus minutes in this hour per week.
    pub focus_minutes: f64,
    /// Average apps per active moment: lower means less switching.
    pub apps_per_moment: f64,
    /// Weeks with any deep focus in this slot.
    pub weeks: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BestHours {
    pub weeks: i64,
    /// Every slot with activity, weekday then hour.
    pub grid: Vec<Slot>,
    /// Up to five slots with the most deep focus.
    pub best: Vec<Slot>,
    pub usual_week_focus_minutes: f64,
    pub this_week_focus_minutes: f64,
    /// Deep-focus minutes per weekday this week so far, Monday first.
    pub this_week_by_day: Vec<f64>,
    pub summary: Vec<String>,
}

struct Moment {
    start: i64,
    device: Option<String>,
    active: i64,
    apps: Vec<(String, i64)>,
}

impl Record {
    pub fn best_hours(&self, now: i64, weeks: i64, utc_offset_minutes: i64) -> Result<BestHours> {
        let weeks = weeks.clamp(1, 52);
        let offset = utc_offset_minutes * 60;
        // Weeks run Monday to Sunday in local time; "this week" is the current one.
        let local_day = (now + offset).div_euclid(86_400);
        let weekday_now = (local_day + 3).rem_euclid(7);
        let this_week_start = (local_day - weekday_now) * 86_400 - offset;
        let since = this_week_start - weeks * WEEK;
        let games: HashSet<String> = self.read(|db| {
            let mut statement = db.prepare("SELECT app FROM app_kinds WHERE kind = 'game'")?;
            statement.query_map([], |row| row.get(0))?.collect()
        })?;
        let mut moments: Vec<Moment> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT m.start, NULL, 300 - m.idle_seconds, m.dominant_app,
                        (SELECT json_group_array(json_array(a.app, a.seconds)) FROM moment_apps a WHERE a.moment_start = m.start)
                 FROM moments m WHERE m.start >= ?1 AND m.start < ?2
                 UNION ALL
                 SELECT d.start, d.device, 300 - d.idle_seconds, d.dominant_app, d.apps_json
                 FROM device_moments d WHERE d.start >= ?1 AND d.start < ?2",
            )?;
            statement
                .query_map(params![since, now], |row| {
                    let dominant: String = row.get(3)?;
                    let mut apps: Vec<(String, i64)> = serde_json::from_str(&row.get::<_, Option<String>>(4)?.unwrap_or_default()).unwrap_or_default();
                    apps.retain(|(_, seconds)| *seconds > 0);
                    if apps.is_empty() && !dominant.is_empty() {
                        apps.push((dominant, 300));
                    }
                    Ok(Moment { start: row.get(0)?, device: row.get(1)?, active: row.get(2)?, apps })
                })?
                .collect()
        })?;
        moments.sort_by(|a, b| a.device.cmp(&b.device).then(a.start.cmp(&b.start)));

        let focused = |moment: &Moment| {
            let total: i64 = moment.apps.iter().map(|(_, s)| s).sum();
            let top = moment.apps.iter().max_by_key(|(_, s)| *s);
            moment.active >= 240
                && total > 0
                && top.is_some_and(|(app, seconds)| !games.contains(app) && *seconds as f64 / total as f64 >= FOCUS_SHARE)
        };
        // Deep focus: runs of consecutive focused moments on one device.
        let mut deep: HashSet<(Option<String>, i64)> = HashSet::new();
        let mut run: Vec<&Moment> = Vec::new();
        let mut flush = |run: &mut Vec<&Moment>| {
            if run.len() >= RUN {
                for moment in run.iter() {
                    deep.insert((moment.device.clone(), moment.start));
                }
            }
            run.clear();
        };
        for moment in &moments {
            let continues = run.last().is_some_and(|last| last.device == moment.device && moment.start - last.start == 300);
            if !continues {
                flush(&mut run);
            }
            if focused(moment) {
                run.push(moment);
            } else {
                flush(&mut run);
            }
        }
        flush(&mut run);

        // Per slot: deep-focus seconds per week index, and apps per active moment.
        let mut slot_focus: BTreeMap<(i64, i64), HashMap<i64, i64>> = BTreeMap::new();
        let mut slot_apps: BTreeMap<(i64, i64), (usize, usize)> = BTreeMap::new();
        let mut this_week = vec![0.0; 7];
        let mut usual_total = 0i64;
        for moment in &moments {
            let local = moment.start + offset;
            let day = local.div_euclid(86_400);
            let weekday = (day + 3).rem_euclid(7);
            let hour = local.rem_euclid(86_400) / 3600;
            let week = (moment.start - since).div_euclid(WEEK);
            if moment.active >= 60 {
                let apps = slot_apps.entry((weekday, hour)).or_default();
                apps.0 += moment.apps.len();
                apps.1 += 1;
            }
            if deep.contains(&(moment.device.clone(), moment.start)) {
                if moment.start >= this_week_start {
                    this_week[weekday as usize] += moment.active as f64 / 60.0;
                } else {
                    usual_total += moment.active;
                    *slot_focus.entry((weekday, hour)).or_default().entry(week).or_default() += moment.active;
                }
            }
        }
        let mut grid: Vec<Slot> = slot_apps
            .iter()
            .map(|(&(weekday, hour), &(apps, count))| {
                let focus = slot_focus.get(&(weekday, hour));
                Slot {
                    weekday: WEEKDAYS[weekday as usize],
                    hour: hour as u8,
                    focus_minutes: focus.map_or(0.0, |weeks_seen| weeks_seen.values().sum::<i64>() as f64 / 60.0 / weeks as f64),
                    apps_per_moment: apps as f64 / count.max(1) as f64,
                    weeks: focus.map_or(0, HashMap::len),
                }
            })
            .collect();
        grid.iter_mut().for_each(|slot| {
            slot.focus_minutes = (slot.focus_minutes * 10.0).round() / 10.0;
            slot.apps_per_moment = (slot.apps_per_moment * 10.0).round() / 10.0;
        });
        let mut best: Vec<Slot> = grid.iter().filter(|slot| slot.weeks >= 2 && slot.focus_minutes > 0.0).cloned().collect();
        best.sort_by(|a, b| b.focus_minutes.total_cmp(&a.focus_minutes).then(a.apps_per_moment.total_cmp(&b.apps_per_moment)));
        best.truncate(5);
        let usual = usual_total as f64 / 60.0 / weeks as f64;
        let this = this_week.iter().sum::<f64>();
        let mut summary = Vec::new();
        if let Some(top) = best.first() {
            summary.push(format!(
                "Your deepest focus is usually {} around {:02}:00 (about {:.0} minutes a week).",
                top.weekday, top.hour, top.focus_minutes
            ));
            let hours: Vec<String> = best.iter().skip(1).take(2).map(|slot| format!("{} {:02}:00", slot.weekday, slot.hour)).collect();
            if !hours.is_empty() {
                summary.push(format!("Next best: {}.", hours.join(" and ")));
            }
        } else {
            summary.push("Not enough history yet: best hours need deep focus in the same hour in at least two weeks.".into());
        }
        if usual > 0.0 {
            // Compare with the same share of a usual week, so a Tuesday isn't measured against a whole week.
            let share = (weekday_now + 1) as f64 / 7.0;
            let expected = usual * share;
            summary.push(format!(
                "This week so far: {:.0} minutes of deep focus, against about {:.0} by this point in a usual week.",
                this, expected
            ));
        }
        Ok(BestHours {
            weeks,
            grid,
            best,
            usual_week_focus_minutes: (usual * 10.0).round() / 10.0,
            this_week_focus_minutes: (this * 10.0).round() / 10.0,
            this_week_by_day: this_week.iter().map(|m| (m * 10.0).round() / 10.0).collect(),
            summary,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Monday 2026-11-30 00:00 UTC.
    const MONDAY: i64 = 1_795_996_800;

    #[test]
    fn finds_deep_focus_slots_across_weeks() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let add = |start: i64, idle: i64, apps: &[(&str, i64)]| {
            let writer = record.writer.lock().unwrap();
            writer.execute("INSERT INTO moments (start, end, dominant_app, dominant_title, titles_json, screenshot_ids, keystrokes, idle_seconds)
                            VALUES (?1, ?1 + 300, ?2, '', '[]', '[]', 0, ?3)", params![start, apps[0].0, idle]).unwrap();
            for (app, seconds) in apps {
                writer.execute("INSERT INTO moment_apps VALUES (?1, ?2, ?3)", params![start, app, seconds]).unwrap();
            }
        };
        record.set_app_kind("eldenring", Some("game")).unwrap();
        for week in 1..=3 {
            let monday = MONDAY - week * WEEK;
            // Tuesday 09:00-10:00: an hour in one editor (deep focus).
            for slot in 0..12 {
                add(monday + 86_400 + 9 * 3600 + slot * 300, 0, &[("Code", 300)]);
            }
            // Wednesday 14:00: switching between three apps (active, not focused).
            for slot in 0..6 {
                add(monday + 2 * 86_400 + 14 * 3600 + slot * 300, 0, &[("Code", 120), ("chrome", 100), ("slack", 80)]);
            }
            // Friday 21:00: a long game session isn't work.
            for slot in 0..12 {
                add(monday + 4 * 86_400 + 21 * 3600 + slot * 300, 0, &[("eldenring", 300)]);
            }
        }
        // Only two focused moments in a row: too short to count.
        add(MONDAY - WEEK + 3 * 86_400 + 8 * 3600, 0, &[("Code", 300)]);
        add(MONDAY - WEEK + 3 * 86_400 + 8 * 3600 + 300, 0, &[("Code", 300)]);
        // This week: half an hour on Monday.
        for slot in 0..6 {
            add(MONDAY + 10 * 3600 + slot * 300, 0, &[("Code", 300)]);
        }

        let hours = record.best_hours(MONDAY + 12 * 3600, 3, 0).unwrap();
        assert_eq!(hours.best.len(), 1, "{:?}", hours.best);
        let top = &hours.best[0];
        assert_eq!((top.weekday, top.hour, top.focus_minutes, top.weeks), ("Tuesday", 9, 60.0, 3));
        let wednesday = hours.grid.iter().find(|slot| slot.weekday == "Wednesday" && slot.hour == 14).unwrap();
        assert_eq!((wednesday.focus_minutes, wednesday.apps_per_moment), (0.0, 3.0));
        assert_eq!(hours.usual_week_focus_minutes, 60.0);
        assert_eq!(hours.this_week_focus_minutes, 30.0);
        assert_eq!(hours.this_week_by_day[0], 30.0);
        assert!(hours.summary[0].starts_with("Your deepest focus is usually Tuesday around 09:00"), "{:?}", hours.summary);
    }
}
