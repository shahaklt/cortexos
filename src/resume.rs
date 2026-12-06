//! Where you left off: after a break, what you were in the middle of, ready to reopen.
//!
//! A break is the latest stretch of at least `min_break` seconds with no activity: no active
//! moment and no recorded entry. The card lists what happened in the three hours before it
//! started, newest first and one line per thing: files edited, pages read, commands run (with
//! their folder), coding-agent conversations, notes written and the windows in front. Files and
//! pages carry a target the desktop can open; notes and conversations carry their entry id.

use crate::Record;
use rusqlite::{Result, params};
use serde_json::{Value, json};
use std::collections::HashSet;

const LOOKBACK: i64 = 7 * 86_400;
const BEFORE_BREAK: i64 = 3 * 3600;
const PER_KIND: usize = 3;

fn first_url(text: &str) -> Option<&str> {
    text.lines().map(str::trim).find(|line| line.starts_with("http://") || line.starts_with("https://"))
}

/// Sign-in steps and local callbacks are never something to go back to.
pub(crate) fn sign_in_page(url: &url::Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    let path = url.path().to_ascii_lowercase();
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
        || host.starts_with("accounts.")
        || host.starts_with("login.")
        || host.starts_with("auth.")
        || ["/oauth", "/signin", "/sign-in", "/login", "/callback"].iter().any(|part| path.contains(part))
}

fn label(text: &str, limit: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(limit).collect()
}

impl Record {
    /// The latest break of at least `min_break` seconds before `now`, and what came just before it.
    /// None when there was no such break in the last week.
    pub fn resume(&self, now: i64, min_break: i64) -> Result<Option<Value>> {
        let since = now - LOOKBACK;
        let mut times: Vec<(i64, i64)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT start, start + 300 - idle_seconds FROM moments WHERE start >= ?1 AND start < ?2 AND idle_seconds < 240
                 UNION ALL
                 SELECT start, start + 300 - idle_seconds FROM device_moments WHERE start >= ?1 AND start < ?2 AND idle_seconds < 240
                 UNION ALL
                 SELECT occurred_at, occurred_at FROM entries WHERE occurred_at >= ?1 AND occurred_at <= ?2 AND tombstoned = 0",
            )?;
            statement.query_map(params![since, now], |row| Ok((row.get(0)?, row.get(1)?)))?.collect()
        })?;
        if times.is_empty() {
            return Ok(None);
        }
        // Walk activity from newest to oldest; the first gap long enough is the break.
        times.sort_by(|a, b| b.1.cmp(&a.1));
        let mut later = now;
        let mut found = None;
        for (start, end) in &times {
            if later - end >= min_break {
                found = Some((*end, later));
                break;
            }
            later = later.min(*start);
        }
        let Some((break_start, break_end)) = found else { return Ok(None) };
        let window = (break_start - BEFORE_BREAK, break_start + 1);

        let rows: Vec<(i64, String, String, i64, String, Option<String>)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT e.id, e.source, e.kind, e.occurred_at,
                        CAST(coalesce((SELECT v.content FROM entry_versions v WHERE v.entry_id = e.id ORDER BY v.id DESC LIMIT 1), e.content) AS TEXT),
                        s.cwd
                 FROM entries e LEFT JOIN shell_commands s ON s.entry_id = e.id
                 WHERE e.tombstoned = 0 AND e.occurred_at >= ?1 AND e.occurred_at < ?2
                 ORDER BY e.occurred_at DESC, e.id DESC LIMIT 2000",
            )?;
            statement
                .query_map(params![window.0, window.1], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get::<_, Option<String>>(4)?.unwrap_or_default(), row.get(5)?))
                })?
                .collect()
        })?;
        let mut items: Vec<Value> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut counts = std::collections::HashMap::<&str, usize>::new();
        let mut add = |kind: &'static str, key: String, item: Value| {
            let count = counts.entry(kind).or_default();
            if *count < PER_KIND && seen.insert(format!("{kind}:{key}")) {
                *count += 1;
                items.push(item);
            }
        };
        for (id, source, kind, at, text, cwd) in &rows {
            match source.as_str() {
                "file-events" if kind != "file-delete" => {
                    let path = text.lines().next().unwrap_or_default().trim_start_matches(r"\\?\").to_owned();
                    if !path.is_empty() && std::path::Path::new(&path).is_file() {
                        let name = std::path::Path::new(&path).file_name().map_or(path.clone(), |n| n.to_string_lossy().into_owned());
                        add("file", path.clone(), json!({"kind": "file", "label": name, "detail": path, "target": path, "at": at, "entry_id": id}));
                    }
                }
                "browser-history" => {
                    // Clean again on the way out: visits stored before credential stripping may carry codes.
                    let Some(url) = first_url(text).and_then(|url| url::Url::parse(url).ok()) else { continue };
                    if sign_in_page(&url) {
                        continue;
                    }
                    let url = crate::browser_capture::without_credentials(&url);
                    let title = text
                        .lines()
                        .map(str::trim)
                        .filter(|line| !line.is_empty() && !line.starts_with("http") && !line.starts_with("Dwell:"))
                        .last()
                        .unwrap_or(&url);
                    add("page", url.clone(), json!({"kind": "page", "label": label(title, 90), "detail": url, "target": url, "at": at, "entry_id": id}));
                }
                "google-docs" => {
                    let url = first_url(text).map(str::to_owned);
                    let title = text.lines().next().unwrap_or_default();
                    add("page", url.clone().unwrap_or_else(|| title.to_owned()), json!({"kind": "page", "label": label(title, 90), "detail": url, "target": url, "at": at, "entry_id": id}));
                }
                "shell-history" | "terminal" => {
                    add("command", text.clone(), json!({"kind": "command", "label": label(text, 120), "detail": cwd, "target": cwd, "at": at, "entry_id": id}));
                }
                "ai-chat" | "agent" if kind != "ai-chat-tool" => {
                    add("agent", id.to_string(), json!({"kind": "agent", "label": label(text, 120), "detail": source, "target": Value::Null, "at": at, "entry_id": id}));
                }
                _ if matches!(source.as_str(), "notes" | "import" | "vault" | "documents") => {
                    add("note", id.to_string(), json!({"kind": "note", "label": label(text.lines().next().unwrap_or_default(), 90), "detail": Value::Null, "target": Value::Null, "at": at, "entry_id": id}));
                }
                _ => {}
            }
        }
        let windows: Vec<(String, String, i64)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT dominant_app, dominant_title, max(start) FROM moments
                 WHERE start >= ?1 AND start < ?2 AND dominant_app != '' AND idle_seconds < 240
                 GROUP BY dominant_app, dominant_title ORDER BY max(start) DESC LIMIT 6",
            )?;
            statement.query_map(params![window.0, window.1], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect()
        })?;
        for (app, title, at) in windows {
            add("window", format!("{app}\u{1f}{title}"), json!({"kind": "window", "label": label(if title.is_empty() { &app } else { &title }, 90), "detail": app, "target": Value::Null, "at": at, "entry_id": Value::Null}));
        }
        items.sort_by(|a, b| b["at"].as_i64().cmp(&a["at"].as_i64()));
        Ok(Some(json!({
            "break_start": break_start,
            "break_end": break_end,
            "away_seconds": break_end - break_start,
            "returning_now": break_end == now,
            "items": items,
        })))
    }
}

#[cfg(test)]
mod tests {
    use crate::{Attribution, Entry, Record, Tier};

    fn add(record: &Record, source: &str, kind: &str, tier: Tier, at: i64, text: &str) {
        record
            .import(&[Entry { source, source_ref: text, kind, default_tier: tier, attribution: Attribution::default(), occurred_at: at, content: text }])
            .unwrap();
    }

    #[test]
    fn finds_the_last_break_and_what_came_before_it() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let file = directory.path().join("plan.md");
        std::fs::write(&file, "plan").unwrap();
        let now = 1_796_600_000;
        // Morning work, then a 2-hour lunch, then nothing until now (returning now).
        add(&record, "file-events", "file-edit", Tier::Activity, now - 4 * 3600, &format!("{}\nplan", file.display()));
        add(&record, "browser-history", "visit", Tier::Activity, now - 3 * 3600 - 600, "https://example.org/sensors\nSensor datasheet");
        add(&record, "browser-history", "visit", Tier::Activity, now - 3 * 3600 - 590, "http://localhost:5000/callback?code=secret\n");
        add(&record, "shell-history", "command", Tier::Activity, now - 3 * 3600 - 300, "cargo test --release");
        add(&record, "import", "note", Tier::Authored, now - 3 * 3600, "Harbour plan: batch uploads");
        let card = record.resume(now, 1200).unwrap().expect("a break");
        assert_eq!(card["break_start"], now - 3 * 3600);
        assert_eq!(card["returning_now"], true);
        let kinds: Vec<&str> = card["items"].as_array().unwrap().iter().map(|item| item["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["note", "command", "page", "file"]);
        assert_eq!(card["items"][2]["target"], "https://example.org/sensors");
        assert_eq!(card["items"][2]["label"], "Sensor datasheet");
        // Activity a minute ago means the user is mid-session: the break found is the earlier one.
        add(&record, "shell-history", "command", Tier::Activity, now - 60, "git status");
        let card = record.resume(now, 1200).unwrap().expect("the earlier break");
        assert_eq!((card["break_start"].as_i64(), card["break_end"].as_i64()), (Some(now - 3 * 3600), Some(now - 60)));
        assert_eq!(card["returning_now"], false);
        // No activity at all: nothing to resume.
        let empty = Record::open(&directory.path().join("empty.db")).unwrap();
        assert!(empty.resume(now, 1200).unwrap().is_none());
    }
}
