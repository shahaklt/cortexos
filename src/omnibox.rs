use crate::{Record, source::SourceResult};
use rusqlite::params;
use serde_json::{Value, json};

impl Record {
    pub fn omnibox(&self, request: Value) -> SourceResult<Value> {
        if request["recent_notes"] == true {
            return self.read(|db| {
                let mut statement = db.prepare_cached(
                    "SELECT e.id, e.kind, e.source, CAST(substr(coalesce(
                        (SELECT content FROM entry_versions WHERE entry_id = e.id ORDER BY id DESC LIMIT 1),
                        e.content), 1, 240) AS BLOB)
                     FROM entries e WHERE e.kind = 'note' AND e.tier = 1 AND e.tombstoned = 0
                     ORDER BY e.occurred_at DESC, e.id DESC LIMIT 40",
                )?;
                let rows = statement.query_map([], |row| {
                    Ok(json!({
                        "id": row.get::<_, i64>(0)?, "kind": row.get::<_, String>(1)?,
                        "source": row.get::<_, String>(2)?, "type": "entry",
                        "label": String::from_utf8_lossy(&row.get::<_, Vec<u8>>(3)?)
                    }))
                })?.collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(json!({"results": rows}))
            }).map_err(Into::into);
        }
        if let Some(facet) = request.get("facet") {
            let id = facet["id"]
                .as_i64()
                .filter(|id| *id > 0)
                .ok_or("Expected a facet ID")?;
            let sql = match facet["kind"].as_str() {
                Some("folder") => "SELECT e.id FROM entries e JOIN entry_folders f ON f.entry_id = e.id
                    WHERE f.folder_id = ?1 AND e.tombstoned = 0 ORDER BY e.occurred_at DESC, e.id DESC LIMIT 5000",
                Some("tag") => "SELECT e.id FROM entries e JOIN effective_entry_tags t ON t.entry_id = e.id
                    WHERE t.tag_id = ?1 AND e.tombstoned = 0 ORDER BY e.occurred_at DESC, e.id DESC LIMIT 5000",
                _ => return Err("Expected a folder or tag facet".into()),
            };
            let ids = self.read(|db| {
                let mut query = db.prepare_cached(sql)?;
                query
                    .query_map([id], |row| row.get::<_, i64>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })?;
            return Ok(json!({"entry_ids": ids}));
        }
        let query = request["query"].as_str().map(str::trim).unwrap_or_default();
        if query.is_empty() || query.chars().count() > 256 {
            return Ok(json!({"results": [], "entry_ids": []}));
        }
        let expression = query
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|word| !word.is_empty())
            .take(16)
            .map(|word| format!("\"{word}\"*"))
            .collect::<Vec<_>>()
            .join(" ");
        let filtering = request["filter"] == true;
        let (rows, ids) = self.read(|db| {
            let mut rows = Vec::new();
            let mut ids = Vec::new();
            if !expression.is_empty() {
                let mut search = db.prepare_cached(
                    "SELECT e.id, e.kind, e.source, snippet(entry_search, 0, '', '', '…', 18)
                     FROM entry_search JOIN entries e ON e.id = entry_search.rowid
                     WHERE entry_search MATCH ?1 AND e.tombstoned = 0
                     ORDER BY rank, e.id LIMIT ?2",
                )?;
                ids = search.query_map(params![expression, if filtering { 5000 } else { 25 }], |row| {
                    let id = row.get::<_, i64>(0)?;
                    if rows.len() < 25 {
                        rows.push(json!({
                            "type": "entry", "id": id, "kind": row.get::<_, String>(1)?,
                            "source": row.get::<_, String>(2)?, "label": row.get::<_, String>(3)?
                        }));
                    }
                    Ok(id)
                })?.collect::<rusqlite::Result<Vec<_>>>()?;
            }
            if !filtering {
                let mut facets = db.prepare_cached(
                    "SELECT id, name, type FROM (
                        SELECT id, name, 'folder' AS type FROM folders
                        UNION ALL
                        SELECT id, name, 'tag' AS type FROM tags t WHERE EXISTS (
                            SELECT 1 FROM effective_entry_tags et JOIN entries e ON e.id = et.entry_id
                            WHERE et.tag_id = t.id AND e.tombstoned = 0)
                     ) WHERE instr(lower(name), lower(?1)) > 0 ORDER BY type, name COLLATE NOCASE, id LIMIT 12",
                )?;
                for facet in facets.query_map([query], |row| {
                    Ok(json!({"id": row.get::<_, i64>(0)?, "label": row.get::<_, String>(1)?,
                              "type": row.get::<_, String>(2)?}))
                })? {
                    rows.push(facet?);
                }
            }
            Ok((rows, ids))
        })?;
        Ok(json!({"results": rows, "entry_ids": ids}))
    }
}
