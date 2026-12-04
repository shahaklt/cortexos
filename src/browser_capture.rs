use crate::source::{Health, Source, SourceResult};
use crate::{Attribution, Entry, Record, Tier};
use rusqlite::{Connection, MAIN_DB, OpenFlags};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;

#[derive(Clone, Copy)]
pub enum BrowserFormat {
    Firefox,
    Chromium,
}

pub struct BrowserSource {
    path: PathBuf,
    format: BrowserFormat,
    enabled: bool,
    captured: u64,
    last_capture: Option<i64>,
}

impl BrowserSource {
    pub fn new(path: PathBuf, format: BrowserFormat) -> Self {
        Self {
            path,
            format,
            enabled: false,
            captured: 0,
            last_capture: None,
        }
    }
}

/// Replace a project's domain list, or read it when no replacement is supplied.
pub fn project_domains(
    record: &Record,
    name: &str,
    replacement: Option<&[String]>,
) -> SourceResult<Vec<String>> {
    let writer = record.writer.lock().unwrap();
    if let Some(replacement) = replacement {
        let mut domains = std::collections::BTreeSet::new();
        for domain in replacement {
            let input = domain.trim().trim_end_matches('.');
            if input.is_empty() || input.contains(['/', ':', '@', '?', '#', '%']) {
                return Err(format!("Invalid domain: {domain}").into());
            }
            match url::Host::parse(input)? {
                url::Host::Domain(name) => {
                    domains.insert(name);
                }
                _ => return Err(format!("Expected a domain name: {domain}").into()),
            }
        }
        let domains: Vec<_> = domains.into_iter().collect();
        let updated = writer.execute(
            "UPDATE projects SET domains = ?1 WHERE name = ?2",
            rusqlite::params![serde_json::to_string(&domains)?, name],
        )?;
        if updated == 0 {
            return Err("Project does not exist".into());
        }
        return Ok(domains);
    }
    let value: String = writer.query_row(
        "SELECT domains FROM projects WHERE name = ?1",
        [name],
        |row| row.get(0),
    )?;
    Ok(serde_json::from_str(&value)?)
}

impl Source for BrowserSource {
    fn probe(&self) -> SourceResult<bool> {
        Ok(self.path.try_exists()? && self.path.is_file())
    }

    fn enable(&mut self) -> SourceResult<()> {
        if !self.probe()? {
            return Err("Browser history path is not a file".into());
        }
        self.enabled = true;
        Ok(())
    }

    fn pause(&mut self) -> SourceResult<()> {
        self.enabled = false;
        Ok(())
    }

    fn backfill(&mut self, record: &Record) -> SourceResult<u64> {
        if !self.enabled {
            return Err("Browser history source is paused".into());
        }
        let path = self.path.canonicalize()?;
        let history = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let snapshot = tempfile::NamedTempFile::new()?;
        history.backup(MAIN_DB, snapshot.path(), None)?;
        let snapshot =
            Connection::open_with_flags(snapshot.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let sql = match self.format {
            BrowserFormat::Firefox =>
                "SELECT v.id, v.from_visit, v.visit_date / 1000000, p.url, coalesce(p.title, '')
                 FROM moz_historyvisits v JOIN moz_places p ON p.id = v.place_id ORDER BY v.id",
            BrowserFormat::Chromium =>
                "SELECT v.id, v.from_visit, (v.visit_time - 11644473600000000) / 1000000, u.url, coalesce(u.title, '')
                 FROM visits v JOIN urls u ON u.id = v.url ORDER BY v.id",
        };
        let mut statement = snapshot.prepare(sql)?;
        let mut visits = Vec::new();
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;
        for row in rows {
            let (id, referring, occurred_at, raw_url, title) = row?;
            let Ok(url) = Url::parse(&raw_url) else {
                continue;
            };
            if !matches!(url.scheme(), "http" | "https")
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
            {
                continue;
            }
            let query = search_query(&url);
            let content = match &query {
                Some(query) => format!("{query}\n{raw_url}\n{title}"),
                None => format!("{raw_url}\n{title}"),
            };
            visits.push((
                id,
                referring,
                occurred_at,
                url,
                query,
                content,
                format!("{}#{id}", path.display()),
            ));
        }
        let entries: Vec<_> = visits
            .iter()
            .map(|(_, _, time, url, query, content, source_ref)| Entry {
                source: "browser-history",
                source_ref,
                kind: if query.is_some() { "search" } else { "visit" },
                default_tier: Tier::Activity,
                attribution: Attribution {
                    domain: url.host_str(),
                    ..Attribution::default()
                },
                occurred_at: *time,
                content,
            })
            .collect();
        let (ids, count) = record.import_browser_visits(&entries)?;
        let by_visit: std::collections::HashMap<_, _> = visits
            .iter()
            .zip(&ids)
            .map(|(visit, id)| (visit.0, (*id, visit.4.is_some())))
            .collect();
        let links: Vec<_> = visits
            .iter()
            .zip(&ids)
            .filter_map(|(visit, id)| match by_visit.get(&visit.1?) {
                Some(&(from, true)) if from != *id => Some((from, *id)),
                _ => None,
            })
            .collect();
        record.link_browser_referrals(&links)?;
        self.captured += count;
        if count > 0 {
            self.last_capture =
                Some(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64);
        }
        Ok(count)
    }

    fn live(&mut self, record: &Record) -> SourceResult<u64> {
        self.backfill(record)
    }

    fn health(&self) -> Health {
        Health {
            enabled: self.enabled,
            captured: self.captured,
            last_capture: self.last_capture,
            detail: Some(self.path.display().to_string()),
        }
    }
}

fn search_query(url: &Url) -> Option<String> {
    let host = url
        .host_str()?
        .strip_prefix("www.")
        .unwrap_or(url.host_str()?);
    let key = match (host, url.path()) {
        (
            "google.com" | "google.co.uk" | "google.ca" | "bing.com" | "kagi.com" | "github.com"
            | "stackoverflow.com" | "npmjs.com",
            "/search",
        ) => "q",
        ("duckduckgo.com", "/") => "q",
        ("youtube.com" | "m.youtube.com", "/results") => "search_query",
        ("arxiv.org", "/search" | "/search/") => "query",
        _ => return None,
    };
    url.query_pairs()
        .find(|(parameter, query)| parameter == key && !query.trim().is_empty())
        .map(|(_, query)| query.into_owned())
}

/// Receives Firefox/Chromium native messages using their length-prefixed stdio transport.
pub fn native_host(
    record: &Record,
    mut input: impl std::io::Read,
    mut output: impl std::io::Write,
) -> SourceResult<()> {
    use serde_json::{Value, json};
    loop {
        let mut length = [0; 4];
        if input.read(&mut length[..1])? == 0 {
            return Ok(());
        }
        input.read_exact(&mut length[1..])?;
        let length = u32::from_ne_bytes(length) as usize;
        if length > 65_536 {
            return Err("Browser native message exceeds 64 KiB".into());
        }
        let mut buffer = vec![0; length];
        input.read_exact(&mut buffer)?;
        let message: Value = serde_json::from_slice(&buffer)?;
        let response = match capture_native_visit(record, &message) {
            Ok(entry_id) => json!({ "ok": true, "entryId": entry_id }),
            Err(_) => json!({ "ok": false, "error": "Browser visit rejected" }),
        };
        let bytes = serde_json::to_vec(&response)?;
        output.write_all(&(bytes.len() as u32).to_ne_bytes())?;
        output.write_all(&bytes)?;
        output.flush()?;
    }
}

fn capture_native_visit(record: &Record, message: &serde_json::Value) -> SourceResult<Option<i64>> {
    let field = |key| message.get(key).and_then(serde_json::Value::as_str);
    let raw_url = field("url").ok_or("Missing URL")?;
    let visit = field("id")
        .filter(|id| !id.is_empty() && id.len() <= 128)
        .ok_or("Missing visit ID")?;
    let url = Url::parse(raw_url)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || message["private"].as_bool() != Some(false)
    {
        return Ok(None);
    }
    let start = message["startedAt"]
        .as_i64()
        .filter(|value| *value > 0)
        .ok_or("Missing timestamp")?;
    let dwell = message["dwellMs"]
        .as_u64()
        .ok_or("Missing dwell duration")?;
    let title = field("title").unwrap_or("");
    let query = search_query(&url);
    let details = query.as_deref().unwrap_or("");
    let content = format!("{details}\n{raw_url}\n{title}\nDwell: {dwell} ms");
    let source_ref = format!("native:{visit}");
    let (ids, _) = record.import_browser_visits(&[Entry {
        source: "browser-history",
        source_ref: &source_ref,
        kind: if query.is_some() { "search" } else { "visit" },
        default_tier: Tier::Activity,
        attribution: Attribution {
            domain: url.host_str(),
            ..Attribution::default()
        },
        occurred_at: start / 1000,
        content: &content,
    }])?;
    Ok(ids.first().copied())
}
