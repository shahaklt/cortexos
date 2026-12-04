use crate::Record;
use rusqlite::{TransactionBehavior, params};
use serde_json::json;
use sha2::{Digest, Sha256};

impl Record {
    pub fn write_user_note(&self, content: &str, source: &str) -> rusqlite::Result<i64> {
        let writer = self.writer.lock().unwrap();
        writer.query_row(
            "INSERT INTO entries(source, source_ref, kind, tier, occurred_at, content, content_hash)
             VALUES (?1, '', 'note', 1, unixepoch(), ?2, ?3)
             ON CONFLICT(content_hash) DO UPDATE SET occurred_at = excluded.occurred_at
             WHERE entries.tier = 1 AND entries.kind = 'note' AND entries.tombstoned = 0
             RETURNING id",
            params![source, content.as_bytes(), Sha256::digest(content.as_bytes()).as_slice()],
            |row| row.get(0),
        )
    }

    pub fn propose_folder(
        &self,
        entry_id: i64,
        name: &str,
        parent_id: Option<i64>,
    ) -> rusqlite::Result<i64> {
        let mut writer = self.writer.lock().unwrap();
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.query_row(
            "SELECT id FROM entries WHERE id = ?1 AND tombstoned = 0",
            [entry_id],
            |_| Ok(()),
        )?;
        if let Some(parent_id) = parent_id {
            tx.query_row("SELECT id FROM folders WHERE id = ?1", [parent_id], |_| {
                Ok(())
            })?;
        }
        let value = json!({"name": name, "parent_id": parent_id}).to_string();
        use rusqlite::OptionalExtension;
        let existing = tx
            .query_row(
                "SELECT id FROM derived WHERE entry_id = ?1 AND kind = 'folder-proposal'
             AND value = ?2 AND accepted IS NULL LIMIT 1",
                params![entry_id, value],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(id) = existing {
            return Ok(id);
        }
        let schema: i64 = tx.query_row(
            "INSERT INTO schemas(definition) VALUES ('{\"kind\":\"folder-proposal\",\"version\":1}')
             RETURNING id",
            [],
            |row| row.get(0),
        )?;
        let run: i64 = tx.query_row(
            "INSERT INTO runs(schema_id, model) VALUES (?1, 'mcp-client') RETURNING id",
            [schema],
            |row| row.get(0),
        )?;
        let id = tx.query_row(
            "INSERT INTO derived(entry_id, kind, value, model, schema_id, run_id, confidence)
             VALUES (?1, 'folder-proposal', ?2, 'mcp-client', ?3, ?4, 0) RETURNING id",
            params![entry_id, value, schema, run],
            |row| row.get(0),
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn file_entries(&self, folder: i64, entries: &[i64]) -> rusqlite::Result<usize> {
        let mut writer = self.writer.lock().unwrap();
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.query_row("SELECT id FROM folders WHERE id = ?1", [folder], |_| Ok(()))?;
        let mut filed = 0;
        for id in entries {
            tx.query_row(
                "SELECT id FROM entries WHERE id = ?1 AND tier = 1 AND tombstoned = 0",
                [id],
                |_| Ok(()),
            )?;
            filed += tx.execute(
                "INSERT INTO entry_folders(entry_id, folder_id) VALUES (?1, ?2)
                 ON CONFLICT(entry_id, folder_id) DO NOTHING",
                params![id, folder],
            )?;
        }
        tx.commit()?;
        Ok(filed)
    }
}
