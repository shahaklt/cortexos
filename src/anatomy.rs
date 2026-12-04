use crate::Record;
use rusqlite::{OptionalExtension, Result};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct BrainPoint {
    pub id: i64,
    pub folder_id: Option<i64>,
    pub occurred_at: i64,
    pub words: usize,
    pub links: u64,
    pub review_pending: bool,
}

#[derive(Debug, Serialize)]
pub struct CanvasEntry {
    pub id: i64,
    pub kind: String,
    pub source: String,
    pub occurred_at: i64,
    pub content: String,
}

impl Record {
    pub fn brain_points(&self) -> Result<Vec<BrainPoint>> {
        self.read(|db| {
            let mut query = db.prepare_cached(
                "WITH visible AS (
                    SELECT id, occurred_at, content FROM entries WHERE tier = 1 AND tombstoned = 0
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
                        pending.entry_id IS NOT NULL
                 FROM visible
                 LEFT JOIN folders_by_entry ON folders_by_entry.entry_id = visible.id
                 LEFT JOIN degrees ON degrees.id = visible.id
                 LEFT JOIN latest ON latest.entry_id = visible.id
                 LEFT JOIN entry_versions ON entry_versions.id = latest.version_id
                 LEFT JOIN pending ON pending.entry_id = visible.id
                 ORDER BY visible.occurred_at, visible.id",
            )?;
            query.query_map([], |row| {
                let content = row.get::<_, Vec<u8>>(3)?;
                Ok(BrainPoint {
                    id: row.get(0)?,
                    folder_id: row.get(1)?,
                    occurred_at: row.get(2)?,
                    words: String::from_utf8_lossy(&content).split_whitespace().count(),
                    links: row.get(4)?,
                    review_pending: row.get(5)?,
                })
            })?.collect()
        })
    }

    pub fn canvas_entry(&self, id: i64) -> Result<Option<CanvasEntry>> {
        self.read(|db| {
            db.query_row(
                "SELECT id, kind, source, occurred_at,
                    coalesce((SELECT content FROM entry_versions WHERE entry_id = entries.id ORDER BY id DESC LIMIT 1), content)
                 FROM entries WHERE id = ?1 AND tombstoned = 0",
                [id],
                |row| Ok(CanvasEntry {
                    id: row.get(0)?, kind: row.get(1)?, source: row.get(2)?, occurred_at: row.get(3)?,
                    content: String::from_utf8_lossy(&row.get::<_, Vec<u8>>(4)?).into_owned(),
                }),
            ).optional()
        })
    }
}
