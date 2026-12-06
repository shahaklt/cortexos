//! AI chat imports: Claude Code, Codex and Antigravity sessions become T1 `ai-chat` entries (the
//! transcript) with T2 `ai-chat-tool` children (one per tool call), linked parent to child.
//!
//! Re-import is idempotent: an unchanged session or tool call hashes to the same content and is
//! not duplicated. A session that grew since the last import keeps its entry and gains a new
//! version (editor "import"), so T1 stays append-only.
//!
//! Everything read from these logs is secret-masked before it is stored. They are agent logs, not
//! the user's own files, and tool output routinely contains tokens and keys; the originals stay
//! untouched where the agents wrote them.

use crate::source::SourceResult;
use crate::{Attribution, Entry, Record, Tier};
use rusqlite::{OptionalExtension, params};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    ClaudeCode,
    Codex,
    Antigravity,
}

impl Agent {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "claude-code" => Some(Self::ClaudeCode),
            "codex" => Some(Self::Codex),
            "antigravity" => Some(Self::Antigravity),
            _ => None,
        }
    }

    fn kind(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code-session",
            Self::Codex => "codex-session",
            Self::Antigravity => "antigravity-session",
        }
    }

    fn speaker(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude",
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
        }
    }

    /// Default log location under the user's home directory.
    pub fn default_root(self) -> Option<PathBuf> {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)?;
        Some(match self {
            Self::ClaudeCode => home.join(".claude").join("projects"),
            Self::Codex => home.join(".codex").join("sessions"),
            Self::Antigravity => home.join(".gemini").join("antigravity").join("brain"),
        })
    }
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: String,
    pub output: String,
    pub at: i64,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Session {
    pub id: String,
    pub title: String,
    pub cwd: Option<String>,
    pub started_at: i64,
    pub turns: Vec<(String, String, i64)>, // speaker, text, time
    pub tools: Vec<ToolCall>,
}

#[derive(Debug, Default, serde::Serialize)]
pub struct ImportReport {
    pub files: u64,
    pub sessions_new: u64,
    pub sessions_updated: u64,
    pub sessions_unchanged: u64,
    pub tool_calls: u64,
    pub skipped: u64,
}

/// Seconds since the epoch from an RFC 3339 UTC timestamp ("2026-12-05T10:15:30.123Z").
pub(crate) fn parse_time(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 19 || bytes[4] != b'-' || bytes[10] != b'T' {
        return None;
    }
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    // Days from civil (Howard Hinnant), valid for the proleptic Gregorian calendar.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let mut seconds = days * 86_400 + hour * 3600 + minute * 60 + second;
    // Honour an explicit offset such as +02:00.
    if let Some(sign_at) = text[19..].find(['+', '-']).map(|at| at + 19) {
        let sign = if bytes[sign_at] == b'+' { 1 } else { -1 };
        if let (Some(h), Some(m)) = (number(sign_at + 1..sign_at + 3), number(sign_at + 4..sign_at + 6)) {
            seconds -= sign * (h * 3600 + m * 60);
        }
    }
    Some(seconds)
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(text) => Some(text.clone()),
                Value::Object(map) => map.get("text").and_then(Value::as_str).map(str::to_owned),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn clip(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    format!("{}…", &text[..text.floor_char_boundary(limit)])
}

/// Claude Code: one JSON object per line; `user` and `assistant` lines carry `message.content`,
/// either a string or blocks (`text`, `tool_use`, `tool_result`); `ai-title`/`summary` lines name
/// the session.
/// Text a coding tool put in the user's turn: compaction summaries, command and tool output,
/// system notices and hook feedback.
pub(crate) fn machine_written(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with('<')
        || text.starts_with("This session is being continued from a previous conversation")
        || text.starts_with("Stop hook feedback")
        || text.starts_with("[SYSTEM NOTIFICATION")
        || text.starts_with("[Request interrupted")
        || text.starts_with("Caveat: The messages below were generated")
}

pub(crate) fn parse_claude_code(contents: &str) -> Option<Session> {
    let mut session = Session::default();
    let mut pending: Vec<ToolCall> = Vec::new();
    for line in contents.lines() {
        let Ok(object) = serde_json::from_str::<Value>(line) else { continue };
        let kind = object["type"].as_str().unwrap_or_default();
        if session.id.is_empty() {
            if let Some(id) = object["sessionId"].as_str() {
                session.id = id.to_owned();
            }
        }
        if session.cwd.is_none() {
            session.cwd = object["cwd"].as_str().map(str::to_owned);
        }
        let at = object["timestamp"].as_str().and_then(parse_time).unwrap_or(0);
        if at > 0 && (session.started_at == 0 || at < session.started_at) {
            session.started_at = at;
        }
        match kind {
            "ai-title" => {
                if let Some(title) = object["aiTitle"].as_str() {
                    session.title = title.to_owned();
                }
            }
            "summary" => {
                if session.title.is_empty() {
                    session.title = object["summary"].as_str().unwrap_or_default().to_owned();
                }
            }
            "user" | "assistant" => {
                let content = &object["message"]["content"];
                // Claude Code also files compaction summaries, command output, system notices and
                // hook feedback as "user" lines. They aren't the user's words.
                let first_text = match content {
                    Value::String(text) => text.as_str(),
                    Value::Array(blocks) => blocks.iter().find_map(|block| block["text"].as_str()).unwrap_or_default(),
                    _ => "",
                };
                let machine = object["isCompactSummary"] == true || object["isMeta"] == true || machine_written(first_text);
                let speaker = if kind == "assistant" {
                    Agent::ClaudeCode.speaker()
                } else if machine {
                    "Context"
                } else {
                    "You"
                };
                let mut said = Vec::new();
                match content {
                    Value::String(text) => said.push(text.clone()),
                    Value::Array(blocks) => {
                        for block in blocks {
                            match block["type"].as_str().unwrap_or_default() {
                                "text" => said.push(block["text"].as_str().unwrap_or_default().to_owned()),
                                "tool_use" => pending.push(ToolCall {
                                    id: block["id"].as_str().unwrap_or_default().to_owned(),
                                    name: block["name"].as_str().unwrap_or_default().to_owned(),
                                    input: block["input"].to_string(),
                                    output: String::new(),
                                    at,
                                }),
                                "tool_result" => {
                                    let id = block["tool_use_id"].as_str().unwrap_or_default();
                                    if let Some(call) = pending.iter_mut().find(|call| call.id == id) {
                                        call.output = text_of(&block["content"]);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
                let text = said.join("\n").trim().to_owned();
                if !text.is_empty() {
                    session.turns.push((speaker.to_owned(), text, at));
                }
            }
            _ => {}
        }
    }
    session.tools = pending;
    (!session.id.is_empty() && (!session.turns.is_empty() || !session.tools.is_empty())).then_some(session)
}

/// Codex CLI rollouts: `session_meta` carries id and cwd; `response_item` payloads are `message`
/// (role + content blocks), `function_call`/`custom_tool_call` and their `_output`. Older
/// rollouts put the payload at the top level, so both shapes are read.
pub(crate) fn parse_codex(contents: &str) -> Option<Session> {
    let mut session = Session::default();
    let mut calls: Vec<ToolCall> = Vec::new();
    for line in contents.lines() {
        let Ok(object) = serde_json::from_str::<Value>(line) else { continue };
        let at = object["timestamp"].as_str().and_then(parse_time).unwrap_or(0);
        if at > 0 && (session.started_at == 0 || at < session.started_at) {
            session.started_at = at;
        }
        let payload = if object["payload"].is_object() { &object["payload"] } else { &object };
        if object["type"] == "session_meta" {
            session.id = payload["id"].as_str().unwrap_or_default().to_owned();
            session.cwd = payload["cwd"].as_str().map(str::to_owned);
            continue;
        }
        match payload["type"].as_str().unwrap_or_default() {
            "message" => {
                let role = payload["role"].as_str().unwrap_or_default();
                if role != "user" && role != "assistant" {
                    continue;
                }
                let text = text_of(&payload["content"]).trim().to_owned();
                // Codex injects environment context as a user message; it is not the user's words.
                if text.is_empty() || text.starts_with("<environment_context>") || text.starts_with("<user_instructions>") {
                    continue;
                }
                let speaker = if role == "user" { "You" } else { Agent::Codex.speaker() };
                if session.title.is_empty() && role == "user" {
                    session.title = clip(text.lines().next().unwrap_or_default(), 80);
                }
                session.turns.push((speaker.to_owned(), text, at));
            }
            "function_call" | "custom_tool_call" => calls.push(ToolCall {
                id: payload["call_id"].as_str().unwrap_or_default().to_owned(),
                name: payload["name"].as_str().unwrap_or_default().to_owned(),
                input: text_of(payload.get("arguments").or(payload.get("input")).unwrap_or(&Value::Null)),
                output: String::new(),
                at,
            }),
            "function_call_output" | "custom_tool_call_output" => {
                let id = payload["call_id"].as_str().unwrap_or_default();
                if let Some(call) = calls.iter_mut().find(|call| call.id == id) {
                    let output = &payload["output"];
                    call.output = output.get("content").map(text_of).unwrap_or_else(|| text_of(output));
                }
            }
            _ => {}
        }
    }
    session.tools = calls;
    (!session.id.is_empty() && (!session.turns.is_empty() || !session.tools.is_empty())).then_some(session)
}

/// Readable text from a protobuf message without its schema: walk the wire format, descend into
/// length-delimited fields that themselves parse as messages, and keep the rest that are valid,
/// mostly printable UTF-8 with at least three words or twenty characters (identifiers and enum
/// names are dropped). None when the bytes are not protobuf at all, for example encrypted.
pub(crate) fn protobuf_text(bytes: &[u8]) -> Option<Vec<String>> {
    fn varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = *bytes.get(*at)?;
            *at += 1;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }
    fn message(bytes: &[u8], depth: usize, out: &mut Vec<String>) -> bool {
        if depth > 32 || bytes.is_empty() {
            return false;
        }
        let mut found = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            let Some(key) = varint(bytes, &mut at) else { return false };
            let (field, wire) = (key >> 3, key & 7);
            if field == 0 {
                return false;
            }
            match wire {
                0 => {
                    if varint(bytes, &mut at).is_none() {
                        return false;
                    }
                }
                1 => at += 8,
                5 => at += 4,
                2 => {
                    let Some(length) = varint(bytes, &mut at) else { return false };
                    let Some(end) = at.checked_add(length as usize).filter(|end| *end <= bytes.len()) else { return false };
                    let slice = &bytes[at..end];
                    let mut nested = Vec::new();
                    if !message(slice, depth + 1, &mut nested) {
                        if let Ok(text) = std::str::from_utf8(slice) {
                            let printable = text.chars().filter(|c| !c.is_control() || c.is_whitespace()).count();
                            let readable = printable * 10 >= text.chars().count() * 9;
                            if readable && (text.split_whitespace().count() >= 3 || text.chars().count() >= 20)
                                && !text.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
                            {
                                nested.push(text.trim().to_owned());
                            }
                        }
                    }
                    found.extend(nested);
                    at = end;
                }
                _ => return false,
            }
            if at > bytes.len() {
                return false;
            }
        }
        out.extend(found);
        true
    }
    let mut out = Vec::new();
    message(bytes, 0, &mut out).then_some(out)
}

/// Antigravity keeps each conversation's artifacts as Markdown in brain/<conversation id>/
/// (task.md, implementation_plan.md, walkthrough.md, ...); its transcripts are protobuf in
/// conversations/<id>.pb, read schema-free by protobuf_text and joined to the same session.
pub(crate) fn parse_antigravity(directory: &Path) -> SourceResult<Option<Session>> {
    let id = directory.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let mut artifacts: Vec<(String, String, i64)> = Vec::new();
    for item in std::fs::read_dir(directory)? {
        let path = item?.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("md") {
            continue;
        }
        let modified = std::fs::metadata(&path)?
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .map(|age| age.as_secs() as i64)
            .unwrap_or(0);
        let name = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
        artifacts.push((name, std::fs::read_to_string(&path)?, modified));
    }
    // The conversation itself, when its transcript sits beside the brain folder and is readable.
    let transcript = directory
        .parent()
        .and_then(Path::parent)
        .map(|root| root.join("conversations").join(format!("{id}.pb")))
        .and_then(|file| std::fs::read(file).ok())
        .and_then(|bytes| protobuf_text(&bytes));
    if let Some(texts) = &transcript {
        let at = artifacts.first().map_or(0, |(_, _, at)| *at);
        for text in texts {
            artifacts.push((String::from("conversation"), text.clone(), at));
        }
    }
    if id.is_empty() || artifacts.is_empty() {
        return Ok(None);
    }
    artifacts.sort_by_key(|(name, _, at)| (*at, name.clone()));
    let title = artifacts
        .iter()
        .find_map(|(_, text, _)| text.lines().find(|line| line.starts_with('#')).map(|line| line.trim_start_matches('#').trim().to_owned()))
        .unwrap_or_else(|| id.clone());
    Ok(Some(Session {
        started_at: artifacts.first().map(|(_, _, at)| *at).unwrap_or(0),
        turns: artifacts
            .into_iter()
            .map(|(name, text, at)| (format!("{} · {name}", Agent::Antigravity.speaker()), text, at))
            .collect(),
        id,
        title,
        ..Session::default()
    }))
}

fn transcript(agent: Agent, session: &Session) -> String {
    let mut text = format!("# {}\n\n", if session.title.is_empty() { agent.kind() } else { &session.title });
    for (speaker, said, _) in &session.turns {
        text.push_str(&format!("**{speaker}**\n\n{said}\n\n"));
    }
    if !session.tools.is_empty() {
        text.push_str(&format!("_{} tool calls_\n", session.tools.len()));
    }
    crate::secret_screen::mask(&text).into_owned()
}

fn session_files(agent: Agent, root: &Path) -> SourceResult<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_owned()];
    while let Some(directory) = stack.pop() {
        let Ok(items) = std::fs::read_dir(&directory) else { continue };
        for item in items {
            let path = item?.path();
            if agent == Agent::Antigravity {
                if path.is_dir() {
                    files.push(path);
                }
            } else if path.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("jsonl") {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

impl Record {
    /// Import every session under `root` (or the agent's default log directory).
    pub fn import_ai_chats(&self, agent: Agent, root: Option<&Path>) -> SourceResult<ImportReport> {
        self.import_ai_chats_since(agent, root, None)
    }

    /// Like `import_ai_chats`, reading only session files modified at or after `since` (Unix
    /// seconds), so background passes skip transcripts that haven't changed.
    pub fn import_ai_chats_since(&self, agent: Agent, root: Option<&Path>, since: Option<i64>) -> SourceResult<ImportReport> {
        let root = match root {
            Some(root) => root.to_owned(),
            None => agent.default_root().ok_or("Set HOME or USERPROFILE")?,
        };
        let mut report = ImportReport::default();
        if self.source_paused("ai-chat")? {
            return Ok(report);
        }
        // Antigravity transcripts without a brain folder of their own.
        if agent == Agent::Antigravity {
            let conversations = root.parent().map(|parent| parent.join("conversations"));
            if let Some(Ok(items)) = conversations.as_ref().map(std::fs::read_dir) {
                for item in items.flatten() {
                    let file = item.path();
                    let Some(id) = file.file_stem().map(|stem| stem.to_string_lossy().into_owned()) else { continue };
                    if file.extension().and_then(|ext| ext.to_str()) != Some("pb") || root.join(&id).is_dir() {
                        continue;
                    }
                    report.files += 1;
                    let texts = std::fs::read(&file).ok().and_then(|bytes| protobuf_text(&bytes)).unwrap_or_default();
                    if texts.is_empty() {
                        // Encrypted or not protobuf: nothing readable to keep.
                        report.skipped += 1;
                        continue;
                    }
                    let at = std::fs::metadata(&file)
                        .and_then(|meta| meta.modified())
                        .ok()
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map_or(0, |age| age.as_secs() as i64);
                    let session = Session {
                        title: texts.first().map(|text| clip(text.lines().next().unwrap_or_default(), 80)).unwrap_or_default(),
                        turns: texts.into_iter().map(|text| (Agent::Antigravity.speaker().to_owned(), text, at)).collect(),
                        started_at: at,
                        id,
                        ..Session::default()
                    };
                    self.import_session(agent, &session, &mut report)?;
                }
            }
        }
        for path in session_files(agent, &root)? {
            if let Some(since) = since {
                let modified = std::fs::metadata(&path)
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(i64::MAX, |age| age.as_secs() as i64);
                if modified < since {
                    continue;
                }
            }
            report.files += 1;
            let session = match agent {
                Agent::Antigravity => parse_antigravity(&path)?,
                _ => {
                    let Ok(contents) = std::fs::read_to_string(&path) else {
                        report.skipped += 1;
                        continue;
                    };
                    if agent == Agent::ClaudeCode {
                        // Resumed sessions and sub-agent logs reuse one sessionId across files, so
                        // the file name (unique per log) identifies the transcript.
                        parse_claude_code(&contents).map(|mut session| {
                            if let Some(stem) = path.file_stem() {
                                session.id = stem.to_string_lossy().into_owned();
                            }
                            session
                        })
                    } else {
                        parse_codex(&contents)
                    }
                }
            };
            let Some(session) = session else {
                report.skipped += 1;
                continue;
            };
            self.import_session(agent, &session, &mut report)?;
        }
        Ok(report)
    }

    pub(crate) fn import_session(&self, agent: Agent, session: &Session, report: &mut ImportReport) -> SourceResult<()> {
        let content = transcript(agent, session);
        let source_ref = format!("{}:{}", agent.kind(), session.id);
        let cwd = session.cwd.as_deref().map(Path::new);
        // A session already imported keeps its entry; new turns arrive as a new version.
        let existing: Option<(i64, Vec<u8>)> = self.read(|db| {
            db.query_row(
                "SELECT e.id, coalesce((SELECT v.content FROM entry_versions v WHERE v.entry_id = e.id ORDER BY v.id DESC LIMIT 1), e.content)
                 FROM entries e WHERE e.source = 'ai-chat' AND e.source_ref = ?1 AND e.tombstoned = 0",
                [&source_ref],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
        })?;
        let parent = match existing {
            Some((id, current)) if current == content.as_bytes() => {
                report.sessions_unchanged += 1;
                id
            }
            Some((id, _)) => {
                let base: i64 = self.read(|db| {
                    db.query_row("SELECT coalesce(max(id), 0) FROM entry_versions WHERE entry_id = ?1", [id], |row| row.get(0))
                })?;
                self.append_edit(id, base, "import", content.as_bytes())?;
                report.sessions_updated += 1;
                id
            }
            None => {
                let ids = self.import(&[Entry {
                    source: "ai-chat",
                    source_ref: &source_ref,
                    kind: agent.kind(),
                    default_tier: Tier::Authored,
                    attribution: Attribution { cwd, ..Attribution::default() },
                    occurred_at: session.started_at,
                    content: &content,
                }])?;
                report.sessions_new += 1;
                ids.into_iter().next().ok_or("Session import returned no entry")?
            }
        };
        // The folder the session ran in, for project discovery and auto-tagging.
        if let Some(cwd) = &session.cwd {
            self.writer.lock().unwrap().execute(
                "INSERT INTO chat_folders (entry_id, cwd) VALUES (?1, ?2) ON CONFLICT(entry_id) DO UPDATE SET cwd = excluded.cwd",
                rusqlite::params![parent, cwd],
            )?;
        }
        // Tool calls: T2 children, content-hash deduplicated, linked from the session.
        let bodies: Vec<(String, String)> = session
            .tools
            .iter()
            .map(|call| {
                let body = crate::secret_screen::mask(&format!(
                    "{} · {}\n{}\n→ {}",
                    call.name,
                    call.id,
                    clip(&call.input, 900),
                    clip(&call.output, 900)
                ))
                .into_owned();
                (format!("{source_ref}:{}", call.id), body)
            })
            .collect();
        let entries: Vec<Entry<'_>> = bodies
            .iter()
            .zip(&session.tools)
            .map(|((reference, body), call)| Entry {
                source: "ai-chat-tool",
                source_ref: reference,
                kind: "tool-call",
                default_tier: Tier::Activity,
                attribution: Attribution { cwd, ..Attribution::default() },
                occurred_at: if call.at > 0 { call.at } else { session.started_at },
                content: body,
            })
            .collect();
        if entries.is_empty() {
            return Ok(());
        }
        let children = self.import(&entries)?;
        report.tool_calls += children.len() as u64;
        let mut writer = self.writer.lock().unwrap();
        let transaction = writer.transaction()?;
        {
            let mut link = transaction.prepare_cached(
                "INSERT INTO links (from_entry, to_entry, kind, score, source)
                 VALUES (?1, ?2, 'derived', 1, 'ai-chat-tool')
                 ON CONFLICT(from_entry, to_entry, kind, source) DO NOTHING",
            )?;
            for child in children {
                link.execute(params![parent, child])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: &str = r#"{"type":"ai-title","aiTitle":"Tide offsets","sessionId":"s1"}
{"type":"user","sessionId":"s1","cwd":"/work/thesis","timestamp":"2026-12-05T10:00:00.000Z","message":{"role":"user","content":"Fit the March run. My key is sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}}
{"type":"assistant","sessionId":"s1","timestamp":"2026-12-05T10:00:05.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Running the fit."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"python fit.py"}}]}}
{"type":"user","sessionId":"s1","timestamp":"2026-12-05T10:00:09.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"lag 34 min"}]}}
"#;

    const CODEX: &str = r#"{"timestamp":"2026-12-05T11:00:00Z","type":"session_meta","payload":{"id":"c1","cwd":"/work/harbour"}}
{"timestamp":"2026-12-05T11:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>cwd</environment_context>"}]}}
{"timestamp":"2026-12-05T11:00:02Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Why does the gland leak?"}]}}
{"timestamp":"2026-12-05T11:00:03Z","type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"command\":[\"ls\"]}","call_id":"f1"}}
{"timestamp":"2026-12-05T11:00:04Z","type":"response_item","payload":{"type":"function_call_output","call_id":"f1","output":{"content":"housing.step"}}}
{"timestamp":"2026-12-05T11:00:05Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"The O-ring is undersized."}]}}
"#;

    fn field(number: u64, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut key = (number << 3) | 2;
        loop {
            let byte = (key & 0x7f) as u8;
            key >>= 7;
            if key == 0 { out.push(byte); break; }
            out.push(byte | 0x80);
        }
        let mut length = payload.len() as u64;
        loop {
            let byte = (length & 0x7f) as u8;
            length >>= 7;
            if length == 0 { out.push(byte); break; }
            out.push(byte | 0x80);
        }
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn antigravity_protobuf_transcripts_are_read_without_a_schema() {
        let turn = |text: &str| field(2, &[field(1, b"0f8fad5b-d9cb-469f-a165-70867728950e"), field(3, text.as_bytes())].concat());
        let conversation = [
            field(1, b"0f8fad5b-d9cb-469f-a165-70867728950e"),
            turn("Plan the harbour sensor dashboard layout"),
            turn("I will add a tide chart and a calibration panel."),
            vec![0x18, 0x05], // a plain varint field
        ]
        .concat();
        let texts = protobuf_text(&conversation).unwrap();
        assert_eq!(texts, vec!["Plan the harbour sensor dashboard layout", "I will add a tide chart and a calibration panel."]);
        assert!(protobuf_text(&[0xff, 0xff, 0xff, 0x01, 0x02]).is_none(), "random bytes are not protobuf");

        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("antigravity");
        std::fs::create_dir_all(root.join("brain").join("c1")).unwrap();
        std::fs::create_dir_all(root.join("conversations")).unwrap();
        std::fs::write(root.join("brain").join("c1").join("task.md"), "# Dashboard\n\n- tide chart").unwrap();
        std::fs::write(root.join("conversations").join("c1.pb"), &conversation).unwrap();
        std::fs::write(root.join("conversations").join("c2.pb"), &conversation).unwrap();
        std::fs::write(root.join("conversations").join("c3.pb"), [0xffu8, 0xfe, 0x00, 0x99]).unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let report = record.import_ai_chats(Agent::Antigravity, Some(&root.join("brain"))).unwrap();
        assert_eq!((report.sessions_new, report.skipped), (2, 1));
        let contents: Vec<String> = record
            .read(|db| {
                let mut query = db.prepare("SELECT CAST(content AS TEXT) FROM entries WHERE source = 'ai-chat' ORDER BY source_ref")?;
                query.query_map([], |row| row.get(0))?.collect()
            })
            .unwrap();
        assert!(contents[0].contains("tide chart") && contents[0].contains("calibration panel"), "{}", contents[0]);
        assert!(contents[1].contains("Plan the harbour sensor dashboard layout"));
    }

    #[test]
    fn timestamps_parse_with_fraction_and_offset() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_time("2026-12-05T10:00:00.250Z"), Some(1_796_464_800));
        assert_eq!(parse_time("2026-12-05T12:00:00+02:00"), Some(1_796_464_800));
        assert_eq!(parse_time("garbage"), None);
    }

    #[test]
    fn claude_code_sessions_keep_turns_and_pair_tool_results() {
        let session = parse_claude_code(CLAUDE).unwrap();
        assert_eq!(session.id, "s1");
        assert_eq!(session.title, "Tide offsets");
        assert_eq!(session.cwd.as_deref(), Some("/work/thesis"));
        assert_eq!(session.turns.len(), 2);
        assert_eq!(session.tools.len(), 1);
        assert_eq!(session.tools[0].name, "Bash");
        assert_eq!(session.tools[0].output, "lag 34 min");
    }

    #[test]
    fn codex_rollouts_skip_injected_context() {
        let session = parse_codex(CODEX).unwrap();
        assert_eq!(session.id, "c1");
        assert_eq!(session.turns.len(), 2);
        assert_eq!(session.turns[0].1, "Why does the gland leak?");
        assert_eq!(session.title, "Why does the gland leak?");
        assert_eq!(session.tools[0].output, "housing.step");
    }

    #[test]
    fn import_masks_secrets_links_tools_and_is_idempotent() {
        let directory = tempfile::tempdir().unwrap();
        let logs = directory.path().join("logs").join("project");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("s1.jsonl"), CLAUDE).unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let root = directory.path().join("logs");

        let first = record.import_ai_chats(Agent::ClaudeCode, Some(&root)).unwrap();
        assert_eq!((first.sessions_new, first.tool_calls), (1, 1));
        let (content, links): (String, i64) = record
            .read(|db| {
                db.query_row(
                    "SELECT CAST(content AS TEXT), (SELECT count(*) FROM links WHERE source = 'ai-chat-tool')
                     FROM entries WHERE source = 'ai-chat'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
            })
            .unwrap();
        assert!(!content.contains("sk-ant-api03-AAAA"), "secret must be masked: {content}");
        assert!(content.contains("Running the fit."));
        assert_eq!(links, 1);

        let again = record.import_ai_chats(Agent::ClaudeCode, Some(&root)).unwrap();
        assert_eq!((again.sessions_new, again.sessions_unchanged), (0, 1));
        let entries: i64 = record.read(|db| db.query_row("SELECT count(*) FROM entries", [], |row| row.get(0))).unwrap();
        assert_eq!(entries, 2, "re-import must not duplicate the session or its tool call");

        // The session grows: same entry, one new version.
        let grown = format!("{CLAUDE}{}\n", r#"{"type":"assistant","sessionId":"s1","timestamp":"2026-12-05T10:01:00.000Z","message":{"role":"assistant","content":"Lag is 34 minutes."}}"#);
        std::fs::write(logs.join("s1.jsonl"), grown).unwrap();
        // A pass that only wants files changed after now reads none of them.
        let skipped = record.import_ai_chats_since(Agent::ClaudeCode, Some(&root), Some(i64::MAX / 2)).unwrap();
        assert_eq!((skipped.files, skipped.sessions_updated), (0, 0));
        let updated = record.import_ai_chats_since(Agent::ClaudeCode, Some(&root), Some(0)).unwrap();
        assert_eq!(updated.sessions_updated, 1);
        let (sessions, versions): (i64, i64) = record
            .read(|db| {
                db.query_row(
                    "SELECT (SELECT count(*) FROM entries WHERE source = 'ai-chat'),
                            (SELECT count(*) FROM entry_versions v JOIN entries e ON e.id = v.entry_id WHERE e.source = 'ai-chat')",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
            })
            .unwrap();
        assert_eq!((sessions, versions), (1, 1));
    }
}
