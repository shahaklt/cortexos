use crate::{Attribution, Moment, Record};
use rusqlite::{Result, params};
use std::collections::{BTreeMap, BTreeSet};

const SECONDS: i64 = 300;

#[derive(Default)]
struct Bucket {
    apps: BTreeMap<String, i64>,
    /// Like `apps`, without idle time: what was actually used.
    active: BTreeMap<String, i64>,
    titles: BTreeMap<String, i64>,
    clipboard: Option<[u8; 32]>,
    screenshots: BTreeSet<i64>,
    keystrokes: u32,
    idle: u16,
}

#[derive(Default)]
pub struct AmbientMoments {
    pending: BTreeMap<i64, Bucket>,
}

impl AmbientMoments {
    fn bucket(&mut self, at: i64) -> &mut Bucket {
        self.pending
            .entry(at.div_euclid(SECONDS) * SECONDS)
            .or_default()
    }

    /// Samples only effective time, so intervals crossing a boundary contribute to both moments.
    pub fn focus(&mut self, start: i64, end: i64, app: &str, title: &str, idle: bool) {
        let mut cursor = start;
        while cursor < end {
            let boundary = (cursor.div_euclid(SECONDS) + 1) * SECONDS;
            let duration = end.min(boundary) - cursor;
            let bucket = self.bucket(cursor);
            *bucket.apps.entry(app.to_owned()).or_default() += duration;
            if !title.is_empty() {
                *bucket.titles.entry(title.to_owned()).or_default() += duration;
            }
            if !idle {
                *bucket.active.entry(app.to_owned()).or_default() += duration;
            }
            if idle {
                bucket.idle = bucket
                    .idle
                    .saturating_add(duration as u16)
                    .min(SECONDS as u16);
            }
            cursor += duration;
        }
    }

    pub fn clipboard(&mut self, at: i64, digest: [u8; 32]) {
        self.bucket(at).clipboard = Some(digest);
    }

    pub fn screenshot(&mut self, at: i64, screenshot_id: i64) {
        self.bucket(at).screenshots.insert(screenshot_id);
    }

    pub fn keystrokes(&mut self, at: i64, count: u32) {
        let bucket = self.bucket(at);
        bucket.keystrokes = bucket.keystrokes.saturating_add(count);
    }

    /// Keep an unfinished moment in memory. Failed writes leave their data available for retry.
    pub fn flush_before(&mut self, record: &Record, cutoff: i64) -> Result<usize> {
        let mut written = 0;
        while let Some((&start, bucket)) = self.pending.first_key_value() {
            if start + SECONDS > cutoff {
                break;
            }
            let app = ranked(&bucket.apps).next().unwrap_or_default();
            let titles: Vec<_> = ranked(&bucket.titles).take(8).collect();
            let title = titles.first().copied().unwrap_or_default();
            let screenshots: Vec<_> = bucket.screenshots.iter().copied().collect();
            let apps: Vec<(&str, i64)> = ranked(&bucket.active)
                .take(16)
                .map(|name| (name, bucket.active[name]))
                .collect();
            let id = record.write_moment(&Moment {
                start,
                dominant_app: app,
                dominant_title: title,
                titles: &titles,
                clipboard_digest: bucket.clipboard.as_ref().map(<[u8; 32]>::as_slice),
                screenshot_ids: &screenshots,
                keystrokes: bucket.keystrokes,
                idle_seconds: bucket.idle,
                apps: &apps,
                attribution: Attribution {
                    window_title: Some(title),
                    ..Attribution::default()
                },
            })?;
            self.pending.remove(&start);
            written += usize::from(id != 0);
        }
        Ok(written)
    }
}

fn ranked(activity: &BTreeMap<String, i64>) -> impl Iterator<Item = &str> {
    let mut items: Vec<_> = activity.iter().collect();
    items.sort_by(|(left_name, left_time), (right_name, right_time)| {
        right_time
            .cmp(left_time)
            .then_with(|| left_name.cmp(right_name))
    });
    items.into_iter().map(|(name, _)| name.as_str())
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AppUsage {
    pub app: String,
    /// Active foreground seconds in the window.
    pub seconds: i64,
    /// Five-minute moments the app appeared in.
    pub moments: i64,
    pub first_seen: i64,
    pub last_seen: i64,
}

impl Record {
    /// Foreground time per app between `start` and `end`, most used first. Moments written
    /// before per-app splits existed count their dominant app for the moment's active time.
    pub fn app_usage(&self, start: i64, end: i64, limit: u32) -> Result<Vec<AppUsage>> {
        self.read(|db| {
            let mut statement = db.prepare_cached(
                "WITH usage(app, seconds, at) AS (
                     SELECT a.app, a.seconds, a.moment_start FROM moment_apps a
                     WHERE a.moment_start >= ?1 AND a.moment_start < ?2
                     UNION ALL
                     SELECT m.dominant_app, 300 - m.idle_seconds, m.start FROM moments m
                     WHERE m.start >= ?1 AND m.start < ?2 AND m.idle_seconds < 300
                       AND m.dominant_app != ''
                       AND NOT EXISTS (SELECT 1 FROM moment_apps a WHERE a.moment_start = m.start)
                     UNION ALL
                     SELECT j.value ->> 0, j.value ->> 1, d.start FROM device_moments d, json_each(d.apps_json) j
                     WHERE d.start >= ?1 AND d.start < ?2
                 )
                 SELECT app, sum(seconds), count(*), min(at), max(at) + 300 FROM usage
                 GROUP BY app ORDER BY sum(seconds) DESC, app LIMIT ?3",
            )?;
            statement
                .query_map(params![start, end, limit], |row| {
                    Ok(AppUsage {
                        app: row.get(0)?,
                        seconds: row.get(1)?,
                        moments: row.get(2)?,
                        first_seen: row.get(3)?,
                        last_seen: row.get(4)?,
                    })
                })?
                .collect()
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct RibbonHour {
    pub start: i64,
    pub authored: u64,
    pub activity: u64,
    pub ambient: u64,
    pub failures: u64,
    pub screenshots: u64,
}

impl Record {
    /// Return fixed hourly bins. Callers choose day bounds in their local time zone.
    pub fn day_ribbon(&self, start: i64, end: i64) -> Result<Vec<RibbonHour>> {
        let span = end
            .checked_sub(start)
            .filter(|span| (1..=93_600).contains(span));
        let Some(span) = span else {
            return Err(rusqlite::Error::InvalidParameterName(
                "Invalid ribbon day bounds".into(),
            ));
        };
        let mut hours: Vec<_> = (0..(span + 3599) / 3600)
            .map(|hour| RibbonHour {
                start: start + hour * 3600,
                authored: 0,
                activity: 0,
                ambient: 0,
                failures: 0,
                screenshots: 0,
            })
            .collect();
        self.read(|connection| {
            let mut entries = connection.prepare_cached(
                "SELECT (occurred_at - ?1) / 3600, tier, count(*),
                        sum(CASE WHEN exit_code <> 0 THEN 1 ELSE 0 END)
                 FROM entries LEFT JOIN shell_commands ON shell_commands.entry_id = entries.id
                 WHERE occurred_at >= ?1 AND occurred_at < ?2 AND tombstoned = 0
                 GROUP BY 1, 2",
            )?;
            let mut rows = entries.query(params![start, end])?;
            while let Some(row) = rows.next()? {
                let hour = &mut hours[row.get::<_, usize>(0)?];
                let count: u64 = row.get(2)?;
                match row.get::<_, u8>(1)? {
                    1 => hour.authored = count,
                    2 => hour.activity = count,
                    _ => {}
                }
                hour.failures += row.get::<_, u64>(3)?;
            }
            let mut moments = connection.prepare_cached(
                "SELECT (start - ?1) / 3600, count(*), sum(json_array_length(screenshot_ids)) FROM moments
                 WHERE start >= ?1 AND start < ?2 GROUP BY 1",
            )?;
            let mut rows = moments.query(params![start, end])?;
            while let Some(row) = rows.next()? {
                let hour = &mut hours[row.get::<_, usize>(0)?];
                hour.ambient = row.get(1)?;
                hour.screenshots = row.get(2)?;
            }
            Ok(())
        })?;
        Ok(hours)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MomentCard {
    pub start: i64,
    pub end: i64,
    pub dominant_app: String,
    pub dominant_title: String,
    pub titles: Vec<String>,
    pub had_clipboard_change: bool,
    pub screenshot_ids: Vec<i64>,
    pub keystrokes: u32,
    pub idle_seconds: u16,
    pub project_id: Option<i64>,
    pub promoted_entry_id: Option<i64>,
    /// Shell commands run in this five-minute window, as stored (already secret-screened at capture).
    pub commands: Vec<MomentCommand>,
    /// System events in the window: boot, sleep, wake, VPN, Docker.
    pub system_events: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct MomentCommand {
    pub entry_id: i64,
    pub occurred_at: i64,
    pub command: String,
    pub exit_code: Option<i64>,
}

impl Record {
    pub fn moment_at(&self, time: i64) -> Result<Option<MomentCard>> {
        use rusqlite::OptionalExtension;
        let start = time
            .div_euclid(SECONDS)
            .checked_mul(SECONDS)
            .ok_or_else(|| rusqlite::Error::InvalidParameterName("Invalid moment time".into()))?;
        self.read(|connection| {
            connection.query_row(
                "SELECT start, end, dominant_app, dominant_title, titles_json, clipboard_digest IS NOT NULL,
                        screenshot_ids, keystrokes, idle_seconds, project_id, moment_promotions.entry_id, system_events
                 FROM moments LEFT JOIN moment_promotions ON moment_promotions.moment_start = moments.start
                 WHERE start = ?1",
                [start],
                |row| Ok(MomentCard {
                    start: row.get(0)?,
                    end: row.get(1)?,
                    dominant_app: row.get(2)?,
                    dominant_title: row.get(3)?,
                    titles: crate::decode_list(&row.get::<_, String>(4)?, 4)?,
                    had_clipboard_change: row.get(5)?,
                    screenshot_ids: serde_json::from_str(&row.get::<_, String>(6)?).map_err(|error| {
                        rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(error))
                    })?,
                    keystrokes: row.get(7)?,
                    idle_seconds: row.get(8)?,
                    project_id: row.get(9)?,
                    promoted_entry_id: row.get(10)?,
                    commands: Vec::new(),
                    system_events: serde_json::from_str(&row.get::<_, String>(11)?).unwrap_or_default(),
                }),
            ).optional()?
            .map(|mut card| {
                let mut statement = connection.prepare_cached(
                    "SELECT e.id, e.occurred_at, CAST(e.content AS TEXT), s.exit_code
                     FROM entries e JOIN shell_commands s ON s.entry_id = e.id
                     WHERE e.occurred_at >= ?1 AND e.occurred_at < ?2 AND e.tombstoned = 0
                     ORDER BY e.occurred_at, e.id LIMIT 50",
                )?;
                card.commands = statement
                    .query_map([card.start, card.end], |row| Ok(MomentCommand {
                        entry_id: row.get(0)?,
                        occurred_at: row.get(1)?,
                        command: row.get(2)?,
                        exit_code: row.get(3)?,
                    }))?
                    .collect::<Result<_>>()?;
                Ok(card)
            })
            .transpose()
        })
    }
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub(crate) fn focus_allowed(app: &str, title: &str) -> bool {
    let app = app.to_ascii_lowercase();
    let title = title.to_ascii_lowercase();
    ![
        "keepass",
        "bitwarden",
        "1password",
        "password",
        "authenticator",
        "lastpass",
        "dashlane",
        "enpass",
        "credentialuibroker",
    ]
    .iter()
    .any(|pattern| app.contains(pattern))
        && !["private browsing", "incognito", "inprivate", "private window"]
            .iter()
            .any(|pattern| title.contains(pattern))
}

#[cfg(target_os = "linux")]
pub(crate) fn on_battery() -> bool {
    battery_discharging(std::path::Path::new("/sys/class/power_supply"))
}

#[cfg(target_os = "linux")]
fn battery_discharging(root: &std::path::Path) -> bool {
    use std::fs;

    fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let path = entry.path();
            let read_is = |file, expected| {
                fs::read_to_string(path.join(file)).is_ok_and(|value| value.trim() == expected)
            };
            read_is("type", "Battery") && read_is("status", "Discharging")
        })
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn capture_backs_off_only_for_discharging_batteries() {
    let fixture = tempfile::tempdir().unwrap();
    let battery = fixture.path().join("BAT0");
    std::fs::create_dir(&battery).unwrap();
    std::fs::write(battery.join("type"), "Battery\n").unwrap();
    std::fs::write(battery.join("status"), "Charging\n").unwrap();
    assert!(!battery_discharging(fixture.path()));
    std::fs::write(battery.join("status"), "Discharging\n").unwrap();
    assert!(battery_discharging(fixture.path()));
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct SpineRung {
    pub start: i64,
    pub project_id: Option<i64>,
    pub events: u64,
    pub failed: bool,
    pub screenshot: bool,
}

impl Record {
    /// Return only populated activity minutes and screenshot markers for the selected day.
    pub fn spine_rungs(&self, start: i64, end: i64) -> Result<Vec<SpineRung>> {
        if !end
            .checked_sub(start)
            .is_some_and(|span| (1..=93_600).contains(&span))
        {
            return Err(rusqlite::Error::InvalidParameterName(
                "Invalid spine day bounds".into(),
            ));
        }
        self.read(|connection| {
            let mut statement = connection.prepare_cached(
                "WITH activity AS (
                    SELECT (occurred_at - ?1) / 60 AS minute, project_id,
                           count(*) AS events, max(coalesce(exit_code <> 0, 0)) AS failed
                    FROM entries LEFT JOIN shell_commands ON shell_commands.entry_id = entries.id
                    WHERE occurred_at >= ?1 AND occurred_at < ?2 AND tier = 2 AND tombstoned = 0
                    GROUP BY minute, project_id
                 ), film AS (
                    SELECT DISTINCT (occurred_at - ?1) / 60 AS minute
                    FROM screenshots WHERE occurred_at >= ?1 AND occurred_at < ?2
                 ), rungs AS (
                    SELECT activity.minute, project_id, events, failed, film.minute IS NOT NULL AS screenshot
                    FROM activity LEFT JOIN film ON film.minute = activity.minute
                    UNION ALL
                    SELECT film.minute, NULL, 0, 0, 1 FROM film
                    WHERE NOT EXISTS (SELECT 1 FROM activity WHERE activity.minute = film.minute)
                 )
                 SELECT ?1 + minute * 60, project_id, events, failed, screenshot
                 FROM rungs ORDER BY minute, project_id",
            )?;
            statement.query_map(params![start, end], |row| Ok(SpineRung {
                start: row.get(0)?,
                project_id: row.get(1)?,
                events: row.get(2)?,
                failed: row.get(3)?,
                screenshot: row.get(4)?,
            }))?.collect()
        })
    }
}
