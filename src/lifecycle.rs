use crate::Record;
use rusqlite::{OptionalExtension, Result, TransactionBehavior, params};
use sha2::{Digest, Sha256};

const DAY: i64 = 86_400;
const ACTIVITY_DAYS: u16 = 730;
const AMBIENT_DAYS: u16 = 90;

#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RetentionCounts {
    pub activity: u64,
    pub moments: u64,
    pub screenshots: u64,
}

impl Record {
    /// Promote in place to preserve links, metadata, and original content.
    pub fn promote_entry(&self, id: i64) -> Result<bool> {
        let writer = self.writer.lock().unwrap();
        Ok(writer.execute(
            "UPDATE entries SET tier = 1 WHERE id = ?1 AND tier = 2 AND tombstoned = 0",
            [id],
        )? != 0)
    }

    pub fn promote_rung(&self, start: i64, project: Option<i64>) -> Result<Vec<i64>> {
        let end = start.checked_add(60).ok_or(rusqlite::Error::InvalidQuery)?;
        let writer = self.writer.lock().unwrap();
        let mut statement = writer.prepare_cached(
            "UPDATE entries SET tier = 1 WHERE tier = 2 AND tombstoned = 0
             AND project_id IS ?1 AND occurred_at >= ?2 AND occurred_at < ?3 RETURNING id",
        )?;
        statement.query_map(params![project, start, end], |row| row.get(0))?.collect()
    }

    pub fn promote_moment(&self, timestamp: i64) -> Result<Option<i64>> {
        let Some(start) = timestamp.div_euclid(300).checked_mul(300) else {
            return Ok(None);
        };
        let mut writer = self.writer.lock().unwrap();
        let tx = writer.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let existing = tx
            .query_row(
                "SELECT entry_id FROM moment_promotions WHERE moment_start = ?1",
                [start],
                |row| row.get(0),
            )
            .optional()?;
        if existing.is_some() {
            return Ok(existing);
        }
        let moment = tx
            .query_row(
                "SELECT json_object('start', start, 'end', end, 'app', dominant_app,
                'title', dominant_title, 'titles', json(titles_json), 'keystrokes', keystrokes,
                'idle_seconds', idle_seconds, 'had_clipboard_change', clipboard_digest IS NOT NULL,
                'screenshot_ids', json(screenshot_ids)), project_id
             FROM moments WHERE start = ?1",
                [start],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?)),
            )
            .optional()?;
        let Some((content, project)) = moment else {
            return Ok(None);
        };
        let hash = Sha256::digest(content.as_bytes());
        let entry: i64 = tx.query_row(
            "INSERT INTO entries(source, source_ref, kind, tier, project_id, occurred_at, content, content_hash)
             VALUES ('ambient', ?1, 'moment', 1, ?2, ?3, ?4, ?5)
             ON CONFLICT(content_hash) DO UPDATE SET tier = 1 RETURNING id",
            params![start.to_string(), project, start, content.as_bytes(), hash.as_slice()],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO moment_promotions VALUES (?1, ?2)",
            params![start, entry],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO entry_screenshots
             SELECT ?1, screenshots.id FROM moments, json_each(moments.screenshot_ids)
             JOIN screenshots ON screenshots.id = json_each.value WHERE moments.start = ?2",
            params![entry, start],
        )?;
        tx.commit()?;
        Ok(Some(entry))
    }

    pub fn retention_preview(
        &self,
        now: i64,
        activity_days: u16,
        ambient_days: u16,
    ) -> Result<RetentionCounts> {
        self.read(|connection| preview(connection, now, activity_days, ambient_days))
    }

    pub fn discard_capture_window(&self, now: i64, minutes: u16) -> Result<RetentionCounts> {
        if !(1..=1440).contains(&minutes) {
            return Err(rusqlite::Error::InvalidParameterName(
                "Panic window must be 1–1440 minutes".into(),
            ));
        }
        let cutoff = now.saturating_sub(i64::from(minutes) * 60);
        let mut writer = self.writer.lock().unwrap();
        let tx = writer.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR IGNORE INTO capture_discard_windows VALUES (?1, ?2)",
            params![cutoff, now],
        )?;
        tx.execute(
            "INSERT INTO settings VALUES ('capture.paused', '1')
             ON CONFLICT(key) DO UPDATE SET value = '1'",
            [],
        )?;
        let captured = "occurred_at BETWEEN ?1 AND ?2 AND source IN (
            'shell-history', 'shell-live', 'terminal-session', 'file-events', 'git', 'browser-history', 'ambient', 'grab'
        )";
        tx.execute("DELETE FROM screen_grabs WHERE at BETWEEN ?1 AND ?2", params![cutoff, now])?;
        delete_entry_dependencies(&tx, captured, &[&cutoff, &now])?;
        let counts = RetentionCounts {
            activity: tx.execute(&format!("DELETE FROM entries WHERE {captured}"), params![cutoff, now])? as u64,
            moments: tx.execute("DELETE FROM moments WHERE start <= ?2 AND end > ?1", params![cutoff, now])? as u64
                + tx.execute("DELETE FROM device_moments WHERE start <= ?2 AND start + 300 > ?1", params![cutoff, now])? as u64,
            screenshots: tx.execute(
                "DELETE FROM screenshots WHERE occurred_at BETWEEN ?1 AND ?2
                 AND NOT EXISTS (SELECT 1 FROM entry_screenshots WHERE screenshot_id = screenshots.id)",
                params![cutoff, now],
            )? as u64,
        };
        tx.commit()?;
        Ok(counts)
    }

    pub fn expire(
        &self,
        now: i64,
        activity_days: u16,
        ambient_days: u16,
    ) -> Result<RetentionCounts> {
        let mut writer = self.writer.lock().unwrap();
        let transaction = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let counts = expire_in_transaction(&transaction, now, activity_days, ambient_days)?;
        transaction.commit()?;
        Ok(counts)
    }
}

fn expire_in_transaction(
    transaction: &rusqlite::Transaction<'_>,
    now: i64,
    activity_days: u16,
    ambient_days: u16,
) -> Result<RetentionCounts> {
    let (activity, ambient) = cutoffs(now, activity_days, ambient_days);
    // Grabbed screen text lives as long as other activity.
    transaction.execute("DELETE FROM screen_grabs WHERE at < ?1", [activity])?;
    delete_entry_dependencies(transaction, EXPIRED_ACTIVITY, &[&activity])?;
    Ok(RetentionCounts {
        activity: delete(transaction, "entries", EXPIRED_ACTIVITY, activity)?,
        moments: delete(transaction, "moments", EXPIRED_MOMENTS, ambient)?
            + transaction.execute("DELETE FROM device_moments WHERE start + 300 <= ?1", [ambient])? as u64,
        screenshots: delete(transaction, "screenshots", EXPIRED_SCREENSHOTS, ambient)?,
    })
}

fn delete_entry_dependencies(
    transaction: &rusqlite::Transaction<'_>,
    predicate: &str,
    arguments: &[&dyn rusqlite::ToSql],
) -> Result<()> {
    let expired_ids = format!("SELECT id FROM entries WHERE {predicate}");
    transaction.execute(
        &format!(
            "DELETE FROM links WHERE from_entry IN ({expired_ids}) OR to_entry IN ({expired_ids})"
        ),
        arguments,
    )?;
    for table in [
        "entry_versions",
        "derived",
        "entry_folders",
        "entry_tags",
        "entry_screenshots",
        "moment_promotions",
    ] {
        transaction.execute(
            &format!("DELETE FROM {table} WHERE entry_id IN ({expired_ids})"),
            arguments,
        )?;
    }
    Ok(())
}

const EXPIRED_ACTIVITY: &str = "tier = 2 AND occurred_at < ?1";
const EXPIRED_MOMENTS: &str = "end <= ?1";
const EXPIRED_SCREENSHOTS: &str = "occurred_at < ?1 AND NOT EXISTS (
    SELECT 1 FROM moments, json_each(moments.screenshot_ids)
    WHERE moments.end > ?1 AND json_each.value = screenshots.id
) AND NOT EXISTS (
    SELECT 1 FROM entry_screenshots WHERE screenshot_id = screenshots.id
)";

fn cutoffs(now: i64, activity_days: u16, ambient_days: u16) -> (i64, i64) {
    (
        now.saturating_sub(i64::from(activity_days.min(ACTIVITY_DAYS)) * DAY),
        now.saturating_sub(i64::from(ambient_days.min(AMBIENT_DAYS)) * DAY),
    )
}

fn preview(
    db: &rusqlite::Connection,
    now: i64,
    activity_days: u16,
    ambient_days: u16,
) -> Result<RetentionCounts> {
    let (activity, ambient) = cutoffs(now, activity_days, ambient_days);
    Ok(RetentionCounts {
        activity: count(db, "entries", EXPIRED_ACTIVITY, activity)?,
        moments: count(db, "moments", EXPIRED_MOMENTS, ambient)?,
        screenshots: count(db, "screenshots", EXPIRED_SCREENSHOTS, ambient)?,
    })
}

fn count(db: &rusqlite::Connection, table: &str, predicate: &str, cutoff: i64) -> Result<u64> {
    db.query_row(
        &format!("SELECT count(*) FROM {table} WHERE {predicate}"),
        [cutoff],
        |row| row.get(0),
    )
}

fn delete(db: &rusqlite::Connection, table: &str, predicate: &str, cutoff: i64) -> Result<u64> {
    Ok(db.execute(&format!("DELETE FROM {table} WHERE {predicate}"), [cutoff])? as u64)
}

impl Record {
    /// Freeze one evidence-backed digest per project and day. The caller supplies local-day bounds.
    pub fn day_digests(&self, start: i64, end: i64) -> Result<Vec<i64>> {
        validate_digest_window(start, end)?;
        let mut writer = self.writer.lock().unwrap();
        let transaction = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ids = write_day_digests(&transaction, start, end)?;
        transaction.commit()?;
        Ok(ids)
    }
}

fn validate_digest_window(start: i64, end: i64) -> Result<()> {
    if end.checked_sub(start).is_some_and(|duration| (1..=93_600).contains(&duration)) {
        return Ok(());
    }
    Err(rusqlite::Error::InvalidParameterName("Invalid digest day bounds".into()))
}

fn write_day_digests(
    transaction: &rusqlite::Transaction<'_>,
    start: i64,
    end: i64,
) -> Result<Vec<i64>> {
    use std::collections::BTreeMap;
    use std::fmt::Write;

    let mut digests: BTreeMap<Option<i64>, String> = BTreeMap::new();
    {
        let mut statement = transaction.prepare_cached(
            "SELECT entries.id, entries.project_id, entries.kind, entries.content, shell_commands.exit_code
             FROM entries LEFT JOIN shell_commands ON entries.id = shell_commands.entry_id
             WHERE occurred_at >= ?1 AND occurred_at < ?2 AND tombstoned = 0
               AND tier = 2 ORDER BY occurred_at, entries.id",
        )?;
        let mut rows = statement.query(params![start, end])?;
        while let Some(row) = rows.next()? {
            let id = row.get::<_, i64>(0)?;
            let project = row.get::<_, Option<i64>>(1)?;
            let kind = row.get::<_, String>(2)?;
            let bytes = row.get::<_, Vec<u8>>(3)?;
            let exit = row.get::<_, Option<i32>>(4)?;
            let digest = digests.entry(project).or_insert_with(|| {
                format!("# Day digest\n\nWindow {start}–{end} UTC Unix seconds\n\n")
            });
            let text = String::from_utf8_lossy(&bytes);
            let caption: String = text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(240)
                .collect();
            let label = match (kind.as_str(), exit) {
                (_, Some(code)) if code != 0 => format!("Failed (exit {code})"),
                ("visit" | "read" | "search", _) => "Read or searched".to_string(),
                ("commit", _) => "Committed".to_string(),
                _ => "Attempted".to_string(),
            };
            writeln!(digest, "- [entry:{id}] {label} · {caption}")
                .expect("formatting a string");
        }
    }
    let mut ids = Vec::with_capacity(digests.len());
    for (project, digest) in digests {
        let source_ref = format!(
            "{start}:{}",
            project.map_or_else(|| "unattributed".into(), |id| id.to_string())
        );
        let mut hash = Sha256::new();
        hash.update(b"day-digest\0");
        hash.update(source_ref.as_bytes());
        let digest_hash = hash.finalize();
        let id = transaction.query_row(
            "INSERT INTO entries (source, source_ref, kind, tier, project_id, occurred_at, content, content_hash)
             VALUES ('day-digest', ?1, 'digest', 1, ?2, ?3, ?4, ?5)
             ON CONFLICT(source_ref) WHERE source = 'day-digest' DO NOTHING
             RETURNING id",
            params![source_ref, project, start, digest.as_bytes(), digest_hash.as_slice()],
            |row| row.get(0),
        ).optional()?;
        ids.push(match id {
            Some(id) => id,
            None => transaction.query_row(
                "SELECT id FROM entries WHERE source = 'day-digest' AND source_ref = ?1",
                [source_ref],
                |row| row.get(0),
            )?,
        });
    }
    Ok(ids)
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct MaintenanceReport {
    pub digest_ids: Vec<i64>,
    pub expired: RetentionCounts,
}

impl Record {
    pub fn daily_maintenance(
        &self,
        yesterday_start: i64,
        today_start: i64,
        now: i64,
    ) -> Result<MaintenanceReport> {
        if now < today_start {
            return Err(rusqlite::Error::InvalidParameterName(
                "Maintenance time precedes the digest window".into(),
            ));
        }
        validate_digest_window(yesterday_start, today_start)?;
        let mut writer = self.writer.lock().unwrap();
        let transaction = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let previous = transaction.query_row(
            "SELECT report FROM maintenance_runs WHERE day_start = ?1",
            [today_start],
            |row| row.get::<_, String>(0),
        ).optional()?;
        if let Some(previous) = previous {
            return serde_json::from_str(&previous).map_err(|error|
                rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
            );
        }
        let digest_ids = write_day_digests(&transaction, yesterday_start, today_start)?;
        let (activity_days, ambient_days) = retention_days(&transaction)?;
        let expired = expire_in_transaction(&transaction, now, activity_days, ambient_days)?;
        let report = MaintenanceReport { digest_ids, expired };
        let json = serde_json::to_string(&report)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        transaction.execute(
            "INSERT INTO maintenance_runs (day_start, completed_at, report) VALUES (?1, ?2, ?3)",
            params![today_start, now, json],
        )?;
        transaction.commit()?;
        Ok(report)
    }
}

fn retention_days(db: &rusqlite::Connection) -> Result<(u16, u16)> {
    fn days(db: &rusqlite::Connection, key: &str, maximum: u16) -> Result<u16> {
        let stored: Option<String> = db
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(stored
            .as_deref()
            .and_then(|value| value.parse::<u16>().ok())
            .filter(|days| (1..=maximum).contains(days))
            .unwrap_or(maximum))
    }
    Ok((
        days(db, "retention.activity_days", ACTIVITY_DAYS)?,
        days(db, "retention.ambient_days", AMBIENT_DAYS)?,
    ))
}

impl Record {
    pub fn retention_action(
        &self,
        args: serde_json::Value,
    ) -> crate::source::SourceResult<serde_json::Value> {
        use serde_json::json;
        let action = args["action"]
            .as_str()
            .ok_or("Expected a retention action")?;
        if action == "read" {
            let (activity, ambient, last_run) = self.read(|db| {
                let (activity, ambient) = retention_days(db)?;
                let report = db.query_row(
                    "SELECT json_object('completed_at', completed_at, 'expired', json_extract(report, '$.expired'))
                     FROM maintenance_runs ORDER BY completed_at DESC LIMIT 1",
                    [],
                    |row| row.get::<_, String>(0),
                ).optional()?;
                Ok((activity, ambient, report))
            })?;
            let last_run = last_run.as_deref().map(serde_json::from_str::<serde_json::Value>).transpose()?;
            return Ok(json!({"activity_days": activity, "ambient_days": ambient, "last_run": last_run}));
        }
        if !matches!(action, "preview" | "apply") {
            return Err("Expected read, preview or apply".into());
        }
        let days = |key: &str, maximum: u16| {
            args[key]
                .as_u64()
                .filter(|value| (1..=u64::from(maximum)).contains(value))
                .map(|value| value as u16)
                .ok_or_else(|| format!("{key} must be between 1 and {maximum}"))
        };
        let activity = days("activity_days", ACTIVITY_DAYS)?;
        let ambient = days("ambient_days", AMBIENT_DAYS)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as i64;
        let proposal = |db: &rusqlite::Connection| -> Result<serde_json::Value> {
            let (old_activity, old_ambient) = retention_days(db)?;
            let counts = preview(db, now, activity, ambient)?;
            Ok(json!({
                "activity_days": activity, "ambient_days": ambient,
                "previous_activity_days": old_activity, "previous_ambient_days": old_ambient,
                "would_expire": counts,
            }))
        };
        if action == "preview" {
            return Ok(self.read(proposal)?);
        }
        if args["user_authorized"] != true {
            return Err("Expected explicit user authorization to save retention".into());
        }
        let mut writer = self.writer.lock().unwrap();
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = proposal(&tx)?;
        if args["preview"] != current {
            return Err(
                "Retention preview is missing or stale. Refresh the preview before saving.".into(),
            );
        }
        for (key, value) in [
            ("retention.activity_days", activity),
            ("retention.ambient_days", ambient),
        ] {
            tx.execute(
                "INSERT INTO settings(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(json!({"activity_days": activity, "ambient_days": ambient}))
    }
}
