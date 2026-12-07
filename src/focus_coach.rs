//! Focus coach: what pulls you out of focus, when, and what it costs, learned from your own
//! five-minute moments; plus an optional gentle nudge when it happens again.
//!
//! A pull is the moment right after a deep-focus run (three or more focused moments in a row, as
//! in best hours) whose main app is not the one you were focused in. Its target is the app, or for
//! a browser the site named at the end of the page title ("… - YouTube - Google Chrome" is
//! YouTube). What it cost is the time until your next focused moment on that device, capped at two
//! hours. A target is a distraction once it has pulled you away at least three times on two or more
//! days in the window.
//!
//! The report is computed when asked for and nothing is stored. Nudges are off until turned on
//! (`cortexos agent coach on`); then, when you go from 15+ minutes in one app straight to a known
//! distraction and stay there five minutes, a nudge says where you were and what this usually
//! costs. At most one every 30 minutes, never in private mode.

use crate::Record;
use rusqlite::{Result, params};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

const FOCUS_SHARE: f64 = 0.8;
const RUN: usize = 3;
const LOST_CAP: i64 = 2 * 3600;
const WEEK: i64 = 7 * 86_400;
const MIN_PULLS: usize = 3;
const MIN_DAYS: usize = 2;
pub const NUDGES_SETTING: &str = "focus_coach.nudges";
pub const IGNORE_SETTING: &str = "focus_coach.ignore";

const BROWSERS: [&str; 11] = ["chrome", "msedge", "edge", "firefox", "brave", "opera", "safari", "arc", "vivaldi", "chromium", "zen"];

/// What a moment's main window is, for the coach: a site for browsers, otherwise the app.
pub fn target_of(app: &str, title: &str) -> String {
    let lower = app.to_lowercase();
    if BROWSERS.iter().any(|browser| lower.contains(browser)) {
        let normalised = title.replace(" — ", " - ").replace(" – ", " - ").replace(" | ", " - ");
        let mut parts: Vec<&str> = normalised.split(" - ").map(str::trim).filter(|part| !part.is_empty()).collect();
        if parts.last().is_some_and(|last| {
            let last = last.to_lowercase();
            BROWSERS.iter().any(|browser| last.contains(browser)) || last.contains("google chrome") || last.contains("microsoft")
        }) {
            parts.pop();
        }
        if parts.len() >= 2
            && let Some(site) = parts.last()
            && (2..=40).contains(&site.chars().count())
            && !site.contains('@')
        {
            return site.to_string();
        }
    }
    app.to_string()
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pull {
    pub target: String,
    pub times: usize,
    pub days: usize,
    /// Average minutes from leaving focus to the next focused moment.
    pub average_lost_minutes: f64,
    pub total_lost_minutes: i64,
    /// Local hour it happens most.
    pub peak_hour: i64,
    /// Pulls per local hour.
    pub hours: Vec<usize>,
    /// Apps you were focused in when it pulled you away, most first.
    pub from: Vec<String>,
    pub distraction: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FocusCoach {
    pub weeks: i64,
    /// Deep-focus minutes in the last seven days.
    pub this_week_focus_minutes: i64,
    /// Average deep-focus minutes per seven days before that.
    pub usual_week_focus_minutes: i64,
    pub longest_this_week_minutes: i64,
    /// The hour (local) with the most pulls, if any.
    pub worst_hour: Option<i64>,
    /// Targets that pulled you away, most costly first.
    pub pulls: Vec<Pull>,
    /// Short plain sentences for a weekly report.
    pub summary: Vec<String>,
    pub nudges_on: bool,
}

struct Moment {
    start: i64,
    device: Option<String>,
    active: i64,
    app: String,
    title: String,
    apps: Vec<(String, i64)>,
}

fn clock(hour: i64) -> String {
    format!("{hour:02}:00")
}

impl Record {
    pub fn focus_coach_nudges(&self) -> bool {
        self.setting(NUDGES_SETTING).ok().flatten().as_deref() == Some("on")
    }

    pub fn set_focus_coach_nudges(&self, on: bool) -> crate::source::SourceResult<()> {
        if on { self.set_setting(NUDGES_SETTING, "on") } else { self.delete_setting(NUDGES_SETTING) }
    }

    /// Apps and sites you said aren't distractions (lowercase).
    pub fn focus_coach_ignored(&self) -> Vec<String> {
        self.setting(IGNORE_SETTING).ok().flatten().and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default()
    }

    /// Mark an app or site as not a distraction (or as one again). True when the list changed.
    pub fn set_focus_coach_ignored(&self, target: &str, ignored: bool) -> crate::source::SourceResult<bool> {
        let target = target.trim().to_lowercase();
        if target.is_empty() {
            return Ok(false);
        }
        let mut list = self.focus_coach_ignored();
        let had = list.contains(&target);
        if ignored == had {
            return Ok(false);
        }
        if ignored { list.push(target) } else { list.retain(|item| *item != target) }
        list.sort();
        self.set_setting(IGNORE_SETTING, &serde_json::to_string(&list)?)?;
        Ok(true)
    }

    pub fn focus_coach(&self, now: i64, weeks: i64, utc_offset_minutes: i64) -> Result<FocusCoach> {
        let weeks = weeks.clamp(1, 26);
        let offset = utc_offset_minutes * 60;
        let since = now - weeks * WEEK;
        let games: HashSet<String> = self.read(|db| {
            let mut statement = db.prepare("SELECT app FROM app_kinds WHERE kind = 'game'")?;
            statement.query_map([], |row| row.get(0))?.collect()
        })?;
        let mut moments: Vec<Moment> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT m.start, NULL, 300 - m.idle_seconds, m.dominant_app, m.dominant_title,
                        (SELECT json_group_array(json_array(a.app, a.seconds)) FROM moment_apps a WHERE a.moment_start = m.start)
                 FROM moments m WHERE m.start >= ?1 AND m.start < ?2
                 UNION ALL
                 SELECT d.start, d.device, 300 - d.idle_seconds, d.dominant_app, d.dominant_title, d.apps_json
                 FROM device_moments d WHERE d.start >= ?1 AND d.start < ?2",
            )?;
            statement
                .query_map(params![since, now], |row| {
                    let app: String = row.get(3)?;
                    let mut apps: Vec<(String, i64)> = serde_json::from_str(&row.get::<_, Option<String>>(5)?.unwrap_or_default()).unwrap_or_default();
                    apps.retain(|(_, seconds)| *seconds > 0);
                    if apps.is_empty() && !app.is_empty() {
                        apps.push((app.clone(), 300));
                    }
                    Ok(Moment { start: row.get(0)?, device: row.get(1)?, active: row.get(2)?, app, title: row.get(4)?, apps })
                })?
                .collect()
        })?;
        moments.sort_by(|a, b| a.device.cmp(&b.device).then(a.start.cmp(&b.start)));

        let focused_app = |moment: &Moment| -> Option<String> {
            let total: i64 = moment.apps.iter().map(|(_, s)| s).sum();
            let (app, seconds) = moment.apps.iter().max_by_key(|(_, s)| *s)?;
            (moment.active >= 240 && total > 0 && !games.contains(app) && *seconds as f64 / total as f64 >= FOCUS_SHARE).then(|| app.clone())
        };
        let ignored = self.focus_coach_ignored();
        let focused: Vec<Option<String>> = moments.iter().map(focused_app).collect();
        let contiguous = |a: &Moment, b: &Moment| a.device == b.device && b.start - a.start == 300;

        // Deep runs: [first, last] index ranges.
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut index = 0;
        while index < moments.len() {
            if focused[index].is_none() {
                index += 1;
                continue;
            }
            let first = index;
            while index + 1 < moments.len() && focused[index + 1] == focused[first] && contiguous(&moments[index], &moments[index + 1]) {
                index += 1;
            }
            if index + 1 - first >= RUN {
                runs.push((first, index));
            }
            index += 1;
        }

        struct Seen {
            hours: Vec<usize>,
            days: HashSet<i64>,
            lost: Vec<i64>,
            from: BTreeMap<String, usize>,
        }
        let mut seen: HashMap<String, Seen> = HashMap::new();
        let week_start = now - WEEK;
        let mut this_week = 0i64;
        let mut earlier = 0i64;
        let mut longest = 0i64;
        for &(first, last) in &runs {
            let minutes: i64 = moments[first..=last].iter().map(|moment| moment.active).sum::<i64>() / 60;
            if moments[first].start >= week_start {
                this_week += minutes;
                longest = longest.max(minutes);
            } else {
                earlier += minutes;
            }
            let Some(next) = moments.get(last + 1).filter(|next| contiguous(&moments[last], next) && next.active >= 60) else {
                continue;
            };
            let work = focused[last].clone().unwrap_or_default();
            if next.app == work || next.app.is_empty() {
                continue;
            }
            let run_end = moments[last].start + 300;
            // It only counts when you came back to the same app within two hours: an interruption,
            // not the end of the work.
            let Some(back) = (last + 1..moments.len())
                .take_while(|&later| moments[later].device == moments[last].device && moments[later].start - run_end <= LOST_CAP)
                .find(|&later| focused[later].as_deref() == Some(work.as_str()))
                .map(|later| moments[later].start - run_end)
            else {
                continue;
            };
            let target = target_of(&next.app, &next.title);
            if ignored.contains(&target.to_lowercase()) {
                continue;
            }
            let local = next.start + offset;
            let entry = seen.entry(target).or_insert_with(|| Seen { hours: vec![0; 24], days: HashSet::new(), lost: Vec::new(), from: BTreeMap::new() });
            entry.hours[(local.rem_euclid(86_400) / 3600) as usize] += 1;
            entry.days.insert(local.div_euclid(86_400));
            entry.lost.push(back.clamp(0, LOST_CAP) / 60);
            *entry.from.entry(work).or_default() += 1;
        }

        let mut pulls: Vec<Pull> = seen
            .into_iter()
            .map(|(target, seen)| {
                let times = seen.lost.len();
                let total: i64 = seen.lost.iter().sum();
                let peak_hour = seen.hours.iter().enumerate().max_by_key(|(hour, count)| (**count, std::cmp::Reverse(*hour))).map(|(hour, _)| hour as i64).unwrap_or(0);
                let mut from: Vec<(String, usize)> = seen.from.into_iter().collect();
                from.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                Pull {
                    distraction: times >= MIN_PULLS && seen.days.len() >= MIN_DAYS,
                    target,
                    times,
                    days: seen.days.len(),
                    average_lost_minutes: (total as f64 / times.max(1) as f64 * 10.0).round() / 10.0,
                    total_lost_minutes: total,
                    peak_hour,
                    hours: seen.hours,
                    from: from.into_iter().take(3).map(|(app, _)| app).collect(),
                }
            })
            .collect();
        pulls.sort_by(|a, b| b.distraction.cmp(&a.distraction).then(b.total_lost_minutes.cmp(&a.total_lost_minutes)).then_with(|| a.target.cmp(&b.target)));

        let mut by_hour = [0usize; 24];
        for pull in &pulls {
            for (hour, count) in pull.hours.iter().enumerate() {
                by_hour[hour] += count;
            }
        }
        let worst_hour = by_hour.iter().enumerate().filter(|(_, count)| **count > 0).max_by_key(|(hour, count)| (**count, std::cmp::Reverse(*hour))).map(|(hour, _)| hour as i64);
        let usual = if weeks > 1 { earlier / (weeks - 1) } else { 0 };

        let mut summary = Vec::new();
        summary.push(match (this_week, usual) {
            (0, 0) => "No deep focus (15+ minutes in one app) recorded yet.".to_owned(),
            (week, 0) => format!("{week} minutes of deep focus in the last 7 days."),
            (week, usual) => {
                let change = (week - usual) * 100 / usual.max(1);
                format!("{week} minutes of deep focus in the last 7 days, {} your usual {usual}.", if change >= 10 { format!("{change}% above") } else if change <= -10 { format!("{}% below", -change) } else { "about".to_owned() })
            }
        });
        if longest > 0 {
            summary.push(format!("Longest stretch this week: {longest} minutes."));
        }
        for pull in pulls.iter().filter(|pull| pull.distraction).take(3) {
            summary.push(format!(
                "{} pulled you out of focus {} times, most around {}; you got back to focus after about {} minutes on average.",
                pull.target, pull.times, clock(pull.peak_hour), pull.average_lost_minutes.round() as i64
            ));
        }
        if let Some(hour) = worst_hour {
            summary.push(format!("Focus breaks most often around {}. Protect that hour, or plan easy work there.", clock(hour)));
        }
        Ok(FocusCoach {
            weeks,
            this_week_focus_minutes: this_week,
            usual_week_focus_minutes: usual,
            longest_this_week_minutes: longest,
            worst_hour,
            pulls,
            summary,
            nudges_on: self.focus_coach_nudges(),
        })
    }
}

const RELOAD: i64 = 1800;
const WORK_MIN: i64 = 15 * 60;
const GRACE: i64 = 120;
const AWAY_BEFORE_NUDGE: i64 = 300;
const COOLDOWN: i64 = 1800;

/// (distraction, since, work app and its minutes when it started, nudged).
type Away = (String, i64, Option<(String, i64)>, bool);

/// The live side: one per focus loop, ticked with each sample (from the trigger engine).
#[derive(Default)]
pub struct CoachWatch {
    enabled: bool,
    loaded_at: Option<i64>,
    /// Known distractions and their average cost in minutes.
    distractions: HashMap<String, f64>,
    /// (app or site, since, last seen) of the current work stretch.
    work: Option<(String, i64, i64)>,
    away: Option<Away>,
    last_nudge: Option<i64>,
}

impl CoachWatch {
    pub fn tick(&mut self, record: &Record, now: i64, focus: Option<(&str, &str)>, idle: bool) -> Result<()> {
        if self.loaded_at.is_none_or(|at| now - at >= RELOAD) {
            self.loaded_at = Some(now);
            self.enabled = record.focus_coach_nudges();
            self.distractions = if self.enabled {
                record
                    .focus_coach(now, 4, crate::habits::local_utc_offset_minutes())?
                    .pulls
                    .into_iter()
                    .filter(|pull| pull.distraction)
                    .map(|pull| (pull.target, pull.average_lost_minutes))
                    .collect()
            } else {
                HashMap::new()
            };
        }
        if !self.enabled || idle {
            return Ok(());
        }
        let Some((app, title)) = focus else {
            return Ok(());
        };
        let target = target_of(app, title);
        if let Some(cost) = self.distractions.get(&target).copied() {
            if self.away.as_ref().is_none_or(|(current, ..)| *current != target) {
                let from = self
                    .work
                    .as_ref()
                    .filter(|(_, since, last)| now - last <= GRACE && last - since >= WORK_MIN)
                    .map(|(work, since, last)| (work.clone(), (last - since) / 60));
                self.away = Some((target.clone(), now, from, false));
            }
            if let Some((_, since, Some((work, minutes)), nudged)) = &mut self.away
                && !*nudged
                && now - *since >= AWAY_BEFORE_NUDGE
                && self.last_nudge.is_none_or(|at| now - at >= COOLDOWN)
            {
                *nudged = true;
                if !record.capture_paused()? {
                    self.last_nudge = Some(now);
                    record.add_nudge(
                        now,
                        None,
                        &format!("Back to {work}?"),
                        &[
                            format!("You were in {work} for {minutes} minutes before {target}."),
                            format!("{target} usually keeps you out of focus about {} minutes.", cost.round() as i64),
                        ],
                    )?;
                }
            }
            return Ok(());
        }
        self.away = None;
        match &mut self.work {
            Some((current, _, last)) if *current == target => *last = now,
            // A short detour to another app doesn't end the stretch; a longer one starts a new one.
            Some((_, _, last)) if now - *last <= GRACE => {}
            _ => self.work = Some((target, now, now)),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_titles_become_sites() {
        assert_eq!(target_of("chrome", "Funny cats - YouTube - Google Chrome"), "YouTube");
        assert_eq!(target_of("msedge", "Home | Reddit — Microsoft Edge"), "Reddit");
        assert_eq!(target_of("firefox", "Inbox (3) - me@example.com - Gmail — Mozilla Firefox"), "Gmail");
        assert_eq!(target_of("firefox", "Mozilla Firefox"), "firefox");
        assert_eq!(target_of("Code", "main.rs - Harbour - Visual Studio Code"), "Code");
    }

    fn moment(writer: &rusqlite::Connection, start: i64, app: &str, title: &str) {
        writer
            .execute(
                "INSERT INTO moments (start, end, dominant_app, dominant_title, titles_json, screenshot_ids, keystrokes, idle_seconds) VALUES (?1, ?1 + 300, ?2, ?3, '[]', '[]', 0, 0)",
                params![start, app, title],
            )
            .unwrap();
        writer.execute("INSERT INTO moment_apps (moment_start, app, seconds) VALUES (?1, ?2, 300)", params![start, app]).unwrap();
    }

    #[test]
    fn learns_distractions_and_nudges_once() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let day = 86_400;
        let now = 1_765_000_000 - 1_765_000_000 % day + 20 * day;
        {
            let writer = record.writer.lock().unwrap();
            // Three days: 20 minutes in Code from 14:00, then YouTube for 15, then Code again.
            for back in [1, 2, 3] {
                let base = now - back * day + 14 * 3600;
                for step in 0..4 {
                    moment(&writer, base + step * 300, "Code", "main.rs - Harbour - Visual Studio Code");
                }
                for step in 4..7 {
                    moment(&writer, base + step * 300, "chrome", "Cats - YouTube - Google Chrome");
                }
                for step in 7..10 {
                    moment(&writer, base + step * 300, "Code", "main.rs - Harbour - Visual Studio Code");
                }
            }
        }
        let coach = record.focus_coach(now, 4, 0).unwrap();
        let youtube = coach.pulls.iter().find(|pull| pull.target == "YouTube").expect("YouTube is a pull");
        assert!(youtube.distraction);
        assert_eq!(youtube.times, 3);
        assert_eq!(youtube.days, 3);
        assert_eq!(youtube.peak_hour, 14);
        assert_eq!(youtube.average_lost_minutes, 15.0, "out at 14:20, back in Code at 14:35");
        assert_eq!(youtube.from, vec!["Code".to_owned()]);
        assert!(coach.pulls.iter().all(|pull| pull.target != "Code"), "Code never pulled you back to YouTube");
        assert!(coach.this_week_focus_minutes >= 3 * 35);
        assert!(coach.summary.iter().any(|line| line.contains("YouTube")));

        // A false positive can be marked as not a distraction.
        assert!(record.set_focus_coach_ignored("YouTube", true).unwrap());
        assert!(record.focus_coach(now, 4, 0).unwrap().pulls.is_empty());
        assert!(record.set_focus_coach_ignored("youtube", false).unwrap());

        // Nudges are off until turned on.
        let mut watch = CoachWatch::default();
        watch.tick(&record, now, Some(("Code", "x")), false).unwrap();
        assert!(record.nudges(false, 10).unwrap().is_empty());
        record.set_focus_coach_nudges(true).unwrap();
        let mut watch = CoachWatch::default();
        for second in (0..=20 * 60).step_by(5) {
            watch.tick(&record, now + second, Some(("Code", "main.rs - Harbour - Visual Studio Code")), false).unwrap();
        }
        for second in (0..=10 * 60).step_by(5) {
            watch.tick(&record, now + 20 * 60 + 5 + second, Some(("chrome", "Dogs - YouTube - Google Chrome")), false).unwrap();
        }
        let nudges = record.nudges(false, 10).unwrap();
        assert_eq!(nudges.len(), 1, "one nudge per episode");
        assert_eq!(nudges[0].title, "Back to Code?");
    }
}
