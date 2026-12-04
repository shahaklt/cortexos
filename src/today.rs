use crate::Record;
use rusqlite::{Result, params};
use serde_json::{Value, json};

impl Record {
    pub fn day_summary(&self, start: i64, end: i64) -> Result<Value> {
        self.read(|db| {
            let mut query = db.prepare_cached(
                "WITH events(id, kind, at) AS (
                    SELECT e.id, 'digest', e.occurred_at FROM entries e
                    WHERE e.source = 'day-digest' AND e.occurred_at >= ?1 AND e.occurred_at < ?2
                    UNION ALL
                    SELECT e.id, 'failure', e.occurred_at FROM entries e
                    JOIN shell_commands s ON s.entry_id = e.id
                    WHERE s.exit_code <> 0 AND e.occurred_at >= ?1 AND e.occurred_at < ?2
                    UNION ALL
                    SELECT e.id, 'moment', e.ingested_at FROM entries e
                    JOIN moment_promotions m ON m.entry_id = e.id
                    WHERE e.ingested_at >= ?1 AND e.ingested_at < ?2
                    UNION ALL
                    SELECT e.id, 'promotion', ep.promoted_at FROM entry_promotions ep
                    JOIN entries e ON e.id = ep.entry_id
                    WHERE e.tier = 1 AND ep.promoted_at >= ?1 AND ep.promoted_at < ?2
                 )
                 SELECT e.id, events.kind, CAST(substr(coalesce(
                    (SELECT content FROM entry_versions WHERE entry_id = e.id ORDER BY id DESC LIMIT 1),
                    e.content), 1, 200) AS BLOB), s.exit_code, coalesce(p.name, 'Unattributed')
                 FROM events JOIN entries e ON e.id = events.id
                 LEFT JOIN shell_commands s ON s.entry_id = e.id
                 LEFT JOIN projects p ON p.id = e.project_id
                 WHERE e.tombstoned = 0
                 ORDER BY events.at DESC, e.id DESC, events.kind",
            )?;
            let mut rows = query.query(params![start, end])?;
            let mut items = Vec::new();
            while let Some(row) = rows.next()? {
                let kind: String = row.get(1)?;
                let body: Vec<u8> = row.get(2)?;
                items.push(json!({
                    "id": row.get::<_, i64>(0)?,
                    "kind": kind,
                    "label": if kind == "digest" { row.get::<_, String>(4)? }
                        else { String::from_utf8_lossy(&body).lines().next().unwrap_or_default().to_owned() },
                    "exit_code": row.get::<_, Option<i64>>(3)?
                }));
            }
            Ok(json!({"items": items}))
        })
    }
}
