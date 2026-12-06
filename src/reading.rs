//! The reading you keep meaning to do: pages you opened again and again but never read.
//!
//! From browser history over the last 60 days, a page counts as opened once per half hour it was
//! visited in. It counts as read when there's evidence you stayed: three minutes or more of dwell
//! from the browser extension, or the page being the main window for at least two five-minute
//! moments. The queue is pages opened on three or more occasions without being read, most
//! reopened first. Reading a page takes it off the queue by itself; you can also dismiss one.
//! Searches, sign-in pages, mail, chat, video and AI chat sites are not reading and are left out.

use crate::Record;
use rusqlite::{Result, params};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

const LOOKBACK: i64 = 60 * 86_400;
const OCCASION: i64 = 1800;
const MIN_OCCASIONS: usize = 3;
const READ_DWELL_MS: i64 = 180_000;
const READ_MOMENTS: usize = 2;
/// Opened more often than this, a page is a place you work (a tracker, a dashboard), not reading.
const HABITUAL: usize = 12;
const NOT_READING: [&str; 29] = [
    "linkedin.com", "notion.so", "notion.com", "venice.ai", "perplexity.ai", "poe.com", "character.ai",
    "mail.google.com", "outlook.live.com", "outlook.office.com", "calendar.google.com", "docs.google.com",
    "drive.google.com", "youtube.com", "netflix.com", "twitch.tv", "open.spotify.com", "discord.com",
    "app.slack.com", "web.whatsapp.com", "web.telegram.org", "messenger.com", "claude.ai", "chatgpt.com",
    "gemini.google.com", "x.com", "twitter.com", "instagram.com", "facebook.com",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ToRead {
    pub url: String,
    pub title: String,
    pub times_opened: usize,
    pub first_seen: i64,
    pub last_seen: i64,
    /// Seconds of reading seen so far (dwell plus main-window time); under the "read" bar.
    pub seconds_read: i64,
}

/// The page itself: no fragment, no tracking parameters, no credentials.
fn page(url: &str) -> Option<url::Url> {
    let mut url = url::Url::parse(url.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") || crate::resume::sign_in_page(&url) || crate::browser_capture::search_query(&url).is_some() {
        return None;
    }
    let host = url.host_str()?.trim_start_matches("www.").to_owned();
    if NOT_READING.iter().any(|skip| host == *skip || host.ends_with(&format!(".{skip}"))) || host.starts_with("app.") {
        return None;
    }
    // Home pages are never reading.
    if url.path_segments().is_none_or(|mut segments| segments.all(str::is_empty)) {
        return None;
    }
    url.set_fragment(None);
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(name, _)| !name.starts_with("utm_") && !matches!(name.as_ref(), "fbclid" | "gclid" | "ref" | "ref_src" | "si"))
        .map(|(n, v)| (n.into_owned(), v.into_owned()))
        .collect();
    if kept.is_empty() {
        url.set_query(None);
    } else {
        url.query_pairs_mut().clear().extend_pairs(kept);
    }
    url::Url::parse(&crate::browser_capture::without_credentials(&url)).ok()
}

impl Record {
    /// Pages opened on three or more occasions in the last 60 days and never read, most reopened first.
    pub fn reading_queue(&self, now: i64, limit: usize) -> Result<Vec<ToRead>> {
        let since = now - LOOKBACK;
        let visits: Vec<(i64, String)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT occurred_at, CAST(content AS TEXT) FROM entries
                 WHERE source = 'browser-history' AND tombstoned = 0 AND occurred_at >= ?1 ORDER BY occurred_at",
            )?;
            statement.query_map([since], |row| Ok((row.get(0)?, row.get::<_, Option<String>>(1)?.unwrap_or_default())))?.collect()
        })?;
        let dismissed: HashSet<String> = self.read(|db| {
            let mut statement = db.prepare("SELECT url FROM reading_dismissed")?;
            statement.query_map([], |row| row.get(0))?.collect()
        })?;
        struct Page {
            title: String,
            occasions: HashSet<i64>,
            first: i64,
            last: i64,
            dwell_ms: i64,
        }
        let mut pages: HashMap<String, Page> = HashMap::new();
        for (at, text) in visits {
            let lines: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
            let Some(url) = lines.iter().find(|line| line.starts_with("http")).and_then(|url| page(url)) else { continue };
            let title = lines.iter().rev().find(|line| !line.starts_with("http") && !line.starts_with("Dwell:")).copied().unwrap_or_default();
            let dwell: i64 = lines.iter().find_map(|line| line.strip_prefix("Dwell: ")?.strip_suffix(" ms")?.parse().ok()).unwrap_or(0);
            let entry = pages.entry(url.to_string()).or_insert(Page { title: String::new(), occasions: HashSet::new(), first: at, last: at, dwell_ms: 0 });
            if entry.title.is_empty() && !title.is_empty() {
                entry.title = title.to_owned();
            }
            entry.occasions.insert(at.div_euclid(OCCASION));
            entry.first = entry.first.min(at);
            entry.last = entry.last.max(at);
            entry.dwell_ms += dwell;
        }
        let titles: Vec<String> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT lower(dominant_title) FROM moments WHERE start >= ?1 AND idle_seconds < 240
                 UNION ALL SELECT lower(dominant_title) FROM device_moments WHERE start >= ?1 AND idle_seconds < 240",
            )?;
            statement.query_map([since], |row| row.get(0))?.collect()
        })?;
        let mut queue: Vec<ToRead> = pages
            .into_iter()
            .filter(|(url, page)| (MIN_OCCASIONS..=HABITUAL).contains(&page.occasions.len()) && !dismissed.contains(url))
            // Something to read looks like it: an article slug or a deeper path, or a real title.
            .filter(|(url, page)| {
                let path = url::Url::parse(url).map(|url| url.path().trim_matches('/').to_owned()).unwrap_or_default();
                let slug = path.split('/').any(|segment| segment.matches('-').count() >= 2) || path.split('/').count() >= 2;
                // App screens name themselves: consoles, dashboards, settings, "My ...".
                let title = page.title.to_lowercase();
                let app_screen = ["console", "dashboard", "settings", "inbox", "my ", "your ", "account", "admin"]
                    .iter()
                    .any(|word| title.starts_with(word) || title.contains(&format!(" {}", word.trim_end())));
                !app_screen && (slug || page.title.split_whitespace().count() >= 4)
            })
            .filter_map(|(url, page)| {
                let title = page.title.to_lowercase();
                let moments = if title.chars().count() >= 8 { titles.iter().filter(|t| t.contains(&title)).count() } else { 0 };
                let read = page.dwell_ms >= READ_DWELL_MS || moments >= READ_MOMENTS;
                (!read).then(|| ToRead {
                    title: if page.title.is_empty() { url.clone() } else { page.title.clone() },
                    url,
                    times_opened: page.occasions.len(),
                    first_seen: page.first,
                    last_seen: page.last,
                    seconds_read: page.dwell_ms / 1000 + moments as i64 * 300,
                })
            })
            .collect();
        queue.sort_by(|a, b| b.times_opened.cmp(&a.times_opened).then(b.last_seen.cmp(&a.last_seen)));
        queue.truncate(limit);
        Ok(queue)
    }

    /// Takes a page off the queue for good. False if it was already dismissed.
    pub fn dismiss_reading(&self, url: &str, now: i64) -> Result<bool> {
        let url = page(url).map_or_else(|| url.to_owned(), |url| url.to_string());
        Ok(self.writer.lock().unwrap().execute("INSERT OR IGNORE INTO reading_dismissed (url, at) VALUES (?1, ?2)", params![url, now])? > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribution, Entry, Tier};

    #[test]
    fn pages_reopened_but_never_read() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let now = 10_000_000;
        let visit = |at: i64, text: &str| {
            record.import(&[Entry { source: "browser-history", source_ref: &format!("{at}{text}"), kind: "visit", default_tier: Tier::Activity, attribution: Attribution::default(), occurred_at: at, content: text }]).unwrap();
        };
        // Opened on three occasions (one twice within half an hour), never read.
        for at in [now - 5 * 86_400, now - 5 * 86_400 + 600, now - 3 * 86_400, now - 86_400] {
            visit(at, "https://example.org/essay?utm_source=x#part-2\nThe long essay on tides");
        }
        // Opened three times but read: the extension saw four minutes.
        for (i, at) in [now - 5 * 86_400, now - 3 * 86_400, now - 86_400].iter().enumerate() {
            visit(*at, &format!("\nhttps://example.org/read\nRead one\nDwell: {} ms", if i == 2 { 240_000 } else { 5_000 }));
        }
        // Opened three times but read: it was the main window for two moments.
        for at in [now - 5 * 86_400, now - 3 * 86_400, now - 86_400] {
            visit(at, "https://example.org/guide\nSensor calibration guide");
        }
        {
            let writer = record.writer.lock().unwrap();
            for start in [now - 2 * 86_400, now - 2 * 86_400 + 300] {
                let start = start - start % 300;
                writer.execute("INSERT INTO moments (start, end, dominant_app, dominant_title, titles_json, screenshot_ids, keystrokes, idle_seconds)
                                VALUES (?1, ?1 + 300, 'chrome', 'Sensor calibration guide - Google Chrome', '[]', '[]', 0, 0)", [start]).unwrap();
            }
        }
        // A web app's screen opened often isn't reading either.
        for at in [now - 5 * 86_400, now - 3 * 86_400, now - 86_400] {
            visit(at, "https://create.example.com/dashboard/creations
My Experiences");
        }
        // Mail and searches aren't reading.
        for at in [now - 5 * 86_400, now - 3 * 86_400, now - 86_400] {
            visit(at, "https://mail.google.com/mail/u/0/#inbox\nInbox");
            visit(at, "https://www.google.com/search?q=tides\ntides - Google Search");
        }
        let queue = record.reading_queue(now, 10).unwrap();
        assert_eq!(queue.len(), 1, "{queue:?}");
        assert_eq!((queue[0].url.as_str(), queue[0].title.as_str(), queue[0].times_opened), ("https://example.org/essay", "The long essay on tides", 3));
        assert!(record.dismiss_reading("https://example.org/essay#again", now).unwrap());
        assert!(record.reading_queue(now, 10).unwrap().is_empty());
    }
}
