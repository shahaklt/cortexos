use crate::Record;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Serialize;

#[derive(Serialize)]
pub struct ReviewItem {
    pub id: i64,
    pub entry_id: i64,
    pub run_id: i64,
    pub kind: String,
    pub value: String,
    pub model: String,
    pub confidence: f64,
    pub accepted: Option<bool>,
    pub evidence: String,
}

#[derive(Clone, Copy)]
pub enum ReviewDecision {
    Accept,
    Reject,
    Undo,
}

impl Record {
    pub fn review_items(
        &self,
        run: Option<i64>,
        decided: bool,
        offset: u32,
        limit: u32,
    ) -> rusqlite::Result<Vec<ReviewItem>> {
        self.read(|db| {
            let mut query = db.prepare_cached(
                "SELECT d.id, e.id, d.run_id, d.kind, d.value, d.model, d.confidence, d.accepted,
                        CAST(substr(coalesce(v.content, e.content), 1, 480) AS BLOB)
                 FROM derived d JOIN entries e ON e.id = d.entry_id
                 LEFT JOIN tag_run_entries t ON t.run_id = d.run_id AND t.entry_id = e.id
                 LEFT JOIN entry_versions v ON v.id = t.version_id
                 WHERE e.tombstoned = 0 AND (?1 IS NULL OR d.run_id = ?1)
                   AND (d.accepted IS NOT NULL) = ?2
                 ORDER BY d.created_at DESC, d.id DESC LIMIT ?3 OFFSET ?4",
            )?;
            query
                .query_map(params![run, decided, limit, offset], |row| {
                    let mut evidence: Vec<u8> = row.get(8)?;
                    if let Err(error) = std::str::from_utf8(&evidence) {
                        if error.error_len().is_none() {
                            evidence.truncate(error.valid_up_to());
                        }
                    }
                    Ok(ReviewItem {
                        id: row.get(0)?,
                        entry_id: row.get(1)?,
                        run_id: row.get(2)?,
                        kind: row.get(3)?,
                        value: row.get(4)?,
                        model: row.get(5)?,
                        confidence: row.get(6)?,
                        accepted: row.get(7)?,
                        evidence: String::from_utf8_lossy(&evidence).into_owned(),
                    })
                })?
                .collect()
        })
    }

    pub fn review_decide(&self, ids: &[i64], decision: ReviewDecision) -> rusqlite::Result<usize> {
        let mut connection = self.writer.lock().unwrap();
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut changed = 0;
        for id in ids {
            let (kind, value, accepted): (String, String, Option<bool>) = tx.query_row(
                "SELECT d.kind, d.value, d.accepted FROM derived d
                 JOIN entries e ON e.id = d.entry_id WHERE d.id = ?1 AND e.tombstoned = 0",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            let next = match (accepted, decision) {
                (None, ReviewDecision::Accept) => Some(true),
                (None, ReviewDecision::Reject) => Some(false),
                (Some(_), ReviewDecision::Undo) => None,
                _ => continue,
            };
            if kind == "folder-proposal" {
                if next == Some(true) {
                    accept_folder(&tx, *id, &value)?;
                } else if accepted == Some(true) {
                    undo_folder(&tx, *id, &value)?;
                }
            }
            if kind == "tag" && next == Some(true) {
                tx.execute(
                    "INSERT INTO tags(name) VALUES (?1) ON CONFLICT(name) DO NOTHING",
                    [&value],
                )?;
            }
            changed += tx.execute(
                "UPDATE derived SET accepted = ?2 WHERE id = ?1",
                params![id, next],
            )?;
        }
        tx.commit()?;
        Ok(changed)
    }
}

fn accept_folder(tx: &Transaction<'_>, id: i64, value: &str) -> rusqlite::Result<()> {
    #[derive(serde::Deserialize)]
    struct Proposal {
        name: String,
        parent_id: Option<i64>,
    }
    let proposal: Proposal = serde_json::from_str(value)
        .map_err(|_| rusqlite::Error::InvalidParameterName("Malformed folder proposal".into()))?;
    let existing: Option<i64> = tx
        .query_row(
            "SELECT id FROM folders WHERE name = ?1 AND parent_id IS ?2 ORDER BY id LIMIT 1",
            params![proposal.name, proposal.parent_id],
            |row| row.get(0),
        )
        .optional()?;
    if existing.is_none() {
        let folder: i64 = tx.query_row(
            "INSERT INTO folders(name, parent_id) VALUES (?1, ?2) RETURNING id",
            params![proposal.name, proposal.parent_id],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO review_folder_effects VALUES (?1, ?2)",
            params![id, folder],
        )?;
    }
    Ok(())
}

fn undo_folder(tx: &Transaction<'_>, id: i64, proposal: &str) -> rusqlite::Result<()> {
    let linked: Option<i64> = tx
        .query_row(
            "SELECT folder_id FROM review_folder_effects WHERE derived_id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(folder) = linked {
        let shared: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM derived WHERE id <> ?1 AND kind = 'folder-proposal'
                AND value = ?2 AND accepted = 1)",
            params![id, proposal],
            |row| row.get(0),
        )?;
        if shared {
            return Err(rusqlite::Error::InvalidParameterName(
                "Another accepted proposal uses this folder. Undo that decision first.".into(),
            ));
        }
        let count = tx.execute(
            "DELETE FROM folders WHERE id = ?1
               AND NOT EXISTS (SELECT 1 FROM entry_folders WHERE folder_id = ?1)
               AND NOT EXISTS (SELECT 1 FROM folders WHERE parent_id = ?1)",
            [folder],
        )?;
        if count == 0 {
            return Err(rusqlite::Error::InvalidParameterName(
                "The folder contains entries or subfolders. Move them before undoing approval."
                    .into(),
            ));
        }
    }
    Ok(())
}
