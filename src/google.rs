//! Google Docs, Sheets and Slides: when the user works on one, its text lands in the record.
//!
//! Off until the user turns it on (`--google-consent on`) and connects their own Google account
//! (`--google-connect`). The user brings their own OAuth client (a "Desktop app" client from the
//! Google Cloud console), so no cortexOS server is involved: the app talks to Google directly.
//!
//! - Sign-in is OAuth with PKCE and a loopback redirect on 127.0.0.1. The scope is
//!   `drive.readonly`, the narrowest scope that can export a document's text. Nothing is ever
//!   written to Google.
//! - The refresh token and client secret are kept in the record's settings, sealed with DPAPI on
//!   Windows (usable only by this Windows user on this machine) and readable only by the user
//!   elsewhere (the record directory is 0700). `--google-disconnect` revokes and forgets them.
//! - Which documents? Ones the user actually had open: Google document URLs in browser history,
//!   and window titles ending in "- Google Docs/Sheets/Slides" (looked up by name). Nothing else
//!   in the account is listed or read.
//! - A document is fetched only when its modified time changed since the last sync. Text is
//!   secret-screened before it is stored. Documents the user owns are T1 (each version a new
//!   immutable entry); documents shared with them are T2 activity (a 2 KB excerpt).

use crate::source::SourceResult;
use crate::{Attribution, Entry, Record, Tier};
use regex::Regex;
use rusqlite::{OptionalExtension, params};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SCOPE: &str = "https://www.googleapis.com/auth/drive.readonly";
const MAX_RESPONSE: u64 = 4 << 20;
const MAX_DOCS_PER_SYNC: usize = 20;

/// Where requests go. Tests point these at a local mock; nothing else changes them.
#[derive(Clone)]
pub struct Endpoints {
    pub auth: String,
    pub token: String,
    pub revoke: String,
    pub api: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Endpoints {
            auth: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token: "https://oauth2.googleapis.com/token".into(),
            revoke: "https://oauth2.googleapis.com/revoke".into(),
            api: "https://www.googleapis.com".into(),
        }
    }
}

#[derive(Debug, Default, serde::Serialize)]
pub struct GoogleSync {
    /// Documents seen open in the window.
    pub seen: usize,
    /// Fetched and stored because they changed.
    pub fetched: usize,
    pub unchanged: usize,
    pub failed: Vec<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct GoogleStatus {
    pub consent: bool,
    pub client_configured: bool,
    pub connected: bool,
    pub documents: i64,
    pub last_sync: Option<i64>,
}

static DOC_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"docs\.google\.com/(?:document|spreadsheets|presentation)/(?:u/\d+/)?d/([A-Za-z0-9_-]{20,128})").unwrap()
});
static DOC_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.{1,200}?) - Google (Docs|Sheets|Slides)\b").unwrap());

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

impl Record {
    pub fn google_status(&self) -> SourceResult<GoogleStatus> {
        let (documents, last_sync) = self.read(|db| {
            db.query_row("SELECT count(*), max(synced_at) FROM google_docs", [], |row| Ok((row.get(0)?, row.get(1)?)))
        })?;
        Ok(GoogleStatus {
            consent: self.setting("google_consent")?.as_deref() == Some("on"),
            client_configured: self.setting("google_client_id")?.is_some(),
            connected: self.setting("google_refresh_token")?.is_some(),
            documents,
            last_sync,
        })
    }

    /// The user's own OAuth client ("Desktop app" type). Google treats a desktop client's secret
    /// as not confidential, but it is sealed like the token anyway.
    pub fn google_configure(&self, client_id: &str, client_secret: &str) -> SourceResult<()> {
        if !client_id.ends_with(".apps.googleusercontent.com") || client_secret.is_empty() {
            return Err("Expected a Desktop app client ID (…apps.googleusercontent.com) and its secret".into());
        }
        self.set_setting("google_client_id", client_id)?;
        self.set_setting("google_client_secret", &seal(client_secret.as_bytes())?)?;
        Ok(())
    }

    /// Turning consent off also forgets the token, so nothing can reach Google until the user
    /// connects again.
    pub fn set_google_consent(&self, on: bool) -> SourceResult<()> {
        self.set_setting("google_consent", if on { "on" } else { "off" })?;
        if !on {
            self.delete_setting("google_refresh_token")?;
        }
        Ok(())
    }

    fn google_client(&self) -> SourceResult<(String, String)> {
        if self.setting("google_consent")?.as_deref() != Some("on") {
            return Err("Google is off. Turn it on with --google-consent on.".into());
        }
        let id = self.setting("google_client_id")?.ok_or("Set a client with --google-config CLIENT_ID first")?;
        let secret = self.setting("google_client_secret")?.ok_or("Set a client with --google-config CLIENT_ID first")?;
        Ok((id, String::from_utf8(unseal(&secret)?)?))
    }

    /// Signs in through the browser. `open` is given the consent URL (the command line opens the
    /// default browser with it); the redirect comes back to a one-shot listener on 127.0.0.1.
    pub fn google_connect(&self, endpoints: &Endpoints, open: impl FnOnce(&str)) -> SourceResult<()> {
        let (client_id, client_secret) = self.google_client()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let redirect = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
        let verifier = base64_url(&random::<32>()?);
        let state = base64_url(&random::<16>()?);
        let challenge = base64_url(&sha2::Digest::finalize(<sha2::Sha256 as sha2::Digest>::new_with_prefix(&verifier)));
        let mut url = url::Url::parse(&endpoints.auth)?;
        url.query_pairs_mut()
            .append_pair("client_id", &client_id)
            .append_pair("redirect_uri", &redirect)
            .append_pair("response_type", "code")
            .append_pair("scope", SCOPE)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &state)
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent");
        open(url.as_str());
        let code = wait_for_code(&listener, &state, Duration::from_secs(300))?;
        let token = post_form(&endpoints.token, &[
            ("code", code.as_str()),
            ("client_id", &client_id),
            ("client_secret", &client_secret),
            ("redirect_uri", &redirect),
            ("grant_type", "authorization_code"),
            ("code_verifier", &verifier),
        ])?;
        let refresh = token["refresh_token"].as_str().ok_or("Google did not return a refresh token")?;
        self.set_setting("google_refresh_token", &seal(refresh.as_bytes())?)?;
        Ok(())
    }

    /// Revokes the token at Google (best effort) and forgets it.
    pub fn google_disconnect(&self, endpoints: &Endpoints) -> SourceResult<()> {
        if let Some(sealed) = self.setting("google_refresh_token")? {
            if let Ok(token) = unseal(&sealed).map(|t| String::from_utf8_lossy(&t).into_owned()) {
                let _ = post_form(&endpoints.revoke, &[("token", &token)]);
            }
        }
        self.delete_setting("google_refresh_token")
    }

    fn google_access_token(&self, endpoints: &Endpoints) -> SourceResult<String> {
        let (client_id, client_secret) = self.google_client()?;
        let sealed = self.setting("google_refresh_token")?.ok_or("Not connected. Run --google-connect.")?;
        let refresh = String::from_utf8(unseal(&sealed)?)?;
        let token = post_form(&endpoints.token, &[
            ("refresh_token", refresh.as_str()),
            ("client_id", &client_id),
            ("client_secret", &client_secret),
            ("grant_type", "refresh_token"),
        ])?;
        Ok(token["access_token"].as_str().ok_or("Google did not return an access token")?.to_owned())
    }

    /// Google documents the user had open since `since`: (IDs from URLs, names from titles).
    fn google_documents_seen(&self, since: i64) -> SourceResult<(Vec<String>, Vec<String>)> {
        Ok(self.read(|db| {
            let mut ids = Vec::new();
            let mut urls = db.prepare(
                "SELECT CAST(content AS TEXT) FROM entries WHERE source = 'browser-history' AND occurred_at >= ?1
                 AND content LIKE '%docs.google.com/%' AND tombstoned = 0 ORDER BY occurred_at DESC LIMIT 200",
            )?;
            for content in urls.query_map([since], |row| row.get::<_, String>(0))? {
                for capture in DOC_URL.captures_iter(&content?) {
                    let id = capture[1].to_owned();
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
            }
            let mut names = Vec::new();
            let mut titles = db.prepare(
                "SELECT DISTINCT t.value FROM moments m, json_each(m.titles_json) t
                 WHERE m.start >= ?1 AND t.value LIKE '% - Google %' ORDER BY m.start DESC LIMIT 200",
            )?;
            for title in titles.query_map([since - since.rem_euclid(300)], |row| row.get::<_, String>(0))? {
                if let Some(capture) = DOC_TITLE.captures(&title?) {
                    let name = capture[1].trim().to_owned();
                    if !name.is_empty() && !names.contains(&name) {
                        names.push(name);
                    }
                }
            }
            Ok((ids, names))
        })?)
    }

    /// Fetches the documents the user worked on since `since` whose content changed.
    pub fn google_sync(&self, endpoints: &Endpoints, since: i64) -> SourceResult<GoogleSync> {
        let mut report = GoogleSync::default();
        if self.source_paused("google-docs")? {
            return Ok(report);
        }
        let (mut ids, names) = self.google_documents_seen(since)?;
        if ids.is_empty() && names.is_empty() {
            return Ok(report);
        }
        let token = self.google_access_token(endpoints)?;
        for name in names {
            match find_by_name(endpoints, &token, &name) {
                Ok(Some(id)) if !ids.contains(&id) => ids.push(id),
                Ok(_) => {}
                Err(error) => report.failed.push(format!("{name}: {error}")),
            }
        }
        ids.truncate(MAX_DOCS_PER_SYNC);
        report.seen = ids.len();
        for id in ids {
            match self.google_sync_one(endpoints, &token, &id) {
                Ok(true) => report.fetched += 1,
                Ok(false) => report.unchanged += 1,
                Err(error) => report.failed.push(format!("{id}: {error}")),
            }
        }
        Ok(report)
    }

    fn google_sync_one(&self, endpoints: &Endpoints, token: &str, id: &str) -> SourceResult<bool> {
        let file = get_json(
            &format!("{}/drive/v3/files/{id}", endpoints.api),
            token,
            &[("fields", "id,name,mimeType,modifiedTime,ownedByMe,webViewLink"), ("supportsAllDrives", "true")],
        )?;
        let modified = file["modifiedTime"].as_str().unwrap_or_default().to_owned();
        let known: Option<String> = self.read(|db| {
            db.query_row("SELECT modified_time FROM google_docs WHERE file_id = ?1", [id], |row| row.get(0)).optional()
        })?;
        if known.as_deref() == Some(modified.as_str()) {
            return Ok(false);
        }
        let export = match file["mimeType"].as_str().unwrap_or_default() {
            "application/vnd.google-apps.document" | "application/vnd.google-apps.presentation" => "text/plain",
            "application/vnd.google-apps.spreadsheet" => "text/csv",
            other => return Err(format!("not a Google document ({other})").into()),
        };
        let text = get_text(&format!("{}/drive/v3/files/{id}/export", endpoints.api), token, &[("mimeType", export)])?;
        let name = file["name"].as_str().unwrap_or("Untitled");
        let link = file["webViewLink"].as_str().unwrap_or_default();
        let occurred_at = parse_rfc3339(&modified).unwrap_or_else(now);
        if self.capture_discarded(occurred_at)? {
            return Ok(false);
        }
        let content = format!("# {name}\n{link}\n\n{}", crate::secret_screen::mask(text.trim()));
        let owned = file["ownedByMe"].as_bool().unwrap_or(false);
        let ids = self.import(&[Entry {
            source: "google-docs",
            source_ref: id,
            kind: "document",
            default_tier: if owned { Tier::Authored } else { Tier::Activity },
            attribution: Attribution { domain: Some("docs.google.com"), window_title: Some(name), ..Default::default() },
            occurred_at,
            content: &content,
        }])?;
        let writer = self.writer.lock().unwrap();
        writer.execute(
            "INSERT INTO google_docs (file_id, name, mime_type, modified_time, entry_id, synced_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(file_id) DO UPDATE SET name = excluded.name, mime_type = excluded.mime_type,
                modified_time = excluded.modified_time, entry_id = excluded.entry_id, synced_at = excluded.synced_at",
            params![id, name, file["mimeType"].as_str(), modified, ids.first(), now()],
        )?;
        Ok(true)
    }
}

/// Waits for the browser's redirect and returns the authorization code.
fn wait_for_code(listener: &TcpListener, state: &str, timeout: Duration) -> SourceResult<String> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + timeout;
    loop {
        let (mut stream, _) = match listener.accept() {
            Ok(connection) => connection,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() > deadline {
                    return Err("Timed out waiting for Google sign-in".into());
                }
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut line = String::new();
        BufReader::new((&stream).take(8192)).read_line(&mut line)?;
        let target = line.split_whitespace().nth(1).unwrap_or("/");
        let url = url::Url::parse(&format!("http://127.0.0.1{target}"))?;
        let query: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        let (status, body, result) = match (query.get("state"), query.get("code"), query.get("error")) {
            (Some(got), Some(code), _) if got == state => ("200 OK", "Connected. You can close this tab.", Some(Ok(code.clone()))),
            (Some(got), _, Some(error)) if got == state => {
                ("200 OK", "Google sign-in was cancelled.", Some(Err(format!("Google sign-in failed: {error}"))))
            }
            // Favicon requests and anything without our state are ignored.
            _ => ("404 Not Found", "", None),
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        match result {
            Some(Ok(code)) => return Ok(code),
            Some(Err(error)) => return Err(error.into()),
            None => {}
        }
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(30)).user_agent("cortexos").build()
}

fn read_body(response: ureq::Response) -> SourceResult<String> {
    let mut body = Vec::new();
    response.into_reader().take(MAX_RESPONSE + 1).read_to_end(&mut body)?;
    if body.len() as u64 > MAX_RESPONSE {
        return Err("Google response too large".into());
    }
    Ok(String::from_utf8_lossy(&body).into_owned())
}

fn checked(result: Result<ureq::Response, ureq::Error>) -> SourceResult<String> {
    match result {
        Ok(response) => read_body(response),
        Err(ureq::Error::Status(code, response)) => {
            let body = read_body(response).unwrap_or_default();
            let message: Value = serde_json::from_str(&body).unwrap_or_default();
            let detail = message["error_description"].as_str()
                .or(message["error"]["message"].as_str())
                .or(message["error"].as_str())
                .unwrap_or("");
            Err(format!("Google answered {code} {detail}").into())
        }
        Err(error) => Err(error.to_string().into()),
    }
}

fn post_form(url: &str, form: &[(&str, &str)]) -> SourceResult<Value> {
    Ok(serde_json::from_str(&checked(agent().post(url).send_form(form))?)?)
}

fn get_text(url: &str, token: &str, query: &[(&str, &str)]) -> SourceResult<String> {
    let mut request = agent().get(url).set("Authorization", &format!("Bearer {token}"));
    for (key, value) in query {
        request = request.query(key, value);
    }
    checked(request.call())
}

fn get_json(url: &str, token: &str, query: &[(&str, &str)]) -> SourceResult<Value> {
    Ok(serde_json::from_str(&get_text(url, token, query)?)?)
}

fn find_by_name(endpoints: &Endpoints, token: &str, name: &str) -> SourceResult<Option<String>> {
    let escaped = name.replace('\\', "\\\\").replace('\'', "\\'");
    let query = format!(
        "name = '{escaped}' and trashed = false and (mimeType = 'application/vnd.google-apps.document' \
         or mimeType = 'application/vnd.google-apps.spreadsheet' or mimeType = 'application/vnd.google-apps.presentation')"
    );
    let found = get_json(
        &format!("{}/drive/v3/files", endpoints.api),
        token,
        &[("q", &query), ("orderBy", "viewedByMeTime desc"), ("pageSize", "1"), ("fields", "files(id)")],
    )?;
    Ok(found["files"][0]["id"].as_str().map(str::to_owned))
}

fn random<const N: usize>() -> SourceResult<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(std::io::Error::other)?;
    Ok(bytes)
}

fn base64_url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..chunk.len() + 1 {
            out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// "2026-12-06T10:15:30.123Z" to Unix seconds.
fn parse_rfc3339(text: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if !text.ends_with('Z') || !(1..=12).contains(&month) {
        return None;
    }
    // Days from civil (Howard Hinnant).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// Seals a secret for storage: DPAPI on Windows (bound to this user on this machine). Elsewhere
/// the record directory's 0700 permissions are the protection, as for the record itself.
pub(crate) fn seal(secret: &[u8]) -> SourceResult<String> {
    #[cfg(windows)]
    {
        Ok(format!("dpapi:{}", hex(&dpapi(secret, true)?)))
    }
    #[cfg(not(windows))]
    {
        Ok(format!("plain:{}", hex(secret)))
    }
}

pub(crate) fn unseal(stored: &str) -> SourceResult<Vec<u8>> {
    if let Some(sealed) = stored.strip_prefix("dpapi:") {
        #[cfg(windows)]
        return dpapi(&unhex(sealed)?, false);
        #[cfg(not(windows))]
        return Err(format!("This secret was sealed on Windows ({} bytes); connect again here", sealed.len() / 2).into());
    }
    unhex(stored.strip_prefix("plain:").ok_or("Unknown secret format")?)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> SourceResult<Vec<u8>> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2).ok_or("Bad secret")?, 16).map_err(Into::into))
        .collect()
}

#[cfg(windows)]
fn dpapi(input: &[u8], protect: bool) -> SourceResult<Vec<u8>> {
    use windows_sys::Win32::Foundation::{HLOCAL, LocalFree};
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    let blob = CRYPT_INTEGER_BLOB { cbData: input.len() as u32, pbData: input.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: the input blob borrows `input` for the call; Windows allocates the output, which is
    // copied and then released with LocalFree.
    unsafe {
        let ok = if protect {
            CryptProtectData(&blob, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&blob, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as HLOCAL);
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream;
    use std::sync::{Arc, Mutex};

    /// A tiny local stand-in for Google's token and Drive endpoints. Records every request line.
    fn mock(routes: Vec<(&'static str, &'static str)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = log.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    head.push_str(&line);
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let request = head.lines().next().unwrap().to_owned();
                seen.lock().unwrap().push(format!("{request} {}", String::from_utf8_lossy(&body)));
                let path = request.split_whitespace().nth(1).unwrap();
                let reply = routes.iter().find(|(prefix, _)| path.starts_with(prefix)).map(|(_, reply)| *reply);
                let (status, reply) = match reply {
                    Some(reply) => ("200 OK", reply),
                    None => ("404 Not Found", r#"{"error":{"message":"no route"}}"#),
                };
                write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
            }
        });
        (base, log)
    }

    fn endpoints(base: &str) -> Endpoints {
        Endpoints {
            auth: format!("{base}/auth"),
            token: format!("{base}/token"),
            revoke: format!("{base}/revoke"),
            api: base.to_owned(),
        }
    }

    #[test]
    fn nothing_connects_without_consent_and_sign_in_uses_pkce() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let (base, log) = mock(vec![("/token", r#"{"access_token":"at","refresh_token":"rt-secret","expires_in":3600}"#)]);
        let endpoints = endpoints(&base);
        record.google_configure("123-abc.apps.googleusercontent.com", "client-secret").unwrap();
        assert!(record.google_connect(&endpoints, |_| panic!("no browser without consent")).is_err());
        assert!(log.lock().unwrap().is_empty());

        record.set_google_consent(true).unwrap();
        record
            .google_connect(&endpoints, |url| {
                let url = url::Url::parse(url).unwrap();
                let query: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
                assert_eq!(query["scope"], SCOPE);
                assert_eq!(query["code_challenge_method"], "S256");
                let redirect = format!("{}/?state={}&code=the-code", query["redirect_uri"], query["state"]);
                std::thread::spawn(move || {
                    let url = url::Url::parse(&redirect).unwrap();
                    let mut stream = TcpStream::connect((url.host_str().unwrap(), url.port().unwrap())).unwrap();
                    // A stray favicon request first, as browsers send.
                    write!(stream, "GET /favicon.ico HTTP/1.1\r\n\r\n").unwrap();
                    let mut stream = TcpStream::connect((url.host_str().unwrap(), url.port().unwrap())).unwrap();
                    write!(stream, "GET /?{} HTTP/1.1\r\nHost: x\r\n\r\n", url.query().unwrap()).unwrap();
                    let mut reply = String::new();
                    stream.read_to_string(&mut reply).unwrap();
                    assert!(reply.contains("Connected"));
                });
            })
            .unwrap();
        let exchange = log.lock().unwrap()[0].clone();
        assert!(exchange.contains("code=the-code") && exchange.contains("code_verifier="));
        let stored = record.setting("google_refresh_token").unwrap().unwrap();
        assert!(!stored.contains(&hex(b"rt-secret")) || cfg!(not(windows)), "sealed with DPAPI on Windows");
        assert_eq!(unseal(&stored).unwrap(), b"rt-secret");

        // Turning consent off forgets the token.
        record.set_google_consent(false).unwrap();
        assert!(!record.google_status().unwrap().connected);
    }

    #[test]
    fn syncs_documents_seen_in_the_browser_and_in_window_titles_once_per_change() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let (base, log) = mock(vec![
            ("/token", r#"{"access_token":"at","refresh_token":"rt"}"#),
            ("/drive/v3/files/DOCID000000000000000001/export", "Harbour plan\r\nThe API key is AKIAABCDEFGHIJKLMNOP and the date is Friday."),
            ("/drive/v3/files/DOCID000000000000000001", r#"{"id":"DOCID000000000000000001","name":"Harbour plan","mimeType":"application/vnd.google-apps.document","modifiedTime":"2026-12-06T10:00:00.000Z","ownedByMe":true,"webViewLink":"https://docs.google.com/document/d/DOCID000000000000000001/edit"}"#),
            ("/drive/v3/files/SHEET00000000000000000002/export", "a,b\n1,2"),
            ("/drive/v3/files/SHEET00000000000000000002", r#"{"id":"SHEET00000000000000000002","name":"Budget","mimeType":"application/vnd.google-apps.spreadsheet","modifiedTime":"2026-12-06T09:00:00Z","ownedByMe":false}"#),
            ("/drive/v3/files?", r#"{"files":[{"id":"SHEET00000000000000000002"}]}"#),
        ]);
        let endpoints = endpoints(&base);
        record.google_configure("123-abc.apps.googleusercontent.com", "client-secret").unwrap();
        record.set_google_consent(true).unwrap();
        record.set_setting("google_refresh_token", &seal(b"rt").unwrap()).unwrap();

        // Nothing seen: nothing is asked of Google, not even a token.
        assert_eq!(record.google_sync(&endpoints, 0).unwrap().seen, 0);
        assert!(log.lock().unwrap().is_empty());

        record
            .import(&[Entry {
                source: "browser-history",
                source_ref: "visit#1",
                kind: "visit",
                default_tier: Tier::Activity,
                attribution: Attribution::default(),
                occurred_at: 1_796_550_000,
                content: "https://docs.google.com/document/d/DOCID000000000000000001/edit\nHarbour plan - Google Docs",
            }])
            .unwrap();
        record
            .write_moment(&crate::Moment {
                start: 1_796_550_000,
                dominant_app: "chrome",
                dominant_title: "Budget - Google Sheets - Google Chrome",
                titles: &["Budget - Google Sheets - Google Chrome"],
                clipboard_digest: None,
                screenshot_ids: &[],
                keystrokes: 0,
                idle_seconds: 0,
                apps: &[],
                attribution: Attribution::default(),
            })
            .unwrap();

        let report = record.google_sync(&endpoints, 1_796_549_000).unwrap();
        assert_eq!((report.seen, report.fetched, report.unchanged), (2, 2, 0), "{:?}", report.failed);
        let (tier, content): (u8, String) = record
            .read(|db| db.query_row("SELECT tier, CAST(content AS TEXT) FROM entries WHERE source = 'google-docs' AND source_ref = 'DOCID000000000000000001'", [], |row| Ok((row.get(0)?, row.get(1)?))))
            .unwrap();
        assert_eq!(tier, Tier::Authored as u8);
        assert!(content.starts_with("# Harbour plan\nhttps://docs.google.com/document/d/"));
        assert!(!content.contains("AKIAABCDEFGHIJKLMNOP"), "secrets are masked");
        let shared: u8 = record
            .read(|db| db.query_row("SELECT tier FROM entries WHERE source_ref = 'SHEET00000000000000000002'", [], |row| row.get(0)))
            .unwrap();
        assert_eq!(shared, Tier::Activity as u8, "shared documents are activity, not the user's writing");

        // Same modified times: metadata only, no export.
        let before = log.lock().unwrap().len();
        let report = record.google_sync(&endpoints, 1_796_549_000).unwrap();
        assert_eq!((report.fetched, report.unchanged), (0, 2));
        assert!(log.lock().unwrap()[before..].iter().all(|line| !line.contains("/export")));

        // Pausing the source stops it before any request.
        record.set_source_paused("google-docs", true).unwrap();
        let before = log.lock().unwrap().len();
        assert_eq!(record.google_sync(&endpoints, 0).unwrap().seen, 0);
        assert_eq!(log.lock().unwrap().len(), before);
    }

    #[test]
    fn helpers() {
        assert_eq!(base64_url(b"\xfb\xff"), "-_8");
        assert_eq!(base64_url(b"hello"), "aGVsbG8");
        assert_eq!(parse_rfc3339("1970-01-02T00:00:01Z"), Some(86_401));
        assert_eq!(parse_rfc3339("2026-12-06T10:00:00.000Z"), Some(1_796_551_200));
        assert_eq!(unhex(&hex(b"\x00\xffab")).unwrap(), b"\x00\xffab");
        assert_eq!(&DOC_TITLE.captures("Q3 notes - Google Docs - Google Chrome").unwrap()[1], "Q3 notes");
        assert_eq!(&DOC_URL.captures("https://docs.google.com/spreadsheets/u/1/d/abcdefghijklmnopqrstuv/edit").unwrap()[1], "abcdefghijklmnopqrstuv");
    }
}
