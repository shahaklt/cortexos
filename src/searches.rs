use crate::Record;
use rusqlite::{Result, params};
use serde_json::{Value, json};

impl Record {
    pub fn browser_searches(&self, before: i64, page: u32) -> Result<Value> {
        self.read(|db| {
            let mut searches = db.prepare_cached(
                "SELECT id, occurred_at, CAST(content AS TEXT) FROM entries
                 WHERE source = 'browser-history' AND kind = 'search' AND tombstoned = 0
                   AND occurred_at < ?1 ORDER BY occurred_at DESC, id DESC LIMIT 51 OFFSET ?2",
            )?;
            let mut clicks = db.prepare_cached(
                "SELECT DISTINCT e.id, CAST(e.content AS TEXT), e.occurred_at
                 FROM links l JOIN entries e ON e.id = l.to_entry
                 WHERE l.from_entry = ?1 AND l.source = 'browser-referral' AND e.tombstoned = 0
                 ORDER BY e.occurred_at, e.id LIMIT 25",
            )?;
            let mut rows = searches.query(params![before, i64::from(page) * 50])?;
            let mut results = Vec::new();
            while results.len() < 50 {
                let Some(row) = rows.next()? else { break };
                let id = row.get::<_, i64>(0)?;
                let content = row.get::<_, String>(2)?;
                let linked = clicks
                    .query_map([id], |row| {
                        let content = row.get::<_, String>(1)?;
                        Ok(json!({"id": row.get::<_, i64>(0)?, "label":
                        content.lines().find(|line| !line.trim().is_empty()).unwrap_or_default(),
                        "at": row.get::<_, i64>(2)?}))
                    })?
                    .collect::<Result<Vec<_>>>()?;
                results.push(json!({
                    "id": id, "at": row.get::<_, i64>(1)?,
                    "query": content.lines().next().unwrap_or_default(), "clicked": linked
                }));
            }
            Ok(json!({"searches": results, "has_more": rows.next()?.is_some()}))
        })
    }
}
