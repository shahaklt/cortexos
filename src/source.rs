use std::error::Error;

pub type SourceResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

pub struct Health {
    pub enabled: bool,
    pub captured: u64,
    pub last_capture: Option<i64>,
    pub detail: Option<String>,
}

pub trait Source: Send {
    fn probe(&self) -> SourceResult<bool>;
    fn enable(&mut self) -> SourceResult<()>;
    fn pause(&mut self) -> SourceResult<()>;
    fn backfill(&mut self, record: &crate::Record) -> SourceResult<u64>;
    fn live(&mut self, record: &crate::Record) -> SourceResult<u64>;
    fn health(&self) -> Health;
}

pub(crate) fn capture_paused(db: &rusqlite::Connection) -> rusqlite::Result<bool> {
    db.query_row(
        // Paused outright, or in private mode until a time that hasn't come yet.
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key = 'capture.paused' AND value = '1')
             OR EXISTS(SELECT 1 FROM settings WHERE key = 'capture.paused-until' AND CAST(value AS INTEGER) > unixepoch())",
        [],
        |row| row.get(0),
    )
}

const SOURCES: [&str; 18] = [
    "shell-history",
    "shell-live",
    "terminal-session",
    "file-events",
    "git",
    "browser-history",
    "ambient",
    "screenshots",
    "ai-chat",
    "ocr",
    "email",
    "calendar",
    "notifications",
    "voice-memo",
    "system-events",
    "import",
    "google-docs",
    "agent",
];

pub(crate) fn source_paused(db: &rusqlite::Connection, id: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key = 'capture.source.' || ?1 AND value = '1')",
        [id],
        |row| row.get(0),
    )
}

impl crate::Record {
    pub fn capture_paused(&self) -> rusqlite::Result<bool> {
        self.read(capture_paused)
    }

    pub fn source_paused(&self, id: &str) -> rusqlite::Result<bool> {
        self.read(|db| Ok(capture_paused(db)? || source_paused(db, id)?))
    }

    pub fn set_source_paused(&self, id: &str, paused: bool) -> rusqlite::Result<()> {
        if !SOURCES.contains(&id) {
            return Err(rusqlite::Error::InvalidParameterName(
                "Unknown capture source".into(),
            ));
        }
        self.writer.lock().unwrap().execute(
            "INSERT INTO settings(key, value) VALUES ('capture.source.' || ?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            rusqlite::params![id, if paused { "1" } else { "0" }],
        )?;
        Ok(())
    }

    pub fn set_capture_paused(&self, paused: bool) -> rusqlite::Result<()> {
        self.set_pause_state(PauseState { paused, until: 0, changed_at: unix_now() })
    }

    /// Private mode: no capture for `minutes`, then capture resumes by itself.
    pub fn pause_capture_for(&self, minutes: i64) -> rusqlite::Result<()> {
        let now = unix_now();
        self.set_pause_state(PauseState { paused: false, until: now + minutes.clamp(1, 24 * 60) * 60, changed_at: now })
    }

    /// The whole-capture pause, as linked devices exchange it.
    pub fn pause_state(&self) -> rusqlite::Result<PauseState> {
        self.read(|db| {
            let setting = |key: &str| -> rusqlite::Result<i64> {
                db.query_row("SELECT coalesce((SELECT CAST(value AS INTEGER) FROM settings WHERE key = ?1), 0)", [key], |row| row.get(0))
            };
            Ok(PauseState {
                paused: setting("capture.paused")? == 1,
                until: setting("capture.paused-until")?,
                changed_at: setting("capture.paused-changed-at")?,
            })
        })
    }

    /// Takes a linked device's pause if it changed more recently than ours. True if it was taken.
    pub fn adopt_pause_state(&self, theirs: &PauseState) -> rusqlite::Result<bool> {
        let ours = self.pause_state()?;
        // Never more than a day ahead, so a device with a wrong clock can't pause the others for good.
        if theirs.changed_at <= ours.changed_at || theirs.changed_at > unix_now() + 86_400 {
            return Ok(false);
        }
        self.set_pause_state(PauseState { until: theirs.until.min(unix_now() + 86_400), ..*theirs })?;
        Ok(true)
    }

    fn set_pause_state(&self, state: PauseState) -> rusqlite::Result<()> {
        let writer = self.writer.lock().unwrap();
        for (key, value) in [
            ("capture.paused", i64::from(state.paused)),
            ("capture.paused-until", state.until),
            ("capture.paused-changed-at", state.changed_at),
        ] {
            writer.execute(
                "INSERT INTO settings(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![key, value.to_string()],
            )?;
        }
        Ok(())
    }
}

#[derive(serde::Serialize)]
pub struct CaptureStatus {
    pub paused: bool,
    /// When private mode ends, if it is on.
    pub paused_until: Option<i64>,
    pub sources: Vec<CaptureCount>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PauseState {
    pub paused: bool,
    /// Private mode ends at this time (0 when off).
    pub until: i64,
    pub changed_at: i64,
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or_default()
}

#[derive(serde::Serialize)]
pub struct CaptureCount {
    pub id: &'static str,
    pub count: u64,
    pub paused: bool,
    pub last_capture: Option<i64>,
}

impl crate::Record {
    pub fn capture_status(&self) -> rusqlite::Result<CaptureStatus> {
        self.read(|db| {
            let paused = capture_paused(db)?;
            let mut sources = Vec::new();
            let mut counters = db.prepare_cached(
                "SELECT count(*), max(ingested_at) FROM entries WHERE source = ?1 AND tombstoned = 0",
            )?;
            for id in ["shell-history", "shell-live", "terminal-session", "file-events", "git", "browser-history"] {
                sources.push(counters.query_row([id], |row| Ok(CaptureCount {
                    id, paused: source_paused(db, id)?, count: row.get(0)?, last_capture: row.get(1)?,
                }))?);
            }
            for (id, sql) in [
                ("ambient", "SELECT count(*), max(end) FROM moments"),
                ("screenshots", "SELECT count(*), max(occurred_at) FROM screenshots"),
                ("ai-chat", "SELECT count(*), max(occurred_at) FROM entries WHERE source = 'ai-chat'"),
                ("ocr", "SELECT count(*), max(occurred_at) FROM entries WHERE source = 'ocr'"),
                ("email", "SELECT count(*), max(occurred_at) FROM entries WHERE source = 'email'"),
                ("calendar", "SELECT count(*), max(occurred_at) FROM entries WHERE source = 'calendar'"),
                ("notifications", "SELECT count(*), max(occurred_at) FROM entries WHERE source = 'notifications'"),
                ("voice-memo", "SELECT count(*), max(occurred_at) FROM entries WHERE source = 'voice-memo'"),
                ("google-docs", "SELECT count(*), max(occurred_at) FROM entries WHERE source = 'google-docs' AND tombstoned = 0"),
                ("agent", "SELECT count(*), max(occurred_at) FROM entries WHERE source = 'agent' AND tombstoned = 0"),
                ("system-events", "SELECT coalesce(sum(json_array_length(system_events)), 0), max(CASE WHEN system_events <> '[]' THEN end END) FROM moments"),
            ] {
                sources.push(db.query_row(sql, [], |row| Ok(CaptureCount {
                    id, paused: source_paused(db, id)?, count: row.get(0)?, last_capture: row.get(1)?,
                }))?);
            }
            let until: i64 = db.query_row(
                "SELECT coalesce((SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'capture.paused-until'), 0)",
                [],
                |row| row.get(0),
            )?;
            Ok(CaptureStatus { paused, paused_until: (until > unix_now()).then_some(until), sources })
        })
    }
}

pub(crate) fn capture_discarded(
    db: &rusqlite::Connection,
    timestamp: i64,
) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM capture_discard_windows WHERE ?1 BETWEEN start AND end)",
        [timestamp],
        |row| row.get(0),
    )
}

impl crate::Record {
    pub(crate) fn capture_discarded(&self, timestamp: i64) -> rusqlite::Result<bool> {
        self.read(|db| capture_discarded(db, timestamp))
    }
}

#[cfg(test)]
mod pause_tests {
    #[test]
    fn private_mode_ends_by_itself_and_resume_clears_it() {
        let directory = tempfile::tempdir().unwrap();
        let record = crate::Record::open(&directory.path().join("record.db")).unwrap();
        assert!(!record.capture_paused().unwrap());
        record.pause_capture_for(30).unwrap();
        assert!(record.capture_paused().unwrap());
        assert!(record.source_paused("ambient").unwrap());
        let until = record.capture_status().unwrap().paused_until.expect("private mode end");
        assert!(until > super::unix_now() + 29 * 60);
        // Once the end has passed, capture is back on without anyone resuming it.
        record.writer.lock().unwrap().execute("UPDATE settings SET value = '1' WHERE key = 'capture.paused-until'", []).unwrap();
        assert!(!record.capture_paused().unwrap());
        assert_eq!(record.capture_status().unwrap().paused_until, None);
        // Resume ends private mode early.
        record.pause_capture_for(30).unwrap();
        record.set_capture_paused(false).unwrap();
        assert!(!record.capture_paused().unwrap());
    }
}
