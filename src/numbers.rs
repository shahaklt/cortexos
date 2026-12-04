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

impl Record {
    pub fn numbers(&self, now: i64) -> rusqlite::Result<Numbers> {
        let start = now.div_euclid(DAY).saturating_sub(29);
        self.read(|connection| {
            let tx = connection.unchecked_transaction()?;
            let moments = tx.query_row("SELECT count(*) FROM moments", [], |row| row.get(0))?;
            let mut totals = Counts::default();
            let mut sources = BTreeMap::<String, Counts>::new();
            let mut projects = BTreeMap::<(Option<i64>, String), Counts>::new();
            let mut growth: Vec<_> = (start..start + 30).map(|day| GrowthDay {
                day: day.saturating_mul(DAY), authored: 0, activity: 0,
            }).collect();
            {
                let mut query = tx.prepare_cached(
                    "SELECT e.tier, e.source, e.project_id, coalesce(p.name, 'Unattributed'), e.occurred_at,
                            CASE WHEN e.tier = 1 THEN CAST(coalesce(
                                (SELECT v.content FROM entry_versions v WHERE v.entry_id = e.id ORDER BY v.id DESC LIMIT 1),
                                e.content
                            ) AS BLOB) ELSE NULL END
                     FROM entries e LEFT JOIN projects p ON p.id = e.project_id WHERE e.tombstoned = 0",
                )?;
                let mut rows = query.query([])?;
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
                    if (0..30).contains(&offset) {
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
