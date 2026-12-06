//! Copy-paste trail: where text you copied came from, and where it went.
//!
//! When you copy text, the capture loop already reads the clipboard to notice the change. Now it
//! also keeps keyed fingerprints of each sentence (an HMAC with a per-record secret, so a
//! fingerprint can't be checked against a guess without the record), the app and window you copied
//! from, and when. The text itself is never stored. Clipboard text that looks like a secret, or
//! copied in a password manager or private window, is skipped, as before.
//!
//! Asking "where did this come from?" with a paragraph fingerprints its sentences and finds the
//! copies that share them. A copy from a browser is matched to the page you were on. "Where did it
//! go" looks for those sentences in the files you saved and the notes you wrote after the copy.

use crate::Record;
use ring::hmac;
use rusqlite::{Result, params};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

const MIN_SENTENCE: usize = 24;
const MAX_PRINTS: usize = 64;
const PASTE_WINDOW: i64 = 7 * 86_400;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Copy {
    pub id: i64,
    pub at: i64,
    pub app: String,
    pub title: String,
    /// The page you were on, when the copy came from a browser window that matches one.
    pub url: Option<String>,
    /// Sentences of the asked text found in this copy (for a lookup), or in the copy (for a list).
    pub sentences: usize,
    /// Files and notes the copied sentences turned up in afterwards.
    pub pasted_into: Vec<Pasted>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Pasted {
    pub entry_id: i64,
    pub at: i64,
    pub source: String,
    pub label: String,
}

fn normalise(sentence: &str) -> String {
    sentence
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The sentences worth fingerprinting: long enough to be distinctive.
fn sentences(text: &str) -> Vec<String> {
    let mut found: Vec<String> = text
        .split(['.', '!', '?', '\n', ';', ':'])
        .map(normalise)
        .filter(|sentence| sentence.chars().count() >= MIN_SENTENCE)
        .collect();
    found.dedup();
    found.truncate(MAX_PRINTS);
    found
}

impl Record {
    fn print_key(&self) -> Result<hmac::Key> {
        let secret = match self.setting("copytrail.key").ok().flatten() {
            Some(secret) => secret,
            None => {
                let mut bytes = [0u8; 32];
                getrandom::fill(&mut bytes).map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(err.to_string()))))?;
                let secret: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                let _ = self.set_setting("copytrail.key", &secret);
                secret
            }
        };
        Ok(hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes()))
    }

    fn prints(&self, text: &str) -> Result<Vec<Vec<u8>>> {
        let key = self.print_key()?;
        Ok(sentences(text).iter().map(|sentence| hmac::sign(&key, sentence.as_bytes()).as_ref()[..16].to_vec()).collect())
    }

    /// Keeps the fingerprints of a copy made in `app`/`title`. Returns false when there was
    /// nothing distinctive to keep or capture is paused.
    pub fn note_copy(&self, at: i64, text: &str, app: &str, title: &str) -> Result<bool> {
        if self.source_paused("ambient")? || self.capture_discarded(at)? || !crate::ambient::focus_allowed(app, title) {
            return Ok(false);
        }
        let prints = self.prints(text)?;
        if prints.is_empty() {
            return Ok(false);
        }
        let mut writer = self.writer.lock().unwrap();
        let transaction = writer.transaction()?;
        transaction.execute("INSERT INTO copies (at, app, title) VALUES (?1, ?2, ?3)", params![at, app, title])?;
        let id = transaction.last_insert_rowid();
        for print in prints {
            transaction.execute("INSERT OR IGNORE INTO copy_prints (print, copy_id) VALUES (?1, ?2)", params![print, id])?;
        }
        transaction.commit()?;
        Ok(true)
    }

    /// The page a browser copy was made on: the visit just before it whose title matches.
    fn page_for(&self, at: i64, title: &str) -> Result<Option<String>> {
        let title = title
            .rsplit_once(" - ")
            .filter(|(_, browser)| ["chrome", "edge", "firefox", "brave", "opera", "vivaldi", "safari"].iter().any(|b| browser.to_lowercase().contains(b)))
            .map_or(title, |(page, _)| page)
            .trim()
            .to_owned();
        if title.is_empty() {
            return Ok(None);
        }
        let visits: Vec<String> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT CAST(content AS TEXT) FROM entries WHERE source = 'browser-history' AND tombstoned = 0
                 AND occurred_at BETWEEN ?1 AND ?2 ORDER BY occurred_at DESC LIMIT 200",
            )?;
            statement.query_map(params![at - 6 * 3600, at + 60], |row| Ok(row.get::<_, Option<String>>(0)?.unwrap_or_default()))?.collect()
        })?;
        Ok(visits.iter().find_map(|visit| {
            let lines: Vec<&str> = visit.lines().map(str::trim).collect();
            let url = lines.iter().find(|line| line.starts_with("http"))?;
            lines.iter().any(|line| *line == title).then(|| (*url).to_owned())
        }))
    }

    /// Files saved and notes written after `copy` that contain its sentences.
    fn pasted_into(&self, copy: i64, at: i64) -> Result<Vec<Pasted>> {
        let prints: HashSet<Vec<u8>> = self.read(|db| {
            let mut statement = db.prepare("SELECT print FROM copy_prints WHERE copy_id = ?1")?;
            statement.query_map([copy], |row| row.get(0))?.collect()
        })?;
        let later: Vec<(i64, i64, String, String)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT e.id, e.occurred_at, e.source,
                        CAST(coalesce((SELECT v.content FROM entry_versions v WHERE v.entry_id = e.id ORDER BY v.id DESC LIMIT 1), e.content) AS TEXT)
                 FROM entries e WHERE e.tombstoned = 0 AND e.occurred_at BETWEEN ?1 AND ?2
                   AND (e.source = 'file-events' OR (e.tier = 1 AND e.source != 'ai-chat'))
                 ORDER BY e.occurred_at LIMIT 3000",
            )?;
            statement.query_map(params![at, at + PASTE_WINDOW], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get::<_, Option<String>>(3)?.unwrap_or_default())))?.collect()
        })?;
        let mut found: Vec<Pasted> = Vec::new();
        let mut labels = HashSet::new();
        for (id, when, source, text) in later {
            if self.prints(&text)?.iter().any(|print| prints.contains(print)) {
                let label = if source == "file-events" {
                    text.lines().next().unwrap_or_default().trim_start_matches(r"\\?\").to_owned()
                } else {
                    text.lines().next().unwrap_or_default().chars().take(80).collect()
                };
                if labels.insert(label.clone()) {
                    found.push(Pasted { entry_id: id, at: when, source, label });
                }
            }
        }
        Ok(found)
    }

    /// Where `text` came from: copies that share its sentences, best match first.
    pub fn text_source(&self, text: &str) -> Result<Vec<Copy>> {
        let prints = self.prints(text)?;
        let mut shared: HashMap<i64, usize> = HashMap::new();
        for print in &prints {
            let copies: Vec<i64> = self.read(|db| {
                let mut statement = db.prepare_cached("SELECT copy_id FROM copy_prints WHERE print = ?1")?;
                statement.query_map([print], |row| row.get(0))?.collect()
            })?;
            for copy in copies {
                *shared.entry(copy).or_default() += 1;
            }
        }
        let mut ranked: Vec<(i64, usize)> = shared.into_iter().collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.cmp(&a.0)));
        ranked.truncate(10);
        let mut found = Vec::new();
        for (id, sentences) in ranked {
            let (at, app, title): (i64, String, String) = self.read(|db| db.query_row("SELECT at, app, title FROM copies WHERE id = ?1", [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))))?;
            found.push(Copy { id, at, url: self.page_for(at, &title)?, app, title, sentences, pasted_into: self.pasted_into(id, at)? });
        }
        Ok(found)
    }

    /// Copies made since `since`, newest first, each with where it turned up.
    pub fn copy_trail(&self, since: i64, limit: u32) -> Result<Vec<Copy>> {
        let copies: Vec<(i64, i64, String, String, usize)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT c.id, c.at, c.app, c.title, (SELECT count(*) FROM copy_prints p WHERE p.copy_id = c.id)
                 FROM copies c WHERE c.at >= ?1 ORDER BY c.at DESC LIMIT ?2",
            )?;
            statement.query_map(params![since, limit], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)))?.collect()
        })?;
        copies
            .into_iter()
            .map(|(id, at, app, title, sentences)| Ok(Copy { id, at, url: self.page_for(at, &title)?, app, title, sentences, pasted_into: self.pasted_into(id, at)? }))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribution, Entry, Tier};

    const QUOTE: &str = "Tidal gauges in the outer harbour lag the published prediction by about thirty minutes. The lag grows during spring tides.";

    #[test]
    fn finds_where_a_paragraph_came_from_and_went() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let add = |source: &str, tier: Tier, at: i64, text: &str| {
            record.import(&[Entry { source, source_ref: text, kind: "x", default_tier: tier, attribution: Attribution::default(), occurred_at: at, content: text }]).unwrap();
        };
        add("browser-history", Tier::Activity, 900, "https://example.org/tides\nHarbour tides explained");
        assert!(record.note_copy(1_000, QUOTE, "chrome", "Harbour tides explained - Google Chrome").unwrap());
        assert!(!record.note_copy(1_001, "ok thanks", "chrome", "x").unwrap(), "nothing distinctive");
        assert!(!record.note_copy(1_002, QUOTE, "KeePassXC", "Vault").unwrap(), "password managers are skipped");
        add("file-events", Tier::Activity, 2_000, &format!("C:\\Thesis\\chapter2.md\nAs noted, {QUOTE}"));
        add("file-events", Tier::Activity, 2_100, "C:\\Thesis\\other.md\nUnrelated text about something else entirely.");

        // Ask with a reworded paragraph that keeps one sentence: still found.
        let found = record.text_source("My draft: tidal gauges in the outer harbour lag the published prediction by about thirty minutes!").unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].url.as_deref(), Some("https://example.org/tides"));
        assert_eq!(found[0].app, "chrome");
        assert_eq!(found[0].pasted_into.len(), 1);
        assert_eq!(found[0].pasted_into[0].label, "C:\\Thesis\\chapter2.md");
        assert!(record.text_source("Nothing like it was ever copied here at all.").unwrap().is_empty());
        assert_eq!(record.copy_trail(0, 10).unwrap()[0].sentences, 2);
        // The text itself is never stored.
        let stored: i64 = record.read(|db| db.query_row("SELECT count(*) FROM copies WHERE title LIKE '%gauges%'", [], |row| row.get(0))).unwrap();
        assert_eq!(stored, 0);
    }
}
