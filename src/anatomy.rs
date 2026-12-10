use crate::Record;
use rusqlite::{OptionalExtension, Result};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct BrainPoint {
    pub id: i64,
    pub folder_id: Option<i64>,
    pub folder_name: Option<String>,
    pub title: String,
    pub occurred_at: i64,
    pub words: usize,
    pub links: u64,
    pub review_pending: bool,
    /// Where the entry came from (import, claude-code, chatgpt, email...): an axis in the forms.
    pub source: String,
    /// What the entry is (document, conversation, note...): an axis in the forms.
    pub kind: String,
    /// When it entered the record, as opposed to when it happened.
    pub added_at: i64,
    pub project: Option<String>,
    /// Where it belongs in the brain: its folder, else its project, else its tagged topic.
    pub region: String,
}

#[derive(Debug, Serialize)]
pub struct CanvasEntry {
    pub id: i64,
    pub kind: String,
    pub source: String,
    pub occurred_at: i64,
    pub content: String,
    pub version: i64,
    pub editable: bool,
    pub tags: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct CanvasLink {
    pub from: i64,
    pub to: i64,
}

impl Record {
    pub fn brain_points(&self) -> Result<Vec<BrainPoint>> {
        self.read(|db| {
            let mut query = db.prepare_cached(
                "WITH visible AS (
                    SELECT id, occurred_at, content, source, kind, ingested_at, project_id FROM entries WHERE tier = 1 AND tombstoned = 0 AND source <> 'skills'
                 ), degrees AS (
                    SELECT id, count(*) AS n FROM (
                        SELECT from_entry AS id FROM links JOIN entries ON to_entry = entries.id WHERE tombstoned = 0
                        UNION ALL
                        SELECT to_entry AS id FROM links JOIN entries ON from_entry = entries.id
                        WHERE tombstoned = 0 AND from_entry <> to_entry
                    ) GROUP BY id
                 ), folders_by_entry AS (
                    SELECT entry_id, min(folder_id) AS folder_id FROM entry_folders GROUP BY entry_id
                 ), latest AS (
                    SELECT entry_id, max(id) AS version_id FROM entry_versions GROUP BY entry_id
                 ), pending AS (
                    SELECT DISTINCT entry_id FROM derived WHERE accepted IS NULL
                 )
                 SELECT visible.id, folders_by_entry.folder_id, visible.occurred_at,
                        coalesce(entry_versions.content, visible.content), coalesce(degrees.n, 0),
                        pending.entry_id IS NOT NULL, folders.name,
                        visible.source, visible.kind, visible.ingested_at, projects.name, node_tags.topic
                 FROM visible
                 LEFT JOIN projects ON projects.id = visible.project_id
                 LEFT JOIN node_tags ON node_tags.entry_id = visible.id
                 LEFT JOIN folders_by_entry ON folders_by_entry.entry_id = visible.id
                 LEFT JOIN folders ON folders.id = folders_by_entry.folder_id
                 LEFT JOIN degrees ON degrees.id = visible.id
                 LEFT JOIN latest ON latest.entry_id = visible.id
                 LEFT JOIN entry_versions ON entry_versions.id = latest.version_id
                 LEFT JOIN pending ON pending.entry_id = visible.id
                 ORDER BY visible.occurred_at, visible.id",
            )?;
            query.query_map([], |row| {
                let content = row.get::<_, Vec<u8>>(3)?;
                let text = String::from_utf8_lossy(&content);
                Ok(BrainPoint {
                    title: text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default().trim().chars().take(100).collect(),
                    id: row.get(0)?,
                    folder_id: row.get(1)?,
                    folder_name: row.get(6)?,
                    occurred_at: row.get(2)?,
                    words: text.split_whitespace().count(),
                    links: row.get(4)?,
                    review_pending: row.get(5)?,
                    source: row.get(7)?,
                    kind: row.get(8)?,
                    added_at: row.get(9)?,
                    project: row.get(10)?,
                    region: [row.get::<_, Option<String>>(6)?, row.get(10)?, row.get(11)?].into_iter().flatten().next().unwrap_or_else(|| row.get::<_, String>(7).unwrap_or_default()),
                })
            })?.collect()
        })
    }

    pub fn canvas_folders(&self) -> Result<Vec<serde_json::Value>> {
        self.read(|db| {
            let mut query = db.prepare_cached(
                "SELECT id, name, parent_id FROM folders ORDER BY name COLLATE NOCASE, id",
            )?;
            query
                .query_map([], |row| {
                    Ok(serde_json::json!({
                        "id": row.get::<_, i64>(0)?,
                        "name": row.get::<_, String>(1)?,
                        "parent_id": row.get::<_, Option<i64>>(2)?
                    }))
                })?
                .collect()
        })
    }

    pub fn canvas_links(&self) -> Result<Vec<CanvasLink>> {
        self.read(|db| {
            let mut statement = db.prepare_cached(
                "SELECT DISTINCT from_entry, to_entry FROM links
                 JOIN entries src ON src.id = from_entry
                 JOIN entries dst ON dst.id = to_entry
                 WHERE src.tier = 1 AND dst.tier = 1
                   AND src.tombstoned = 0 AND dst.tombstoned = 0 AND src.id <> dst.id
                 ORDER BY from_entry, to_entry",
            )?;
            statement
                .query_map([], |row| {
                    Ok(CanvasLink {
                        from: row.get(0)?,
                        to: row.get(1)?,
                    })
                })?
                .collect()
        })
    }

    pub fn canvas_entry(&self, id: i64) -> Result<Option<CanvasEntry>> {
        self.canvas_entry_with_limit(id, -1)
    }

    pub fn canvas_preview(&self, id: i64) -> Result<Option<CanvasEntry>> {
        self.canvas_entry_with_limit(id, 800)
    }

    fn canvas_entry_with_limit(&self, id: i64, limit: i64) -> Result<Option<CanvasEntry>> {
        self.read(|db| {
            let mut entry = db.query_row(
                "SELECT id, kind, source, occurred_at,
                    CASE WHEN ?2 < 0 THEN CAST(body AS BLOB)
                         ELSE substr(CAST(body AS BLOB), 1, ?2) END,
                    coalesce((SELECT max(id) FROM entry_versions WHERE entry_id = id_outer), 0), tier
                 FROM (SELECT entries.*, entries.id AS id_outer,
                    coalesce((SELECT content FROM entry_versions WHERE entry_id = entries.id
                        ORDER BY id DESC LIMIT 1), content) AS body
                    FROM entries WHERE id = ?1 AND tombstoned = 0)",
                rusqlite::params![id, limit],
                |row| {
                    let mut bytes: Vec<u8> = row.get(4)?;
                    if limit >= 0 && bytes.len() == limit as usize {
                        if let Err(error) = std::str::from_utf8(&bytes) {
                            if error.error_len().is_none() {
                                bytes.truncate(error.valid_up_to());
                            }
                        }
                    }
                    let kind: String = row.get(1)?;
                    let editable = limit < 0 && row.get::<_, u8>(6)? == 1
                        && matches!(kind.as_str(), "note" | "digest") && std::str::from_utf8(&bytes).is_ok();
                    Ok(CanvasEntry {
                        id: row.get(0)?,
                        kind,
                        source: row.get(2)?,
                        occurred_at: row.get(3)?,
                        content: String::from_utf8_lossy(&bytes).into_owned(),
                        version: row.get(5)?,
                        editable,
                        tags: Vec::new(),
                    })
                },
            )
            .optional()?;
            if let Some(entry) = &mut entry {
                if limit < 0 {
                    let mut tags = db.prepare_cached(
                        "SELECT t.name FROM effective_entry_tags e JOIN tags t ON t.id = e.tag_id
                         WHERE e.entry_id = ?1 ORDER BY t.name COLLATE NOCASE, t.name",
                    )?;
                    entry.tags = tags.query_map([id], |row| row.get(0))?.collect::<Result<_>>()?;
                }
            }
            Ok(entry)
        })
    }
}
