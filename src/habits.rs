//! Habits: the user's routines, learned locally from five-minute moments and per-app time.
//!
//! Nothing here leaves the machine and nothing is stored: habits are recomputed from the record
//! on request, so deleting moments (retention, discard windows) also removes what was learned
//! from them. Days roll over at 04:00 local time, so a late night belongs to the day before.

use crate::Record;
use rusqlite::{Result, params};
use std::collections::{BTreeMap, BTreeSet};

const DAY: i64 = 86_400;
const ROLLOVER: i64 = 4 * 3600;
const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const PARTS: [(&str, u32, u32); 4] = [("morning", 5, 12), ("afternoon", 12, 17), ("evening", 17, 22), ("night", 22, 5)];

#[derive(Debug, serde::Serialize)]
pub struct Habits {
    pub days_observed: usize,
    pub utc_offset_minutes: i64,
    /// Median clock times ("HH:MM") and active hours of a usual day.
    pub usual_start: Option<String>,
    pub usual_end: Option<String>,
    pub usual_active_hours: f64,
    /// Share of observed days with activity in each local hour, 0..1, index 0 = 00:00.
    pub hours: Vec<f64>,
    /// Average active hours per weekday, Monday first.
    pub weekdays: BTreeMap<&'static str, f64>,
    /// Top apps per part of day, as average active minutes per observed day.
    pub apps_by_part_of_day: BTreeMap<&'static str, Vec<(String, f64)>>,
    pub usual_session_minutes: f64,
    pub longest_session_minutes: i64,
    pub today: Today,
    /// The same, in plain sentences.
    pub summary: Vec<String>,
}

#[derive(Debug, Default, serde::Serialize)]
pub struct Today {
    pub started_at: Option<String>,
    pub active_hours: f64,
    /// Median active hours on past days by this time of day.
    pub usual_by_now: f64,
    /// Apps used far more than usual today: (app, minutes today, usual minutes per day).
    pub unusual_apps: Vec<(String, i64, f64)>,
    /// Apps used today (5+ minutes) that were not used at all in the window.
    pub new_apps: Vec<String>,
}

#[derive(Default)]
struct DayStats {
    first: i64,
    last_end: i64,
    active: i64,
    hours: BTreeSet<u32>,
}

fn clock(seconds_since_midnight: i64) -> String {
    let seconds = seconds_since_midnight.rem_euclid(DAY);
    format!("{:02}:{:02}", seconds / 3600, seconds % 3600 / 60)
}

fn median(values: &mut [f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len() % 2 == 1 { values[middle] } else { (values[middle - 1] + values[middle]) / 2.0 }
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn part_of_day(hour: u32) -> &'static str {
    PARTS
        .iter()
        .find(|(_, from, to)| if from < to { (*from..*to).contains(&hour) } else { hour >= *from || hour < *to })
        .map(|(name, _, _)| *name)
        .unwrap_or("night")
}

impl Record {
    /// Habits over the `days` before `now`, with `now`'s own day as "today". Moments from linked
    /// devices count too, so the routine is the person's, not one machine's.
    pub fn habits(&self, now: i64, days: i64, utc_offset_minutes: i64) -> Result<Habits> {
        let offset = utc_offset_minutes * 60;
        // A "day" is local time shifted back by the rollover, divided into whole days.
        let day_of = |at: i64| (at + offset - ROLLOVER).div_euclid(DAY);
        let today = day_of(now);
        let window_start = (today - days) * DAY - offset + ROLLOVER;
        let rows: Vec<(i64, i64, String, i64)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT m.start, 300 - m.idle_seconds, coalesce(a.app, m.dominant_app),
                        coalesce(a.seconds, 300 - m.idle_seconds)
                 FROM moments m LEFT JOIN moment_apps a ON a.moment_start = m.start
                 WHERE m.start >= ?1 AND m.start < ?2 AND m.idle_seconds < 240
                 UNION ALL
                 SELECT d.start, 300 - d.idle_seconds, j.value ->> 0, j.value ->> 1
                 FROM device_moments d, json_each(d.apps_json) j
                 WHERE d.start >= ?1 AND d.start < ?2 AND d.idle_seconds < 240
                 ORDER BY 1",
            )?;
            statement
                .query_map(params![window_start, now], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?
                .collect()
        })?;

        let mut per_day: BTreeMap<i64, DayStats> = BTreeMap::new();
        let mut apps_past: BTreeMap<(&'static str, String), i64> = BTreeMap::new();
        let mut app_totals_past: BTreeMap<String, i64> = BTreeMap::new();
        let mut apps_today: BTreeMap<String, i64> = BTreeMap::new();
        let mut moments: Vec<(i64, i64)> = Vec::new();
        for (start, active, app, seconds) in &rows {
            let day = day_of(*start);
            let local = start + offset;
            let hour = (local.rem_euclid(DAY) / 3600) as u32;
            if moments.last().is_none_or(|(last, _)| last != start) {
                moments.push((*start, *active));
                let stats = per_day.entry(day).or_insert_with(|| DayStats { first: *start, ..Default::default() });
                stats.last_end = start + 300;
                stats.active += active;
                stats.hours.insert(hour);
            }
            if app.is_empty() {
                continue;
            }
            if day == today {
                *apps_today.entry(app.clone()).or_default() += seconds;
            } else {
                *apps_past.entry((part_of_day(hour), app.clone())).or_default() += seconds;
                *app_totals_past.entry(app.clone()).or_default() += seconds;
            }
        }

        let past: Vec<(&i64, &DayStats)> = per_day.iter().filter(|(day, _)| **day != today).collect();
        let observed = past.len();
        let since_midnight = |at: i64| (at + offset).rem_euclid(DAY);
        // Clock times after midnight but before the rollover sort after the evening.
        let day_clock = |at: i64| (since_midnight(at) - ROLLOVER).rem_euclid(DAY);
        let mut starts: Vec<f64> = past.iter().map(|(_, s)| day_clock(s.first) as f64).collect();
        let mut ends: Vec<f64> = past.iter().map(|(_, s)| day_clock(s.last_end - 1) as f64 + 1.0).collect();
        let mut active: Vec<f64> = past.iter().map(|(_, s)| s.active as f64 / 3600.0).collect();
        let usual_start = (observed > 0).then(|| clock(median(&mut starts) as i64 + ROLLOVER));
        let usual_end = (observed > 0).then(|| clock(median(&mut ends) as i64 + ROLLOVER));
        let usual_active_hours = round1(median(&mut active));

        let mut hours = vec![0.0; 24];
        let mut weekday_sum = [0.0; 7];
        let mut weekday_days = [0usize; 7];
        for (day, stats) in &past {
            for hour in &stats.hours {
                hours[*hour as usize] += 1.0 / observed as f64;
            }
            // 1970-01-01 was a Thursday.
            let weekday = (**day + 3).rem_euclid(7) as usize;
            weekday_sum[weekday] += stats.active as f64 / 3600.0;
            weekday_days[weekday] += 1;
        }
        let hours: Vec<f64> = hours.into_iter().map(|share| (share * 100.0).round() / 100.0).collect();
        let weekdays = WEEKDAYS
            .iter()
            .enumerate()
            .filter(|(index, _)| weekday_days[*index] > 0)
            .map(|(index, name)| (*name, round1(weekday_sum[index] / weekday_days[index] as f64)))
            .collect();

        let mut apps_by_part_of_day: BTreeMap<&'static str, Vec<(String, f64)>> = BTreeMap::new();
        for ((part, app), seconds) in apps_past {
            apps_by_part_of_day.entry(part).or_default().push((app, round1(seconds as f64 / 60.0 / observed.max(1) as f64)));
        }
        for apps in apps_by_part_of_day.values_mut() {
            apps.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            apps.retain(|(_, minutes)| *minutes >= 1.0);
            apps.truncate(5);
        }
        apps_by_part_of_day.retain(|_, apps| !apps.is_empty());

        // Sessions: runs of back-to-back active moments, outside today.
        let mut sessions: Vec<f64> = Vec::new();
        let mut run: Option<(i64, i64)> = None;
        for (start, _) in moments.iter().filter(|(start, _)| day_of(*start) != today) {
            run = match run {
                Some((first, last)) if *start == last + 300 => Some((first, *start)),
                Some((first, last)) => {
                    sessions.push((last + 300 - first) as f64 / 60.0);
                    Some((*start, *start))
                }
                None => Some((*start, *start)),
            };
        }
        if let Some((first, last)) = run {
            sessions.push((last + 300 - first) as f64 / 60.0);
        }
        let longest_session_minutes = sessions.iter().copied().fold(0.0, f64::max) as i64;
        let usual_session_minutes = round1(median(&mut sessions));

        let mut today_stats = Today::default();
        if let Some(stats) = per_day.get(&today) {
            today_stats.started_at = Some(clock(since_midnight(stats.first)));
            today_stats.active_hours = round1(stats.active as f64 / 3600.0);
        }
        let now_clock = day_clock(now);
        let mut by_now: Vec<f64> = past
            .iter()
            .map(|(day, _)| {
                moments
                    .iter()
                    .filter(|(start, _)| day_of(*start) == **day && day_clock(*start) < now_clock)
                    .map(|(_, active)| *active as f64 / 3600.0)
                    .sum()
            })
            .collect();
        today_stats.usual_by_now = round1(median(&mut by_now));
        for (app, seconds) in &apps_today {
            let usual = app_totals_past.get(app).copied().unwrap_or(0) as f64 / 60.0 / observed.max(1) as f64;
            let minutes = seconds / 60;
            if usual == 0.0 && minutes >= 5 && observed > 0 {
                today_stats.new_apps.push(app.clone());
            } else if minutes >= 15 && minutes as f64 > 3.0 * usual {
                today_stats.unusual_apps.push((app.clone(), minutes, round1(usual)));
            }
        }
        today_stats.unusual_apps.sort_by(|a, b| b.1.cmp(&a.1));

        let mut summary = Vec::new();
        if observed < 3 {
            summary.push(format!("Only {observed} day(s) of activity so far; habits get clearer after a week."));
        }
        if let (Some(start), Some(end)) = (&usual_start, &usual_end) {
            summary.push(format!("A usual day runs {start} to {end}, with about {usual_active_hours} active hours."));
        }
        let busiest = weekday_sum
            .iter()
            .enumerate()
            .filter(|(index, _)| weekday_days[*index] > 0)
            .max_by(|a, b| (a.1 / weekday_days[a.0] as f64).total_cmp(&(b.1 / weekday_days[b.0] as f64)));
        if let Some((index, _)) = busiest.filter(|_| observed >= 7) {
            summary.push(format!("{} is usually the busiest day.", WEEKDAYS[index]));
        }
        for (part, _, _) in PARTS {
            if let Some((app, minutes)) = apps_by_part_of_day.get(part).and_then(|apps| apps.first()) {
                summary.push(format!("In the {part}, mostly {app} (about {} minutes a day).", minutes.round()));
            }
        }
        if usual_session_minutes > 0.0 {
            summary.push(format!(
                "Focus sessions usually last {} minutes; the longest was {}.",
                usual_session_minutes.round(),
                longest_session_minutes
            ));
        }
        if let Some(started) = &today_stats.started_at {
            let pace = if today_stats.active_hours > today_stats.usual_by_now * 1.25 + 0.25 {
                "more than usual by now"
            } else if today_stats.active_hours < today_stats.usual_by_now * 0.75 - 0.25 {
                "less than usual by now"
            } else {
                "about usual for this time"
            };
            summary.push(format!("Today started at {started}: {} active hours, {pace}.", today_stats.active_hours));
        }
        for (app, minutes, usual) in &today_stats.unusual_apps {
            summary.push(format!("Unusual today: {minutes} minutes of {app} (usually {usual})."));
        }
        if !today_stats.new_apps.is_empty() {
            summary.push(format!("New today: {}.", today_stats.new_apps.join(", ")));
        }

        Ok(Habits {
            days_observed: observed,
            utc_offset_minutes,
            usual_start,
            usual_end,
            usual_active_hours,
            hours,
            weekdays,
            apps_by_part_of_day,
            usual_session_minutes,
            longest_session_minutes,
            today: today_stats,
            summary,
        })
    }
}

/// This machine's current offset from UTC, in minutes (positive east of Greenwich).
pub fn local_utc_offset_minutes() -> i64 {
    #[cfg(windows)]
    // SAFETY: fills a caller-owned struct.
    unsafe {
        use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        let mut info: TIME_ZONE_INFORMATION = std::mem::zeroed();
        let bias = match GetTimeZoneInformation(&mut info) {
            2 => info.Bias + info.DaylightBias,
            0xFFFF_FFFF => return 0,
            _ => info.Bias + info.StandardBias,
        };
        -i64::from(bias)
    }
    #[cfg(unix)]
    // SAFETY: localtime_r fills a caller-owned struct from a caller-owned time.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() { 0 } else { tm.tm_gmtoff as i64 / 60 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribution, Moment};

    fn moment(record: &Record, start: i64, app: &str, idle: u16) {
        record
            .write_moment(&Moment {
                start,
                dominant_app: app,
                dominant_title: "",
                titles: &[],
                clipboard_digest: None,
                screenshot_ids: &[],
                keystrokes: 0,
                idle_seconds: idle,
                apps: &[(app, 300 - i64::from(idle))],
                attribution: Attribution::default(),
            })
            .unwrap();
    }

    #[test]
    fn learns_a_routine_and_notices_an_unusual_day() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        // Ten days from Monday 2026-11-23 (UTC+2): editor 09:00-12:00, browser 13:00-15:00 local.
        let offset = 120;
        let monday = 1_795_392_000 - offset * 60; // 2026-11-23 00:00 local
        for day in 0..10 {
            let base = monday + day * DAY;
            for slot in 0..36 {
                moment(&record, base + 9 * 3600 + slot * 300, "editor", 0);
            }
            for slot in 0..24 {
                moment(&record, base + 13 * 3600 + slot * 300, "browser", 30);
            }
        }
        // Today (day 10): a late start and two hours of a game.
        let today = monday + 10 * DAY;
        for slot in 0..24 {
            moment(&record, today + 11 * 3600 + slot * 300, "game", 0);
        }
        // Idle moments are not activity.
        moment(&record, today + 3 * 3600, "editor", 300);

        let habits = record.habits(today + 14 * 3600, 28, offset).unwrap();
        assert_eq!(habits.days_observed, 10);
        assert_eq!(habits.usual_start.as_deref(), Some("09:00"));
        assert_eq!(habits.usual_end.as_deref(), Some("15:00"));
        assert_eq!(habits.usual_active_hours, 4.8);
        assert_eq!((habits.hours[9], habits.hours[12], habits.hours[14]), (1.0, 0.0, 1.0));
        assert_eq!(habits.apps_by_part_of_day["morning"][0], ("editor".into(), 180.0));
        assert_eq!(habits.apps_by_part_of_day["afternoon"][0].0, "browser");
        assert_eq!((habits.usual_session_minutes, habits.longest_session_minutes), (150.0, 180));
        assert_eq!(habits.today.started_at.as_deref(), Some("11:00"));
        assert_eq!(habits.today.new_apps, ["game"]);
        // By 14:00 a usual day has 3 h of editor and 1 h of browser (at 270/300 active).
        assert_eq!(habits.today.usual_by_now, 3.9);
        assert!(habits.summary.iter().any(|line| line == "A usual day runs 09:00 to 15:00, with about 4.8 active hours."));
        assert!(habits.summary.iter().any(|line| line.starts_with("Today started at 11:00: 2 active hours, less than usual")));
        assert!(habits.summary.iter().any(|line| line == "New today: game."));
        assert_eq!(habits.weekdays["Monday"], 4.8);
    }

    #[test]
    fn late_nights_belong_to_the_day_before() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let base = 1_795_392_000; // Monday 00:00 UTC
        for day in 0..4 {
            for slot in 0..24 {
                // 23:00 to 01:00 UTC every night.
                moment(&record, base + day * DAY + 23 * 3600 + slot * 300, "game", 0);
            }
        }
        let habits = record.habits(base + 5 * DAY + 12 * 3600, 28, 0).unwrap();
        assert_eq!(habits.usual_start.as_deref(), Some("23:00"));
        assert_eq!(habits.usual_end.as_deref(), Some("01:00"));
        assert_eq!(habits.usual_session_minutes, 120.0);
        assert_eq!(habits.apps_by_part_of_day["night"][0].0, "game");
    }
}
