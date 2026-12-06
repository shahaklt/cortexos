use crate::Record;
use rusqlite::params;
use serde_json::{Value, json};

impl Record {
    pub fn projects_overview(&self, now: i64) -> rusqlite::Result<Value> {
        let first_day = now.div_euclid(86400) - 29;
        self.read(|db| {
            let tx = db.unchecked_transaction()?;
            let mut projects = tx.prepare_cached(
                "SELECT id, name, status, description, domains FROM projects ORDER BY name COLLATE NOCASE, id",
            )?;
            let mut activity = tx.prepare_cached(
                "SELECT (occurred_at - ?2) / 86400, count(*) FROM entries e
                 WHERE (e.project_id = ?1 OR e.id IN (SELECT entry_id FROM auto_tags WHERE project_id = ?1 AND state = 'applied')) AND occurred_at BETWEEN ?2 AND ?3 AND tombstoned = 0
                 GROUP BY 1",
            )?;
            let mut recent = tx.prepare_cached(
                "SELECT e.id, e.kind, e.occurred_at, CAST(substr(coalesce(
                    (SELECT content FROM entry_versions WHERE entry_id = e.id ORDER BY id DESC LIMIT 1),
                    e.content), 1, 240) AS BLOB)
                 FROM entries e WHERE (e.project_id = ?1 OR e.id IN (SELECT entry_id FROM auto_tags WHERE project_id = ?1 AND state = 'applied')) AND e.tombstoned = 0
                 ORDER BY e.occurred_at DESC, e.id DESC LIMIT 8",
            )?;
            let mut rows = projects.query([])?;
            let mut items = Vec::new();
            while let Some(row) = rows.next()? {
                let id: i64 = row.get(0)?;
                let raw_domains: String = row.get(4)?;
                let domains: Vec<String> = serde_json::from_str(&raw_domains).map_err(|err| {
                    rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(err))
                })?;
                let mut days = [0u64; 30];
                let mut buckets = activity.query(params![id, first_day * 86400, now])?;
                while let Some(bucket) = buckets.next()? {
                    days[bucket.get::<_, usize>(0)?] = bucket.get(1)?;
                }
                let entries = recent.query_map([id], |entry| {
                    let body = entry.get::<_, Vec<u8>>(3)?;
                    Ok(json!({
                        "id": entry.get::<_, i64>(0)?, "kind": entry.get::<_, String>(1)?,
                        "at": entry.get::<_, i64>(2)?,
                        "label": String::from_utf8_lossy(&body).lines().find(|line| !line.trim().is_empty()).unwrap_or_default()
                    }))
                })?.collect::<rusqlite::Result<Vec<_>>>()?;
                items.push(json!({
                    "id": id, "name": row.get::<_, String>(1)?, "status": row.get::<_, String>(2)?,
                    "description": row.get::<_, String>(3)?, "domains": domains,
                    "activity": days, "recent_entries": entries
                }));
            }
            Ok(json!({"projects": items, "first_day": first_day}))
        })
    }
}
