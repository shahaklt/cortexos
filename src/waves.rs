use crate::Record;
use rusqlite::{Result, params};
use serde_json::{Value, json};
use std::collections::BTreeMap;

impl Record {
    pub fn waves(&self, end_day: i64, days: u16) -> Result<Value> {
        if !(7..=365).contains(&days) || !(-719_000..=2_930_000).contains(&end_day) {
            return Err(rusqlite::Error::InvalidParameterName(
                "Invalid Waves time range".into(),
            ));
        }
        let start_day = end_day - i64::from(days) + 1;
        self.read(|db| {
            let mut query = db.prepare_cached(
                "SELECT t.id, t.name, (e.occurred_at - ((e.occurred_at % 86400 + 86400) % 86400))/86400, count(*)
                 FROM entries e JOIN effective_entry_tags et ON et.entry_id = e.id
                 JOIN tags t ON t.id = et.tag_id
                 WHERE e.tombstoned = 0 AND e.occurred_at >= ?1 AND e.occurred_at < ?2
                 GROUP BY t.id, 3 ORDER BY t.id, 3",
            )?;
            let mut series = BTreeMap::new();
            let mut rows = query.query(params![start_day * 86400, (end_day + 1) * 86400])?;
            while let Some(row) = rows.next()? {
                let id = row.get::<_, i64>(0)?;
                let name = row.get::<_, String>(1)?;
                let day = row.get::<_, i64>(2)?;
                let count = row.get::<_, u64>(3)?;
                let (_, values) = series.entry(id).or_insert_with(|| (name, vec![0; days as usize]));
                values[(day - start_day) as usize] = count;
            }
            Ok(json!({
                "start_day": start_day, "end_day": end_day,
                "series": series.into_iter().map(|(id, (name, counts))|
                    json!({"id": id, "name": name, "counts": counts})).collect::<Vec<_>>()
            }))
        })
    }
}
