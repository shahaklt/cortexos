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
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key = 'capture.paused' AND value = '1')",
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
        self.writer.lock().unwrap().execute(
            "INSERT INTO settings(key, value) VALUES ('capture.paused', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [if paused { "1" } else { "0" }],
        )?;
        Ok(())
    }
}

#[derive(serde::Serialize)]
pub struct CaptureStatus {
    pub paused: bool,
    pub sources: Vec<CaptureCount>,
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
            Ok(CaptureStatus { paused, sources })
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
