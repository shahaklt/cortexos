//! File-based sources: email (.eml, .mbox), calendars (.ics), voice memos (audio with a sidecar
//! transcript or a local Whisper) and, on Windows, the notification database. All read-only;
//! nothing here opens a network connection.
//!
//! Tiers follow the outline: mail the user sent and voice memos are authored (T1); received mail,
//! calendar events and notifications are context (T2), stored as masked metadata. Received mail
//! bodies are never stored.

use crate::source::SourceResult;
use crate::{Attribution, Entry, Record, Tier};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Serialize)]
pub struct SourceImport {
    pub files: u64,
    pub authored: u64,
    pub context: u64,
    pub skipped: u64,
}

// ---------- MIME helpers ----------

pub(crate) fn base64_decode(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut buffer, mut bits) = (0u32, 0u32);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    out
}

fn quoted_printable(text: &str, underscores: bool) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'=' if index + 2 < bytes.len() + 1 && bytes.get(index + 1) == Some(&b'\r') => index += 3,
            b'=' if bytes.get(index + 1) == Some(&b'\n') => index += 2,
            b'=' if index + 2 < bytes.len() => {
                match u8::from_str_radix(&text[index + 1..index + 3], 16) {
                    Ok(value) => out.push(value),
                    Err(_) => out.extend_from_slice(&bytes[index..index + 3]),
                }
                index += 3;
            }
            b'_' if underscores => {
                out.push(b' ');
                index += 1;
            }
            other => {
                out.push(other);
                index += 1;
            }
        }
    }
    out
}

fn charset_text(bytes: &[u8], charset: &str) -> String {
    if charset.eq_ignore_ascii_case("iso-8859-1") || charset.eq_ignore_ascii_case("latin1") || charset.eq_ignore_ascii_case("windows-1252") {
        if std::str::from_utf8(bytes).is_err() {
            return bytes.iter().map(|&byte| byte as char).collect();
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// RFC 2047 encoded words, e.g. =?utf-8?Q?Caf=C3=A9?= and =?UTF-8?B?...?=.
pub(crate) fn decode_words(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find("=?") {
        let after = &rest[start + 2..];
        let parts: Vec<&str> = after.splitn(3, '?').collect();
        let Some(end) = parts.get(2).and_then(|tail| tail.find("?=")) else { break };
        let (charset, encoding, encoded) = (parts[0], parts[1], &parts[2][..end]);
        let before = &rest[..start];
        // Whitespace between two encoded words is not part of the text.
        if !(before.trim().is_empty() && !out.is_empty()) {
            out.push_str(before);
        }
        let bytes = if encoding.eq_ignore_ascii_case("b") { base64_decode(encoded) } else { quoted_printable(encoded, true) };
        out.push_str(&charset_text(&bytes, charset));
        rest = &parts[2][end + 2..];
    }
    out.push_str(rest);
    out
}

struct Message {
    headers: Vec<(String, String)>,
    body: String,
}

impl Message {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }
}

fn split_headers(raw: &str) -> (Vec<(String, String)>, &str) {
    let (head, body) = match raw.find("\r\n\r\n").map(|at| (at, 4)).or_else(|| raw.find("\n\n").map(|at| (at, 2))) {
        Some((at, gap)) => (&raw[..at], &raw[at + gap..]),
        None => (raw, ""),
    };
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in head.lines() {
        if line.starts_with([' ', '\t']) {
            if let Some(last) = headers.last_mut() {
                last.1.push(' ');
                last.1.push_str(line.trim());
            }
        } else if let Some((key, value)) = line.split_once(':') {
            headers.push((key.trim().to_owned(), value.trim().to_owned()));
        }
    }
    (headers, body)
}

fn parameter(value: &str, name: &str) -> Option<String> {
    value.split(';').skip(1).find_map(|part| {
        let (key, raw) = part.split_once('=')?;
        key.trim().eq_ignore_ascii_case(name).then(|| raw.trim().trim_matches('"').to_owned())
    })
}

/// The best plain-text body: the first text/plain part, else text/html with tags removed.
fn text_body(headers: &[(String, String)], body: &str, depth: usize) -> Option<String> {
    let find = |name: &str| headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str());
    let content_type = find("Content-Type").unwrap_or("text/plain");
    let lower = content_type.to_ascii_lowercase();
    if lower.starts_with("multipart/") && depth < 6 {
        let boundary = parameter(content_type, "boundary")?;
        let marker = format!("--{boundary}");
        let mut html = None;
        for part in body.split(&marker).skip(1) {
            if part.starts_with("--") {
                break;
            }
            let (part_headers, part_body) = split_headers(part.trim_start_matches(['\r', '\n']));
            let part_type = part_headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("Content-Type"))
                .map(|(_, value)| value.to_ascii_lowercase())
                .unwrap_or_else(|| "text/plain".into());
            if part_type.starts_with("text/plain") || part_type.starts_with("multipart/") {
                if let Some(text) = text_body(&part_headers, part_body, depth + 1) {
                    return Some(text);
                }
            } else if part_type.starts_with("text/html") && html.is_none() {
                html = text_body(&part_headers, part_body, depth + 1);
            }
        }
        return html;
    }
    if !(lower.starts_with("text/plain") || lower.starts_with("text/html")) {
        return None;
    }
    let encoding = find("Content-Transfer-Encoding").unwrap_or("7bit").to_ascii_lowercase();
    let bytes = match encoding.as_str() {
        "base64" => base64_decode(body),
        "quoted-printable" => quoted_printable(body, false),
        _ => body.as_bytes().to_vec(),
    };
    let text = charset_text(&bytes, &parameter(content_type, "charset").unwrap_or_else(|| "utf-8".into()));
    Some(if lower.starts_with("text/html") { strip_tags(&text) } else { text })
}

fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in html.chars() {
        match c {
            '<' => inside = true,
            '>' => {
                inside = false;
                out.push(' ');
            }
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_message(raw: &str) -> Message {
    let (headers, body) = split_headers(raw);
    let body = text_body(&headers, body, 0).unwrap_or_default();
    // Drop quoted replies: the user's words are what they wrote above the quote.
    let body = body
        .lines()
        .take_while(|line| !(line.starts_with("On ") && line.trim_end().ends_with("wrote:")))
        .filter(|line| !line.starts_with('>'))
        .collect::<Vec<_>>()
        .join("\n");
    let headers = headers.into_iter().map(|(key, value)| (key, decode_words(&value))).collect();
    Message { headers, body: body.trim().to_owned() }
}

fn address(value: &str) -> String {
    let value = value.trim();
    match (value.rfind('<'), value.rfind('>')) {
        (Some(start), Some(end)) if end > start => value[start + 1..end].trim().to_ascii_lowercase(),
        _ => value.trim_matches('"').to_ascii_lowercase(),
    }
}

/// RFC 2822 date to unix seconds: "Thu, 3 Dec 2026 10:15:00 +0100".
pub(crate) fn mail_date(value: &str) -> Option<i64> {
    let months = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let fields: Vec<&str> = value.split(|c: char| c.is_whitespace() || c == ',').filter(|f| !f.is_empty()).collect();
    let start = usize::from(fields.first().is_some_and(|f| f.chars().all(char::is_alphabetic)));
    let day: i64 = fields.get(start)?.parse().ok()?;
    let month = months.iter().position(|m| fields.get(start + 1).is_some_and(|f| f.to_ascii_lowercase().starts_with(m)))? as i64 + 1;
    let year: i64 = fields.get(start + 2)?.parse().ok()?;
    let time: Vec<i64> = fields.get(start + 3)?.split(':').filter_map(|part| part.parse().ok()).collect();
    let zone = fields.get(start + 4).copied().unwrap_or("+0000");
    let iso = format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", time.first()?, time.get(1)?, time.get(2).unwrap_or(&0));
    let mut seconds = crate::ai_chats::parse_time(&iso)?;
    if let (Some(sign), Ok(offset)) = (zone.chars().next(), zone.get(1..5).unwrap_or("0000").parse::<i64>()) {
        let delta = (offset / 100) * 3600 + (offset % 100) * 60;
        if sign == '+' { seconds -= delta } else if sign == '-' { seconds += delta }
    }
    Some(seconds)
}

// ---------- calendar ----------

/// iCalendar DTSTART/DTEND values: 20261203T101500Z, 20261203T101500 (local, read as UTC), 20261203.
pub(crate) fn ics_time(value: &str) -> Option<i64> {
    let digits: String = value.chars().filter(char::is_ascii_digit).collect();
    let iso = match digits.len() {
        8 => format!("{}-{}-{}T00:00:00Z", &digits[0..4], &digits[4..6], &digits[6..8]),
        14 => format!("{}-{}-{}T{}:{}:{}Z", &digits[0..4], &digits[4..6], &digits[6..8], &digits[8..10], &digits[10..12], &digits[12..14]),
        _ => return None,
    };
    crate::ai_chats::parse_time(&iso)
}

struct Event {
    uid: String,
    summary: String,
    location: String,
    start: i64,
    end: Option<i64>,
}

fn parse_ics(text: &str) -> Vec<Event> {
    // Unfold continuation lines first.
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.starts_with([' ', '\t']) {
            if let Some(last) = lines.last_mut() {
                last.push_str(&line[1..]);
            }
        } else {
            lines.push(line.to_owned());
        }
    }
    let mut events = Vec::new();
    let mut current: Option<(String, String, String, Option<i64>, Option<i64>)> = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { continue };
        let key = name.split(';').next().unwrap_or_default().to_ascii_uppercase();
        let value = value.replace("\\,", ",").replace("\\n", " ").replace("\\;", ";");
        match (key.as_str(), value.as_str()) {
            ("BEGIN", "VEVENT") => current = Some(Default::default()),
            ("END", "VEVENT") => {
                if let Some((uid, summary, location, Some(start), end)) = current.take() {
                    events.push(Event { uid, summary, location, start, end });
                }
            }
            ("UID", _) => current.iter_mut().for_each(|event| event.0 = value.clone()),
            ("SUMMARY", _) => current.iter_mut().for_each(|event| event.1 = value.clone()),
            ("LOCATION", _) => current.iter_mut().for_each(|event| event.2 = value.clone()),
            ("DTSTART", _) => current.iter_mut().for_each(|event| event.3 = ics_time(&value)),
            ("DTEND", _) => current.iter_mut().for_each(|event| event.4 = ics_time(&value)),
            _ => {}
        }
    }
    events
}

// ---------- importers ----------

fn walk(paths: &[PathBuf], keep: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack: Vec<PathBuf> = paths.to_vec();
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            if let Ok(items) = std::fs::read_dir(&path) {
                stack.extend(items.filter_map(|item| item.ok().map(|item| item.path())));
            }
        } else if keep(&path) {
            files.push(path);
        }
    }
    files.sort();
    files
}

fn extension(path: &Path) -> String {
    path.extension().and_then(|ext| ext.to_str()).unwrap_or_default().to_ascii_lowercase()
}

impl Record {
    /// Store raw RFC 822 messages that the user sent (an IMAP Sent folder): T1, body kept.
    pub(crate) fn import_sent_messages(&self, raws: &[(String, String)]) -> SourceResult<u64> {
        if self.source_paused("email")? {
            return Ok(0);
        }
        let mut stored = 0;
        for (reference, raw) in raws {
            let message = parse_message(raw);
            let subject = message.header("Subject").unwrap_or("(no subject)");
            let content = crate::secret_screen::mask(&format!(
                "To: {}\nSubject: {subject}\n\n{}",
                message.header("To").unwrap_or_default(),
                message.body
            ))
            .into_owned();
            let reference = message.header("Message-ID").map_or_else(|| format!("sent:{reference}"), |id| format!("sent:{id}"));
            let from = address(message.header("From").unwrap_or_default());
            self.import(&[Entry {
                source: "email",
                source_ref: &reference,
                kind: "sent-email",
                default_tier: Tier::Authored,
                attribution: Attribution { domain: from.split('@').nth(1), ..Attribution::default() },
                occurred_at: message.header("Date").and_then(mail_date).unwrap_or(0),
                content: &content,
            }])?;
            stored += 1;
        }
        Ok(stored)
    }

    /// Mail from `.eml` files and `.mbox` archives. Messages from one of `me` are sent mail (T1,
    /// body kept); everything else is received mail, kept as masked sender and subject only (T2).
    /// Message-ID identifies a message, so re-import never duplicates.
    pub fn import_email(&self, paths: &[PathBuf], me: &[String]) -> SourceResult<SourceImport> {
        if self.source_paused("email")? {
            return Ok(SourceImport::default());
        }
        let me: Vec<String> = me.iter().map(|address| address.trim().to_ascii_lowercase()).collect();
        let mut report = SourceImport::default();
        for file in walk(paths, &|path| matches!(extension(path).as_str(), "eml" | "mbox" | "mbx")) {
            report.files += 1;
            let Ok(bytes) = std::fs::read(&file) else {
                report.skipped += 1;
                continue;
            };
            let text = String::from_utf8_lossy(&bytes);
            let raws: Vec<&str> = if extension(&file) == "eml" {
                vec![&text]
            } else {
                // mbox: messages start with a "From " line at the start of a line.
                text.split("\nFrom ").map(|chunk| chunk.split_once('\n').map_or("", |(_, rest)| rest)).filter(|raw| !raw.trim().is_empty()).collect()
            };
            for raw in raws {
                let message = parse_message(raw);
                let from = address(message.header("From").unwrap_or_default());
                let subject = message.header("Subject").unwrap_or("(no subject)").to_owned();
                let id = message.header("Message-ID").map(str::to_owned).unwrap_or_else(|| {
                    format!("{}|{}|{}", from, subject, message.header("Date").unwrap_or_default())
                });
                let at = message.header("Date").and_then(mail_date).unwrap_or(0);
                let sent = !from.is_empty() && me.contains(&from);
                let content = if sent {
                    format!(
                        "To: {}\nSubject: {subject}\n\n{}",
                        message.header("To").unwrap_or_default(),
                        message.body
                    )
                } else {
                    format!("From: {from}\nSubject: {subject}")
                };
                let content = crate::secret_screen::mask(&content).into_owned();
                let reference = format!("{}:{id}", if sent { "sent" } else { "received" });
                self.import(&[Entry {
                    source: "email",
                    source_ref: &reference,
                    kind: if sent { "sent-email" } else { "received-email" },
                    default_tier: if sent { Tier::Authored } else { Tier::Activity },
                    attribution: Attribution { domain: from.split('@').nth(1), ..Attribution::default() },
                    occurred_at: at,
                    content: &content,
                }])?;
                if sent { report.authored += 1 } else { report.context += 1 }
            }
        }
        Ok(report)
    }

    /// Events from `.ics` calendars as read-only T2 context, one per UID and start.
    pub fn import_calendar(&self, paths: &[PathBuf]) -> SourceResult<SourceImport> {
        if self.source_paused("calendar")? {
            return Ok(SourceImport::default());
        }
        let mut report = SourceImport::default();
        for file in walk(paths, &|path| extension(path) == "ics") {
            report.files += 1;
            let Ok(text) = std::fs::read_to_string(&file) else {
                report.skipped += 1;
                continue;
            };
            for event in parse_ics(&text) {
                let minutes = event.end.map(|end| (end - event.start).max(0) / 60);
                let content = crate::secret_screen::mask(&format!(
                    "{}{}{}",
                    if event.summary.is_empty() { "(untitled event)" } else { &event.summary },
                    if event.location.is_empty() { String::new() } else { format!("\nAt {}", event.location) },
                    minutes.map(|m| format!("\n{m} minutes")).unwrap_or_default()
                ))
                .into_owned();
                let reference = format!("{}@{}", event.uid, event.start);
                self.import(&[Entry {
                    source: "calendar",
                    source_ref: &reference,
                    kind: "calendar-event",
                    default_tier: Tier::Activity,
                    attribution: Attribution::default(),
                    occurred_at: event.start,
                    content: &content,
                }])?;
                report.context += 1;
            }
        }
        Ok(report)
    }

    /// Voice memos: one T1 entry per audio file. The transcript comes from a sidecar (.txt, .vtt,
    /// .srt next to the audio) or, if installed, a local Whisper (`whisper-cli`); otherwise the
    /// memo is recorded by name and length only. Audio stays where it is; nothing is uploaded.
    pub fn import_voice_memos(&self, paths: &[PathBuf]) -> SourceResult<SourceImport> {
        if self.source_paused("voice-memo")? {
            return Ok(SourceImport::default());
        }
        let mut report = SourceImport::default();
        let audio = |path: &Path| matches!(extension(path).as_str(), "m4a" | "wav" | "mp3" | "ogg" | "opus" | "flac" | "aac" | "wma");
        for file in walk(paths, &audio) {
            report.files += 1;
            let transcript = ["txt", "vtt", "srt"]
                .iter()
                .find_map(|ext| std::fs::read_to_string(file.with_extension(ext)).ok())
                .map(|text| clean_subtitles(&text))
                .or_else(|| whisper(&file));
            let name = file.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
            let modified = std::fs::metadata(&file)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |age| age.as_secs() as i64);
            let bytes = std::fs::metadata(&file).map(|meta| meta.len()).unwrap_or(0);
            let content = match &transcript {
                Some(text) if !text.trim().is_empty() => format!("Voice memo: {name}\n\n{}", text.trim()),
                _ => format!("Voice memo: {name}\n\n(no transcript; {} KB of audio at {})", bytes / 1024, file.display()),
            };
            let content = crate::secret_screen::mask(&content).into_owned();
            let origin = file.display().to_string();
            self.import(&[Entry {
                source: "voice-memo",
                source_ref: &origin,
                kind: "voice-memo",
                default_tier: Tier::Authored,
                attribution: Attribution { file: Some(&file), ..Attribution::default() },
                occurred_at: modified,
                content: &content,
            }])?;
            report.authored += 1;
        }
        Ok(report)
    }
}

/// Text elements of a toast payload: <text>...</text>, entities decoded.
pub(crate) fn toast_texts(payload: &str) -> Vec<String> {
    let mut texts = Vec::new();
    let mut rest = payload;
    while let Some(open) = rest.find("<text") {
        let after = &rest[open..];
        let Some(start) = after.find('>') else { break };
        if after[..start].ends_with('/') {
            rest = &after[start + 1..];
            continue;
        }
        let Some(end) = after.find("</text>") else { break };
        let value = after[start + 1..end]
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&");
        if !value.trim().is_empty() {
            texts.push(value.trim().to_owned());
        }
        rest = &after[end + 7..];
    }
    texts
}

impl Record {
    /// Toasts from a Windows notification database (wpndatabase.db). The live file is locked, so
    /// it and its WAL are copied to a private temporary directory, read, and the copy deleted.
    /// Only the app and the toast's title line are kept (T2, masked); message previews are not.
    /// Authenticator and password-manager toasts are skipped entirely.
    pub fn import_notifications(&self, database: Option<&Path>) -> SourceResult<SourceImport> {
        let mut report = SourceImport::default();
        if self.source_paused("notifications")? {
            return Ok(report);
        }
        let source = match database {
            Some(path) => path.to_owned(),
            None => PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("Set LOCALAPPDATA")?)
                .join("Microsoft")
                .join("Windows")
                .join("Notifications")
                .join("wpndatabase.db"),
        };
        let snapshot = tempfile::tempdir()?;
        let copy = snapshot.path().join("wpn.db");
        std::fs::copy(&source, &copy)?;
        for suffix in ["-wal", "-shm"] {
            let side = PathBuf::from(format!("{}{suffix}", source.display()));
            if side.exists() {
                std::fs::copy(&side, snapshot.path().join(format!("wpn.db{suffix}")))?;
            }
        }
        report.files = 1;
        let rows: Vec<(i64, String, String, i64)> = {
            let db = rusqlite::Connection::open(&copy)?;
            let mut query = db.prepare(
                "SELECT n.Id, coalesce(h.PrimaryId, ''), CAST(n.Payload AS TEXT), n.ArrivalTime
                 FROM Notification n LEFT JOIN NotificationHandler h ON h.RecordId = n.HandlerId
                 WHERE n.Type = 'toast'",
            )?;
            query
                .query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get::<_, Option<String>>(2)?.unwrap_or_default(), row.get(3)?))
                })?
                .collect::<rusqlite::Result<_>>()?
        };
        for (id, app, payload, arrival) in rows {
            let app_name = app.split('!').next().unwrap_or(&app).rsplit('.').next().unwrap_or(&app).to_owned();
            let lower = app.to_ascii_lowercase();
            if ["authenticator", "keepass", "bitwarden", "1password", "lastpass", "dashlane", "credential"]
                .iter()
                .any(|word| lower.contains(word))
            {
                report.skipped += 1;
                continue;
            }
            let Some(title) = toast_texts(&payload).into_iter().next() else {
                report.skipped += 1;
                continue;
            };
            // FILETIME (100 ns ticks since 1601) to unix seconds.
            let at = arrival / 10_000_000 - 11_644_473_600;
            let content = crate::secret_screen::mask(&format!("{app_name}: {title}")).into_owned();
            let reference = format!("{id}@{arrival}");
            self.import(&[Entry {
                source: "notifications",
                source_ref: &reference,
                kind: "notification",
                default_tier: Tier::Activity,
                attribution: Attribution { window_title: Some(&title), ..Attribution::default() },
                occurred_at: at,
                content: &content,
            }])?;
            report.context += 1;
        }
        Ok(report)
    }
}

fn clean_subtitles(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && line != &"WEBVTT" && !line.contains("-->") && !line.chars().all(|c| c.is_ascii_digit()))
        .collect::<Vec<_>>()
        .join(" ")
}

fn whisper(file: &Path) -> Option<String> {
    let output = std::process::Command::new("whisper-cli")
        .args(["--no-timestamps", "--output-txt", "-f"])
        .arg(file)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned()).filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifications_keep_app_and_title_only() {
        let directory = tempfile::tempdir().unwrap();
        let fixture = directory.path().join("wpndatabase.db");
        {
            let db = rusqlite::Connection::open(&fixture).unwrap();
            db.execute_batch(
                "CREATE TABLE NotificationHandler (RecordId INTEGER PRIMARY KEY, PrimaryId TEXT);
                 CREATE TABLE Notification (Id INTEGER PRIMARY KEY, HandlerId INTEGER, Type TEXT, Payload BLOB, ArrivalTime INTEGER);
                 INSERT INTO NotificationHandler VALUES (1, 'Microsoft.Outlook!App'), (2, 'Contoso.Authenticator!App');
                 INSERT INTO Notification VALUES
                   (10, 1, 'toast', '<toast><visual><binding><text>Supervisor &amp; lab</text><text>Private preview body</text></binding></visual></toast>', 134089116000000000),
                   (11, 2, 'toast', '<toast><visual><binding><text>Your code is 123456</text></binding></visual></toast>', 134089116000000000),
                   (12, 1, 'badge', '<badge value=\"3\"/>', 134089116000000000);",
            )
            .unwrap();
        }
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let report = record.import_notifications(Some(&fixture)).unwrap();
        assert_eq!((report.context, report.skipped), (1, 1));
        let (content, at): (String, i64) = record
            .read(|db| {
                db.query_row(
                    "SELECT CAST(content AS TEXT), occurred_at FROM entries WHERE source = 'notifications'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
            })
            .unwrap();
        assert_eq!(content, "Outlook: Supervisor & lab");
        assert_eq!(at, 1_764_438_000);
        record.import_notifications(Some(&fixture)).unwrap();
        let count: i64 = record.read(|db| db.query_row("SELECT count(*) FROM entries", [], |row| row.get(0))).unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn mime_decoding() {
        assert_eq!(decode_words("=?UTF-8?Q?Caf=C3=A9_notes?="), "Café notes");
        assert_eq!(decode_words("=?utf-8?B?VGlkZSBsb2dnZXI=?= update"), "Tide logger update");
        assert_eq!(mail_date("Thu, 3 Dec 2026 10:15:00 +0100"), Some(1_796_289_300));
        assert_eq!(ics_time("20261203T091500Z"), Some(1_796_289_300));
    }

    #[test]
    fn email_calendar_and_memos_import_with_the_right_tiers() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let mbox = "From me@example.org Thu Dec  3 10:15:00 2026\nFrom: Me <me@example.org>\nTo: lab@example.org\nSubject: =?utf-8?Q?Gland_fix?=\nMessage-ID: <a1@example.org>\nDate: Thu, 3 Dec 2026 10:15:00 +0000\nContent-Type: multipart/alternative; boundary=\"b\"\n\n--b\nContent-Type: text/plain; charset=utf-8\nContent-Transfer-Encoding: quoted-printable\n\nThe second O-ring size fixed the le=\nak.\n\nOn Wed, someone wrote:\n> old text\n--b--\nFrom other@example.org Thu Dec  3 11:00:00 2026\nFrom: Other <other@example.org>\nSubject: Invoice\nMessage-ID: <b2@example.org>\nDate: Thu, 3 Dec 2026 11:00:00 +0000\n\nPrivate body that must not be stored.\n";
        std::fs::write(root.join("mail.mbox"), mbox).unwrap();
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:e1\nSUMMARY:Supervisor meeting\nLOCATION:Room 4\nDTSTART:20261203T140000Z\nDTEND:20261203T143000Z\nEND:VEVENT\nEND:VCALENDAR\n";
        std::fs::write(root.join("cal.ics"), ics).unwrap();
        std::fs::write(root.join("memo.m4a"), [0u8; 2048]).unwrap();
        std::fs::write(root.join("memo.vtt"), "WEBVTT\n\n00:00.000 --> 00:02.000\nCheck the tide offsets tomorrow\n").unwrap();
        let record = Record::open(&root.join("record.db")).unwrap();

        let mail = record.import_email(&[root.join("mail.mbox")], &["me@example.org".into()]).unwrap();
        assert_eq!((mail.authored, mail.context), (1, 1));
        record.import_email(&[root.join("mail.mbox")], &["me@example.org".into()]).unwrap();
        assert_eq!(record.import_calendar(&[root.join("cal.ics")]).unwrap().context, 1);
        assert_eq!(record.import_voice_memos(&[root.to_path_buf()]).unwrap().authored, 1);

        let rows: Vec<(String, u8, String)> = record
            .read(|db| {
                let mut query = db.prepare("SELECT kind, tier, CAST(content AS TEXT) FROM entries ORDER BY kind")?;
                query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect()
            })
            .unwrap();
        assert_eq!(rows.len(), 4, "re-import must not duplicate mail: {rows:?}");
        let sent = rows.iter().find(|row| row.0 == "sent-email").unwrap();
        assert_eq!(sent.1, 1);
        assert!(sent.2.contains("Gland fix") && sent.2.contains("fixed the leak") && !sent.2.contains("old text"));
        let received = rows.iter().find(|row| row.0 == "received-email").unwrap();
        assert_eq!(received.1, 2);
        assert!(!received.2.contains("Private body"));
        let event = rows.iter().find(|row| row.0 == "calendar-event").unwrap();
        assert!(event.2.contains("Supervisor meeting") && event.2.contains("30 minutes"));
        let memo = rows.iter().find(|row| row.0 == "voice-memo").unwrap();
        assert_eq!(memo.1, 1);
        assert!(memo.2.contains("Check the tide offsets tomorrow"));
        // A paused source imports nothing.
        record.set_source_paused("calendar", true).unwrap();
        std::fs::write(root.join("more.ics"), ics.replace("UID:e1", "UID:e2")).unwrap();
        assert_eq!(record.import_calendar(&[root.join("more.ics")]).unwrap().context, 0);
    }
}
