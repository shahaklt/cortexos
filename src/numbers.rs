use crate::Record;
use serde::Serialize;
use std::collections::BTreeMap;

const DAY: i64 = 86_400;

#[derive(Default, Serialize)]
pub struct Counts {
    authored: u64,
    activity: u64,
    words: u64,
}

impl Counts {
    fn record(&mut self, authored: bool, words: u64) {
        self.authored += u64::from(authored);
        self.activity += u64::from(!authored);
        self.words += words;
    }
}

#[derive(Serialize)]
pub struct Breakdown {
    id: Option<i64>,
    label: String,
    counts: Counts,
}

#[derive(Serialize)]
pub struct GrowthDay {
    day: i64,
    authored: u64,
    activity: u64,
}

#[derive(Serialize)]
pub struct Numbers {
    totals: Counts,
    moments: u64,
    sources: Vec<Breakdown>,
    projects: Vec<Breakdown>,
    growth: Vec<GrowthDay>,
}

/// Longest growth series returned for one period, so an all-time period stays bounded.
const MAX_GROWTH_DAYS: i64 = 400;

/// Entries counted by `numbers`: all time, or only those inside a period.
#[derive(Clone, Copy)]
enum Window {
    AllTime,
    Between(i64, i64),
}

impl Record {
    /// All-time totals and breakdowns with a 30-day growth series ending today.
    pub fn numbers(&self, now: i64) -> rusqlite::Result<Numbers> {
        let start = now.div_euclid(DAY).saturating_sub(29);
        self.numbers_window(Window::AllTime, start, 30)
    }

    /// Totals, breakdowns and daily growth for entries in `[from, to)`, as the desktop's global
    /// period asks. Growth covers the period's days, capped at the most recent 400.
    pub fn numbers_between(&self, from: i64, to: i64) -> rusqlite::Result<Numbers> {
        if to <= from {
            return Err(rusqlite::Error::InvalidParameterName("Numbers period is empty".into()));
        }
        let first_day = from.div_euclid(DAY);
        let last_day = (to - 1).div_euclid(DAY);
        let days = (last_day - first_day + 1).min(MAX_GROWTH_DAYS);
        self.numbers_window(Window::Between(from, to), last_day - days + 1, days)
    }

    fn numbers_window(&self, window: Window, start: i64, days: i64) -> rusqlite::Result<Numbers> {
        self.read(|connection| {
            let tx = connection.unchecked_transaction()?;
            let (from, to) = match window {
                Window::AllTime => (i64::MIN, i64::MAX),
                Window::Between(from, to) => (from, to),
            };
            let moments = tx.query_row(
                "SELECT count(*) FROM moments WHERE start >= ?1 AND start < ?2",
                [from, to],
                |row| row.get(0),
            )?;
            let mut totals = Counts::default();
            let mut sources = BTreeMap::<String, Counts>::new();
            let mut projects = BTreeMap::<(Option<i64>, String), Counts>::new();
            let mut growth: Vec<_> = (start..start + days).map(|day| GrowthDay {
                day: day.saturating_mul(DAY), authored: 0, activity: 0,
            }).collect();
            {
                let mut query = tx.prepare_cached(
                    "SELECT e.tier, e.source, e.project_id, coalesce(p.name, 'Unattributed'), e.occurred_at,
                            CASE WHEN e.tier = 1 THEN CAST(coalesce(
                                (SELECT v.content FROM entry_versions v WHERE v.entry_id = e.id ORDER BY v.id DESC LIMIT 1),
                                e.content
                            ) AS BLOB) ELSE NULL END
                     FROM entries e LEFT JOIN projects p ON p.id = e.project_id
                     WHERE e.tombstoned = 0 AND e.occurred_at >= ?1 AND e.occurred_at < ?2",
                )?;
                let mut rows = query.query([from, to])?;
                while let Some(row) = rows.next()? {
                    let authored = row.get::<_, u8>(0)? == 1;
                    let source = row.get::<_, String>(1)?;
                    let project = (row.get::<_, Option<i64>>(2)?, row.get::<_, String>(3)?);
                    let time = row.get::<_, i64>(4)?;
                    let words = row.get::<_, Option<Vec<u8>>>(5)?
                        .map_or(0, |body| String::from_utf8_lossy(&body).split_whitespace().count() as u64);
                    totals.record(authored, words);
                    sources.entry(source).or_default().record(authored, words);
                    projects.entry(project).or_default().record(authored, words);
                    let offset = time.div_euclid(DAY) - start;
                    if (0..days).contains(&offset) {
                        let day = &mut growth[offset as usize];
                        day.authored += u64::from(authored);
                        day.activity += u64::from(!authored);
                    }
                }
            }
            tx.commit()?;
            let mut sources: Vec<_> = sources.into_iter().map(|(label, counts)| Breakdown {
                id: None, label, counts,
            }).collect();
            let mut projects: Vec<_> = projects.into_iter().map(|((id, label), counts)| Breakdown {
                id, label, counts,
            }).collect();
            let by_volume = |part: &Breakdown| {
                (std::cmp::Reverse(part.counts.authored + part.counts.activity), part.label.to_lowercase())
            };
            sources.sort_by_cached_key(by_volume);
            projects.sort_by_cached_key(by_volume);
            Ok(Numbers { totals, moments, sources, projects, growth })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn numbers_between_counts_only_the_period() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("record.db");
        let record = Record::open(&path).unwrap();
        let connection = Connection::open(&path).unwrap();
        let day = 20_000 * DAY;
        for (index, time) in [day - DAY, day + 10, day + 20, day + 3 * DAY].into_iter().enumerate() {
            connection
                .execute(
                    "INSERT INTO entries(source, source_ref, kind, tier, occurred_at, content, content_hash)
                     VALUES ('notes', ?1, 'note', 1, ?2, ?3, ?4)",
                    rusqlite::params![
                        format!("ref-{index}"),
                        time,
                        format!("one two {index}").into_bytes(),
                        <sha2::Sha256 as sha2::Digest>::digest(format!("one two {index}")).to_vec()
                    ],
                )
                .unwrap();
        }
        let report = serde_json::to_value(record.numbers_between(day, day + 2 * DAY).unwrap()).unwrap();
        assert_eq!(report["totals"]["authored"], 2);
        assert_eq!(report["totals"]["words"], 6);
        let growth = report["growth"].as_array().unwrap();
        assert_eq!(growth.len(), 2);
        assert_eq!(growth[0]["day"], day);
        assert_eq!(growth[0]["authored"], 2);
        assert!(record.numbers_between(day, day).is_err());
    }
}
