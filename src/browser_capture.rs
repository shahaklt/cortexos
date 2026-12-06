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
    Safari,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum DomainMode {
    Allow,
    Exclude,
    Metadata,
}

impl DomainMode {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "allow" => Some(Self::Allow),
            "exclude" => Some(Self::Exclude),
            "metadata" => Some(Self::Metadata),
            _ => None,
        }
    }
}

pub fn set_domain_policy(record: &Record, domain: &str, mode: &str) -> SourceResult<()> {
    let domain = domain.trim().trim_end_matches('.');
    if domain.is_empty() || domain.contains(['/', ':', '@', '?', '#', '%']) {
        return Err("Expected a hostname".into());
    }
    let url::Host::Domain(domain) = url::Host::parse(domain)? else {
        return Err("Expected a hostname".into());
    };
    let writer = record.writer.lock().unwrap();
    if mode == "default" {
        writer.execute("DELETE FROM capture_domains WHERE domain = ?1", [domain])?;
    } else if DomainMode::parse(mode).is_some() {
        writer.execute(
            "INSERT INTO capture_domains VALUES (?1, ?2)
             ON CONFLICT(domain) DO UPDATE SET mode = excluded.mode",
            rusqlite::params![domain, mode],
        )?;
    } else {
        return Err("Expected allow, exclude, metadata, or default".into());
    }
    Ok(())
}

fn domain_policies(record: &Record) -> rusqlite::Result<Vec<(String, String)>> {
    record.read(|db| {
        let mut query = db.prepare_cached(
            "SELECT domain, mode FROM capture_domains ORDER BY length(domain) DESC, domain",
        )?;
        query
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    })
}

fn capture_mode(url: &Url, rules: &[(String, String)]) -> DomainMode {
    let Some(host) = url.host_str() else {
        return DomainMode::Exclude;
    };
    let host = host.trim_end_matches('.');
    let matches = |domain: &str| {
        host == domain
            || host
                .strip_suffix(domain)
                .is_some_and(|prefix| prefix.ends_with('.'))
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path_segments().into_iter().flatten().any(|part| {
            matches!(
                part.to_ascii_lowercase().as_str(),
                "login" | "signin" | "oauth" | "oauth2" | "authorize" | "2fa" | "mfa"
            )
        })
    {
        return DomainMode::Exclude;
    }
    if let Some(mode) = rules
        .iter()
        .find(|(domain, _)| matches(domain))
        .and_then(|(_, mode)| DomainMode::parse(mode))
    {
        return mode;
    }
    if [
        "chase.com",
        "bankofamerica.com",
        "wellsfargo.com",
        "mychart.com",
        "patientaccess.com",
        "1password.com",
        "bitwarden.com",
        "lastpass.com",
    ]
    .iter()
    .any(|domain| matches(domain))
        || host
            .split('.')
            .any(|label| matches!(label, "mychart" | "patientportal"))
    {
        DomainMode::Exclude
    } else {
        DomainMode::Allow
    }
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
        if record.source_paused("browser-history")? {
            return Ok(0);
        }
        let path = self.path.canonicalize()?;
        let history = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let snapshot = tempfile::NamedTempFile::new()?;
        history.backup(MAIN_DB, snapshot.path(), None)?;
        let snapshot =
            Connection::open_with_flags(snapshot.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        // Only visits after the last one imported from this file are read. A history whose
        // newest visit is older than the cursor was replaced (profile reset), so it starts over.
        let cursor_key = format!("browser.cursor.{}", path.display());
        let (visits_table, visit_id) = match self.format {
            BrowserFormat::Firefox => ("moz_historyvisits", "id"),
            BrowserFormat::Chromium => ("visits", "id"),
            BrowserFormat::Safari => ("history_visits", "id"),
        };
        let newest: i64 = snapshot.query_row(&format!("SELECT coalesce(max({visit_id}), 0) FROM {visits_table}"), [], |row| row.get(0))?;
        let mut cursor: i64 = record.setting(&cursor_key)?.and_then(|value| value.parse().ok()).unwrap_or(0);
        if newest < cursor {
            cursor = 0;
        }
        let sql = match self.format {
            BrowserFormat::Firefox =>
                "SELECT v.id, v.from_visit, v.visit_date / 1000000, p.url, coalesce(p.title, '')
                 FROM moz_historyvisits v JOIN moz_places p ON p.id = v.place_id WHERE v.id > ?1 ORDER BY v.id",
            BrowserFormat::Chromium =>
                "SELECT v.id, v.from_visit, (v.visit_time - 11644473600000000) / 1000000, u.url, coalesce(u.title, '')
                 FROM visits v JOIN urls u ON u.id = v.url WHERE v.id > ?1 ORDER BY v.id",
            BrowserFormat::Safari =>
                "SELECT v.id, v.redirect_source, CAST(v.visit_time + 978307200 AS INTEGER), i.url, coalesce(v.title, '')
                 FROM history_visits v JOIN history_items i ON i.id = v.history_item WHERE v.id > ?1 ORDER BY v.id",
        };
        let mut statement = snapshot.prepare(sql)?;
        let mut visits = Vec::new();
        let policies = domain_policies(record)?;
        let rows = statement.query_map([cursor], |row| {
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
            if record.capture_discarded(occurred_at)? {
                continue;
            }
            let mode = capture_mode(&url, &policies);
            if mode == DomainMode::Exclude {
                continue;
            }
            let query = if mode == DomainMode::Allow {
                search_query(&url)
            } else {
                None
            };
            let raw_url = without_credentials(&url);
            let content = if mode == DomainMode::Metadata {
                url.host_str().unwrap_or_default().to_owned()
            } else if let Some(query) = &query {
                format!("{query}\n{raw_url}\n{title}")
            } else {
                format!("{raw_url}\n{title}")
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
        // An import that stopped early (a discard window) runs again from the same cursor.
        if visits.is_empty() || ids.len() == visits.len() {
            record.set_setting(&cursor_key, &newest.to_string())?;
        }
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

/// The URL without sign-in codes, tokens, keys or signatures. Sign-in redirects and signed links
/// carry these in the query or fragment, and they must never be stored.
pub(crate) fn without_credentials(url: &Url) -> String {
    let secret = |name: &str| {
        let name = name.to_ascii_lowercase();
        matches!(
            name.as_str(),
            "code" | "state" | "token" | "auth" | "key" | "api_key" | "apikey" | "sig" | "signature"
                | "password" | "session" | "sessionid" | "ticket" | "otp" | "nonce"
        ) || name.starts_with("x-amz-")
            || name.ends_with("token")
            || name.ends_with("secret")
    };
    let mut clean = url.clone();
    if url.query().is_some() {
        let kept: Vec<(String, String)> = url
            .query_pairs()
            .filter(|(name, _)| !secret(name))
            .map(|(name, value)| (name.into_owned(), value.into_owned()))
            .collect();
        if kept.is_empty() {
            clean.set_query(None);
        } else {
            clean.query_pairs_mut().clear().extend_pairs(kept);
        }
    }
    // Implicit-flow sign-ins put the token in the fragment.
    if url.fragment().is_some_and(|fragment| ["token=", "code=", "secret="].iter().any(|key| fragment.contains(key))) {
        clean.set_fragment(None);
    }
    clean.to_string()
}

#[cfg(test)]
mod credential_tests {
    #[test]
    fn sign_in_codes_and_tokens_are_removed_but_ordinary_queries_stay() {
        let clean = |text: &str| super::without_credentials(&url::Url::parse(text).unwrap());
        assert_eq!(clean("http://localhost:56336/callback?code=abc&state=xyz"), "http://localhost:56336/callback");
        assert_eq!(clean("https://example.org/search?q=rust+sqlite&page=2&api_key=123"), "https://example.org/search?q=rust+sqlite&page=2");
        assert_eq!(clean("https://app.example/#access_token=abc&expires_in=3600"), "https://app.example/");
        assert_eq!(clean("https://bucket.example/f.pdf?X-Amz-Signature=abc&X-Amz-Date=1"), "https://bucket.example/f.pdf");
        assert_eq!(clean("https://docs.rs/url/latest/url/"), "https://docs.rs/url/latest/url/");
    }
}

pub(crate) fn search_query(url: &Url) -> Option<String> {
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
    let mode = capture_mode(&url, &domain_policies(record)?);
    if mode == DomainMode::Exclude || message["private"].as_bool() != Some(false) {
        return Ok(None);
    }
    let start = message["startedAt"]
        .as_i64()
        .filter(|value| *value > 0)
        .ok_or("Missing timestamp")?;
    if record.capture_discarded(start / 1000)? {
        return Ok(None);
    }
    let dwell = message["dwellMs"]
        .as_u64()
        .ok_or("Missing dwell duration")?;
    let title = field("title").unwrap_or("");
    let query = if mode == DomainMode::Allow {
        search_query(&url)
    } else {
        None
    };
    let raw_url = without_credentials(&url);
    let content = if mode == DomainMode::Metadata {
        format!("{}\nDwell: {dwell} ms", url.host_str().unwrap_or_default())
    } else {
        format!(
            "{}\n{raw_url}\n{title}\nDwell: {dwell} ms",
            query.as_deref().unwrap_or("")
        )
    };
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
