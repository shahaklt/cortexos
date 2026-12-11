//! Task-scoped retrieval over CortexOS entries and their existing tags.

use crate::Record;
use crate::brief::{best_line, search_words};
use rusqlite::{Result, TransactionBehavior, params};
use std::collections::HashSet;
use std::path::Path;

impl Record {
    /// Store additive tags from a local tagger using the normal entry-tag store.
    pub fn tag_cortex_memory(&self, entry: i64, tags: &[&str]) -> Result<()> {
        if tags.len() > 32
            || tags.iter().any(|tag| {
                tag.len() > 96
                    || tag.trim().is_empty()
                    || tag.chars().any(char::is_control)
                    || crate::secret_screen::mask(tag) != *tag
            })
        {
            return Err(rusqlite::Error::InvalidParameterName("memory tags".into()));
        }
        let mut writer = self.writer.lock().unwrap();
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.query_row(
            "SELECT id FROM entries WHERE id = ?1 AND tombstoned = 0",
            [entry],
            |_| Ok(()),
        )?;
        for tag in tags {
            let tag = tag.trim().to_lowercase();
            tx.execute("INSERT OR IGNORE INTO tags(name) VALUES (?1)", [&tag])?;
            tx.execute(
                "INSERT OR IGNORE INTO entry_tags(entry_id, tag_id)
                 SELECT ?1, id FROM tags WHERE name = ?2",
                params![entry, tag],
            )?;
        }
        tx.commit()
    }

    // Existing text is already indexed by entry_search. Backfill only the new metadata index.
    fn index_cortex_memory(&self) -> Result<()> {
        let mut writer = self.writer.lock().unwrap();
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let after: i64 = tx.query_row(
            "SELECT coalesce((SELECT CAST(value AS INTEGER) FROM settings
                              WHERE key = 'cortex_memory.indexed'), 0)",
            [],
            |row| row.get(0),
        )?;
        let end: Option<i64> = tx.query_row(
            "SELECT max(id) FROM (SELECT id FROM entries WHERE id > ?1 ORDER BY id LIMIT 256)",
            [after],
            |row| row.get(0),
        )?;
        if let Some(end) = end {
            tx.execute(
                "INSERT INTO cortex_memory_metadata(rowid, labels)
                 SELECT id, substr(source, 1, 128) || ' ' || substr(kind, 1, 128) || ' ' || substr(source_ref, 1, 256)
                 FROM entries WHERE id > ?1 AND id <= ?2 AND tombstoned = 0
                   AND id NOT IN (SELECT rowid FROM cortex_memory_metadata WHERE rowid > ?1 AND rowid <= ?2)",
                [after, end],
            )?;
            tx.execute(
                "INSERT INTO settings(key, value) VALUES ('cortex_memory.indexed', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [end.to_string()],
            )?;
        }
        tx.commit()
    }

    pub(crate) fn cortex_memory(&self, task: &str, cwd: &Path, budget: usize) -> Result<String> {
        // A byte per token is a conservative bound across provider tokenizers.
        let bytes = budget;
        let header = "# Shared memory (cortexOS)\n";
        if bytes <= header.len() {
            return Ok(String::new());
        }
        let words = search_words(task);
        let query = words
            .iter()
            .map(|word| format!("\"{word}\""))
            .collect::<Vec<_>>()
            .join(" OR ");
        let query = if query.is_empty() { "\"\"" } else { &query };
        let terms = serde_json::to_string(&words).expect("strings serialize");
        let project = cwd
            .to_str()
            .map(|path| self.resolve_project(path))
            .transpose()?
            .flatten();
        self.index_cortex_memory()?;
        if let Ok(Some(tagger)) = crate::tag_runs::memory_tagger() {
            // Up to 8 older entries per read tag the backlog; a failing tagger only delays them.
            let _ = self.tag_memory_backfill(&tagger, 8);
        }
        self.read(|db| {
            let mut statement = db.prepare_cached(
                "WITH terms AS (SELECT value FROM json_each(?2)),
                 matches AS (
                    SELECT rowid AS id, 3 - rank AS score FROM entry_search WHERE entry_search MATCH ?1
                    UNION ALL
                    SELECT rowid, 1 FROM cortex_memory_metadata WHERE cortex_memory_metadata MATCH ?1
                    UNION ALL
                    SELECT et.entry_id, 5 FROM entry_tags et JOIN tags t ON t.id = et.tag_id
                    WHERE lower(t.name) IN terms
                    UNION ALL
                    SELECT entry_id, 5 FROM derived WHERE kind = 'tag' AND accepted = 1
                        AND lower(value) IN terms
                    UNION ALL
                    SELECT id, 1 FROM (
                        SELECT e.id FROM entries e LEFT JOIN entry_roots r ON r.entry_id = e.id
                        WHERE e.source = 'agent' AND e.kind = 'agent-handoff' AND e.tombstoned = 0
                            AND (e.project_id = ?3 OR (e.project_id IS NULL AND r.root = ?4))
                        ORDER BY e.occurred_at DESC, e.id DESC LIMIT 1
                    )
                 ),
                 ranked AS (
                    SELECT e.id, e.occurred_at, SUM(m.score) + CASE WHEN e.project_id = ?3 OR r.root = ?4 THEN 4 ELSE 0 END AS score
                    FROM matches m JOIN entries e ON e.id = m.id
                    LEFT JOIN entry_roots r ON r.entry_id = e.id
                    WHERE e.tombstoned = 0 AND (e.project_id = ?3 OR
                        (e.project_id IS NULL AND (r.root IS NULL OR r.root = ?4)))
                    GROUP BY e.id ORDER BY score DESC, e.occurred_at DESC, e.id DESC LIMIT 128
                 )
                 SELECT r.id, substr(s.content, 1, 16384) FROM ranked r JOIN entry_search s ON s.rowid = r.id
                 ORDER BY r.score DESC, r.occurred_at DESC, r.id DESC",
            )?;
            let mut rows = statement.query(params![query, terms, project, cwd.to_str()])?;
            let mut seen = HashSet::new();
            let mut out = String::from(header);
            while let Some(row) = rows.next()? {
                let id: i64 = row.get(0)?;
                let content: String = row.get(1)?;
                let snippet = best_line(&content, &words);
                let prefix = format!("- #{id} ");
                let left = bytes.saturating_sub(out.len() + prefix.len() + 1);
                if left < 16 {
                    break;
                }
                if snippet.is_empty() || !seen.insert(snippet.to_lowercase()) {
                    continue;
                }
                out.push_str(&prefix);
                out.push_str(&snippet[..snippet.floor_char_boundary(left.min(snippet.len()))]);
                out.push('\n');
            }
            if seen.is_empty() {
                out.clear();
            }
            Ok(out)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_memory_is_scoped_ranked_and_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("record.db");
        let record = Record::open(&path).unwrap();
        record.writer.lock().unwrap().execute_batch(
            "DROP TRIGGER cortex_memory_metadata_insert;
             INSERT INTO projects(id, name, root_paths, status)
             VALUES (1, 'local', '[\"/local\"]', 'active'), (2, 'other', '[\"/other\"]', 'active');
             WITH RECURSIVE numbers(id) AS (VALUES(1) UNION ALL SELECT id+1 FROM numbers WHERE id<1500)
             INSERT INTO entries(id, source, source_ref, kind, tier, project_id, occurred_at, content, content_hash)
             SELECT id, 'test', 'fixture', CASE WHEN id=2 THEN 'reindexable' ELSE 'note' END, 1,
                 CASE WHEN id=3 THEN 2 ELSE 1 END, id,
                 CAST(CASE id WHEN 2 THEN 'legacy metadata match'
                              WHEN 3 THEN 'scheduler foreign-private'
                              WHEN 4 THEN 'tagged local result'
                              WHEN 1499 THEN 'scheduler repeated 1500'
                              WHEN 1498 THEN 'legacykeyword outside backfill'
                              ELSE 'scheduler repeated ' || id END AS BLOB),
                 CAST(printf('%032d',id) AS BLOB) FROM numbers;",
        ).unwrap();
        drop(record);
        let record = Record::open(&path).unwrap();
        let find = |task, budget| {
            record
                .cortex_memory(task, Path::new("/local"), budget)
                .unwrap()
        };
        assert!(find("legacykeyword", 300).contains("legacykeyword"));
        assert_eq!(
            record.setting("cortex_memory.indexed").unwrap().as_deref(),
            Some("256")
        );
        assert!(find("reindexable", 300).contains("legacy metadata match"));
        record.tag_cortex_memory(4, &["scheduler"]).unwrap();
        let output = find("scheduler", 300);
        assert!(
            output
                .lines()
                .nth(1)
                .unwrap()
                .contains("tagged local result"),
            "{output}"
        );
        assert!(
            output.len() <= 300 && !output.contains("foreign-private"),
            "{output}"
        );
        let expanded = find("scheduler", 9000);
        assert!(!expanded.contains("foreign-private"));
        assert_eq!(expanded.matches("scheduler repeated 1500").count(), 1);
        assert!(find("scheduler", 0).is_empty());
        assert!(find("a", 300).is_empty());
        assert!(record.tag_cortex_memory(4, &["invalid\nlabel"]).is_err());
        record
            .log_agent_event(
                "cortex-cli",
                &crate::agent_memory::Event {
                    kind: "handoff",
                    summary: "Unregistered workspace handoff",
                    outcome: Some("success"),
                    files: vec![],
                    commands: vec![],
                    next_steps: None,
                    project_path: Some("/unregistered"),
                },
                1501,
            )
            .unwrap();
        assert!(
            record
                .cortex_memory("next", Path::new("/unregistered"), 300)
                .unwrap()
                .contains("Unregistered workspace handoff")
        );
        assert!(!find("unregistered", 300).contains("Unregistered workspace handoff"));
    }
}
