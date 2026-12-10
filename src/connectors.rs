//! Opt-in connectors: GitHub (through the installed `gh`), calendar subscriptions, RSS/Atom feeds,
//! Markdown folders, Slack/Discord webhooks and third-party MCP servers for coding agents.
//!
//! Nothing is connected until the user adds it. Everything inbound is read-only. Subscription and
//! webhook URLs are credentials: they are sealed like the Google token and never printed, and
//! errors never quote them. Adding, removing and sending over MCP need `user_authorized: true`.

use crate::agent_kit::{self, Agent, Paths};
use crate::reading::ToRead;
use crate::{Attribution, Entry, Record, Tier};
use regex::Regex;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const INTERVAL: i64 = 900;
const MAX_BODY: u64 = 16 << 20;
const MAX_FEED_ITEMS: usize = 100;
const MAX_MESSAGE: usize = 2000;
const FEED_LOOKBACK: i64 = 30 * 86_400;
const KINDS: &str = "github, calendar, feed, folder, slack, discord";
const USAGE: &str = "connect list|status\n\
    connect add github\n\
    connect add calendar|feed|slack|discord NAME URL|-   (- reads the URL from stdin)\n\
    connect add folder NAME PATH\n\
    connect remove NAME\n\
    connect sync [NAME]\n\
    connect send NAME MESSAGE\n\
    connect mcp add NAME [--agents a,b] [--env KEY=VALUE]... (--url URL | -- COMMAND [ARG]...)\n\
    connect mcp list\n\
    connect mcp remove NAME";

/// The outside world, replaced by a fake in tests.
trait Transport {
    fn get(&self, url: &str) -> Result<String, String>;
    fn post(&self, url: &str, body: &Value) -> Result<(), String>;
    fn gh(&self, args: &[&str]) -> Result<String, String>;
}

struct Live;

fn http() -> ureq::Agent {
    // Every connection (redirects too) must resolve to public addresses: a feed URL cannot reach the LAN.
    ureq::AgentBuilder::new()
        .https_only(true)
        .timeout(Duration::from_secs(30))
        .user_agent("cortexos")
        .resolver(crate::toolbox::PublicAddressesOnly)
        .build()
}

/// ureq's own messages quote the URL, which may be a secret.
fn http_error(error: ureq::Error) -> String {
    match error {
        ureq::Error::Status(code, _) => format!("The server answered {code}"),
        ureq::Error::Transport(transport) => format!("Request failed: {}", transport.kind()),
    }
}

impl Transport for Live {
    fn get(&self, url: &str) -> Result<String, String> {
        let response = http().get(url).call().map_err(http_error)?;
        let mut body = Vec::new();
        response.into_reader().take(MAX_BODY + 1).read_to_end(&mut body).map_err(|_| "Could not read the response")?;
        if body.len() as u64 > MAX_BODY {
            return Err("The response is too large".into());
        }
        Ok(String::from_utf8_lossy(&body).into_owned())
    }

    fn post(&self, url: &str, body: &Value) -> Result<(), String> {
        // No redirects: the message goes to the host the user set up, or nowhere.
        let agent = ureq::AgentBuilder::new().https_only(true).redirects(0).timeout(Duration::from_secs(30)).build();
        agent.post(url).set("Content-Type", "application/json").send_string(&body.to_string()).map_err(http_error)?;
        Ok(())
    }

    fn gh(&self, args: &[&str]) -> Result<String, String> {
        let output = std::process::Command::new("gh")
            .args(args)
            .env("GH_PROMPT_DISABLED", "1")
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|_| "The GitHub CLI (gh) is not installed")?;
        if !output.status.success() {
            let error = String::from_utf8_lossy(&output.stderr);
            return Err(format!("gh failed: {}", crate::secret_screen::mask(error.lines().next().unwrap_or_default())));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

#[derive(Serialize, Deserialize)]
struct Connector {
    kind: String,
    /// Sealed URL, or a folder path; empty for GitHub and MCP servers.
    #[serde(default)]
    target: String,
    /// For MCP servers: the agents it was registered with.
    #[serde(default)]
    agents: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    last_sync: Option<i64>,
    error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub name: String,
    pub kind: String,
    pub last_sync: Option<i64>,
    pub error: Option<String>,
    pub agents: Vec<String>,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

fn text<E: std::fmt::Display>(error: E) -> String {
    error.to_string()
}

fn check_name(name: &str) -> Result<(), String> {
    let plain = !name.is_empty() && name.len() <= 40 && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    plain.then_some(()).ok_or_else(|| "Names are 1-40 letters, digits, - or _".into())
}

fn check_url(kind: &str, raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    let raw = raw.strip_prefix("webcal://").map_or_else(|| raw.to_owned(), |rest| format!("https://{rest}"));
    let url = url::Url::parse(&raw).map_err(|_| "Not a valid URL")?;
    if url.scheme() != "https" {
        return Err("Only https URLs are accepted".into());
    }
    let host = url.host_str().unwrap_or_default();
    let ok = match kind {
        "slack" => host == "hooks.slack.com" && url.path().starts_with("/services/"),
        "discord" => matches!(host, "discord.com" | "discordapp.com") && url.path().starts_with("/api/webhooks/"),
        _ => true,
    };
    if !ok {
        return Err(format!("That is not a {kind} webhook URL"));
    }
    Ok(url.into())
}

fn connector(record: &Record, name: &str) -> Result<Connector, String> {
    check_name(name)?;
    let stored = record.setting(&format!("connector.{name}")).map_err(text)?.ok_or_else(|| format!("No connector named {name}"))?;
    serde_json::from_str(&stored).map_err(text)
}

fn save(record: &Record, name: &str, connector: &Connector) -> Result<(), String> {
    let value = serde_json::to_string(connector).map_err(text)?;
    record.set_setting(&format!("connector.{name}"), &value).map_err(text)
}

fn state(record: &Record, name: &str) -> State {
    let stored = record.setting(&format!("connector-state.{name}")).ok().flatten();
    stored.and_then(|value| serde_json::from_str(&value).ok()).unwrap_or_default()
}

fn names(record: &Record) -> Result<Vec<String>, String> {
    record
        .read(|db| {
            let mut statement = db.prepare("SELECT substr(key, 11) FROM settings WHERE key LIKE 'connector.%' ORDER BY key")?;
            statement.query_map([], |row| row.get(0))?.collect()
        })
        .map_err(text)
}

/// Every connector the user added; never its URL.
pub fn status(record: &Record) -> Result<Vec<Status>, String> {
    names(record)?
        .into_iter()
        .map(|name| {
            let Connector { kind, agents, .. } = connector(record, &name)?;
            let State { last_sync, error } = state(record, &name);
            Ok(Status { name, kind, last_sync, error, agents })
        })
        .collect()
}

fn add(record: &Record, kind: &str, name: &str, target: &str) -> Result<(), String> {
    check_name(name)?;
    if connector(record, name).is_ok() {
        return Err(format!("{name} already exists; remove it first"));
    }
    let target = match kind {
        "github" => String::new(),
        "folder" => {
            let path = Path::new(target).canonicalize().map_err(|_| "No such folder")?;
            if !path.is_dir() || path.parent().is_none() {
                return Err("Pick a folder of Markdown notes".into());
            }
            path.to_str().ok_or("The folder path must be UTF-8")?.to_owned()
        }
        "calendar" | "feed" | "slack" | "discord" => crate::google::seal(check_url(kind, target)?.as_bytes()).map_err(text)?,
        _ => return Err(format!("Unknown connector kind {kind}; expected one of {KINDS}")),
    };
    save(record, name, &Connector { kind: kind.into(), target, agents: Vec::new() })
}

/// Forgets a connector. What it already brought into the record stays.
fn remove(record: &Record, paths: &Paths, name: &str) -> Result<String, String> {
    let found = connector(record, name)?;
    let mut report = format!("Removed {name}; entries already synced stay in the record");
    if found.kind == "mcp" {
        report = mcp_unregister(paths, name, &found.agents)?;
    }
    record.delete_setting(&format!("connector.{name}")).map_err(text)?;
    record.delete_setting(&format!("connector-state.{name}")).map_err(text)?;
    Ok(report)
}

fn url_of(connector: &Connector) -> Result<String, String> {
    let bytes = crate::google::unseal(&connector.target).map_err(text)?;
    String::from_utf8(bytes).map_err(text)
}

/// Imports one item unless exactly this text is already there, so re-syncs don't reorder anything.
fn keep(record: &Record, source: &str, kind: &str, reference: &str, content: &str, at: i64) -> Result<bool, String> {
    let content = crate::secret_screen::mask(content);
    let content = &content[..content.floor_char_boundary(2048)];
    let known: bool = record
        .read(|db| {
            db.query_row(
                "SELECT EXISTS(SELECT 1 FROM entries WHERE source = ?1 AND source_ref = ?2 AND content = ?3)",
                params![source, reference, content.as_bytes()],
                |row| row.get(0),
            )
        })
        .map_err(text)?;
    if !known {
        record
            .import(&[Entry { source, source_ref: reference, kind, default_tier: Tier::Activity, attribution: Attribution::default(), occurred_at: at, content }])
            .map_err(text)?;
    }
    Ok(!known)
}

/// "2026-12-01T10:15:30Z" (offsets are ignored) to Unix seconds.
fn iso_time(value: &str) -> Option<i64> {
    crate::sources::ics_time(&value.replace(['-', ':'], ""))
}

const GH_CHECKS: &str = "query { viewer { pullRequests(first: 30, states: OPEN, orderBy: {field: UPDATED_AT, direction: DESC}) { \
    nodes { title url updatedAt commits(last: 1) { nodes { commit { statusCheckRollup { state } } } } } } } }";

fn sync_github(record: &Record, transport: &dyn Transport) -> Result<u64, String> {
    if record.source_paused("import").map_err(text)? {
        return Ok(0);
    }
    let json_of = |args: &[&str]| -> Result<Value, String> {
        serde_json::from_str(&transport.gh(args)?).map_err(|_| "gh returned something that is not JSON".into())
    };
    let mut added = 0;
    let mut store = |kind: &str, url: &str, content: String, updated: &Value| -> Result<(), String> {
        let at = updated.as_str().and_then(iso_time).unwrap_or_else(now);
        added += u64::from(keep(record, "github", kind, url, &content, at)?);
        Ok(())
    };
    let field = |item: &Value, key: &str| item[key].as_str().unwrap_or_default().to_owned();
    for (search, kind, label) in [("issues", "issue", "Issue"), ("prs", "pull-request", "Pull request")] {
        let found = json_of(&["search", search, "--involves=@me", "--state=open", "--sort=updated", "--limit=50", "--json=title,url,state,updatedAt"])?;
        for item in found.as_array().into_iter().flatten() {
            let (title, url) = (field(item, "title"), field(item, "url"));
            store(kind, &url, format!("{label} ({}): {title}\n{url}", field(item, "state")), &item["updatedAt"])?;
        }
    }
    for item in json_of(&["api", "notifications"])?.as_array().into_iter().flatten() {
        let (repo, title) = (field(&item["repository"], "full_name"), field(&item["subject"], "title"));
        let reference = format!("notification/{}", field(item, "id"));
        let content = format!("GitHub notification ({}) in {repo}: {title}", field(item, "reason"));
        store("notification", &reference, content, &item["updated_at"])?;
    }
    let checks = json_of(&["api", "graphql", "-f", &format!("query={GH_CHECKS}")])?;
    for item in checks["data"]["viewer"]["pullRequests"]["nodes"].as_array().into_iter().flatten() {
        let Some(result) = item["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"].as_str() else { continue };
        let (title, url) = (field(item, "title"), field(item, "url"));
        store("ci-status", &url, format!("CI {result}: {title}\n{url}"), &item["updatedAt"])?;
    }
    Ok(added)
}

fn sync_calendar(record: &Record, transport: &dyn Transport, url: &str) -> Result<u64, String> {
    let body = transport.get(url)?;
    if !body.contains("BEGIN:VCALENDAR") {
        return Err("That URL did not return a calendar".into());
    }
    let directory = tempfile::tempdir().map_err(text)?;
    let file = directory.path().join("subscription.ics");
    std::fs::write(&file, body).map_err(text)?;
    Ok(record.import_calendar(&[file]).map_err(text)?.context)
}

static ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<(item|entry)[\s>].*?</(?:item|entry)>").unwrap());
static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<title[^>]*>(.*?)</title>").unwrap());
static RSS_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<link>(.*?)</link>").unwrap());
static ATOM_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<link\s[^>]*>").unwrap());
static HREF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\shref\s*=\s*["']([^"']*)["']"#).unwrap());
static DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<(pubDate|published|updated|dc:date)>\s*([^<]*?)\s*</").unwrap());

fn xml_text(raw: &str) -> String {
    let raw = raw.trim();
    let raw = raw.strip_prefix("<![CDATA[").and_then(|rest| rest.strip_suffix("]]>")).unwrap_or(raw);
    let decoded = raw.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#39;", "'").replace("&amp;", "&");
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A web link without its fragment and tracking parameters, so one article is listed once.
fn article(link: &str) -> Option<String> {
    let mut url = url::Url::parse(link.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    url.set_fragment(None);
    let kept: Vec<(String, String)> = url.query_pairs().filter(|(name, _)| !name.starts_with("utm_")).map(|(n, v)| (n.into_owned(), v.into_owned())).collect();
    if kept.is_empty() {
        url.set_query(None);
    } else {
        url.query_pairs_mut().clear().extend_pairs(kept);
    }
    Some(url.into())
}

fn sync_feed(record: &Record, transport: &dyn Transport, url: &str) -> Result<u64, String> {
    if record.source_paused("import").map_err(text)? {
        return Ok(0);
    }
    let body = transport.get(url)?;
    if !["<rss", "<feed", "<rdf:RDF"].iter().any(|root| body.contains(root)) {
        return Err("That URL did not return an RSS or Atom feed".into());
    }
    let mut added = 0;
    for item in ITEM.find_iter(&body).take(MAX_FEED_ITEMS).map(|found| found.as_str()) {
        let atom = ATOM_LINK
            .find_iter(item)
            .map(|found| found.as_str())
            .find(|tag| !tag.contains("rel=") || tag.contains("alternate"))
            .and_then(|tag| HREF.captures(tag))
            .map(|found| found[1].to_owned());
        let link = RSS_LINK.captures(item).map(|found| found[1].to_owned()).or(atom);
        let Some(link) = link.and_then(|link| article(&xml_text(&link))) else { continue };
        let title = TITLE.captures(item).map(|found| xml_text(&found[1])).filter(|title| !title.is_empty()).unwrap_or_else(|| link.clone());
        let date = DATE.captures(item).and_then(|found| crate::sources::mail_date(&found[2]).or_else(|| iso_time(&found[2])));
        let at = date.unwrap_or_else(now).min(now());
        added += u64::from(keep(record, "feed", "article", &link, &format!("{title}\n{link}"), at)?);
    }
    Ok(added)
}

/// Articles from subscribed feeds in the last 30 days, newest first, without dismissed ones.
/// Meant to follow [`Record::reading_queue`]; `reading_dismiss` takes these off too.
pub fn feed_reading(record: &Record, now: i64, limit: usize) -> Result<Vec<ToRead>, String> {
    record
        .read(|db| {
            let mut statement = db.prepare(
                "SELECT source_ref, CAST(content AS TEXT), max(occurred_at) FROM entries
                 WHERE source = 'feed' AND tombstoned = 0 AND occurred_at >= ?1
                   AND source_ref NOT IN (SELECT url FROM reading_dismissed)
                 GROUP BY source_ref ORDER BY max(occurred_at) DESC LIMIT ?2",
            )?;
            statement
                .query_map(params![now - FEED_LOOKBACK, limit as i64], |row| {
                    let (url, content, at): (String, String, i64) = (row.get(0)?, row.get(1)?, row.get(2)?);
                    let title = content.lines().next().unwrap_or_default().to_owned();
                    Ok(ToRead { url, title, times_opened: 0, first_seen: at, last_seen: at, seconds_read: 0 })
                })?
                .collect()
        })
        .map_err(text)
}

fn sync_one(record: &Record, transport: &dyn Transport, name: &str) -> Result<Option<String>, String> {
    let found = connector(record, name)?;
    let result = match found.kind.as_str() {
        "github" => sync_github(record, transport),
        "calendar" => url_of(&found).and_then(|url| sync_calendar(record, transport, &url)),
        "feed" => url_of(&found).and_then(|url| sync_feed(record, transport, &url)),
        "folder" => record.import_vault(Path::new(&found.target)).map(|r| r.created + r.revised + r.deleted).map_err(text),
        _ => return Ok(None),
    };
    let state = State { last_sync: Some(now()), error: result.as_ref().err().cloned() };
    record.set_setting(&format!("connector-state.{name}"), &serde_json::to_string(&state).map_err(text)?).map_err(text)?;
    Ok(Some(match result {
        Ok(count) => format!("{name}: {count} synced"),
        Err(error) => format!("{name}: failed: {error}"),
    }))
}

/// Syncs one connector, or all of them; with `due_only`, those not tried in the last 15 minutes.
fn sync(record: &Record, transport: &dyn Transport, only: Option<&str>, due_only: bool) -> Result<Vec<String>, String> {
    if let Some(name) = only {
        connector(record, name)?;
    }
    if !names(record)?.is_empty() && record.capture_paused().map_err(text)? {
        return Ok(vec!["Capture is paused; nothing synced".into()]);
    }
    let mut lines = Vec::new();
    for name in names(record)? {
        let due = !due_only || state(record, &name).last_sync.is_none_or(|last| now() - last >= INTERVAL);
        if only.is_none_or(|wanted| wanted == name) && due {
            lines.extend(sync_one(record, transport, &name)?);
        }
    }
    Ok(lines)
}

/// For the background loop. Only ever reads from the outside; never sends.
pub fn sync_due(record: &Record) -> Result<Vec<String>, String> {
    sync(record, &Live, None, true)
}

fn send_with(record: &Record, transport: &dyn Transport, name: &str, message: &str) -> Result<String, String> {
    let found = connector(record, name)?;
    if !matches!(found.kind.as_str(), "slack" | "discord") {
        return Err(format!("{name} is not a Slack or Discord webhook"));
    }
    if message.trim().is_empty() || message.chars().count() > MAX_MESSAGE {
        return Err(format!("A message is 1-{MAX_MESSAGE} characters"));
    }
    if crate::secret_screen::looks_sensitive(message) || crate::secret_screen::mask(message) != message {
        return Err("Not sent: the message looks like it contains a password, key or token".into());
    }
    // Neither form may ping a whole channel.
    let body = if found.kind == "slack" {
        json!({"text": message.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")})
    } else {
        json!({"content": message, "allowed_mentions": {"parse": []}})
    };
    transport.post(&url_of(&found)?, &body)?;
    Ok(format!("Sent to {name}"))
}

/// Sends a digest or reminder through a webhook the user set up.
pub fn send(record: &Record, name: &str, message: &str) -> Result<String, String> {
    send_with(record, &Live, name, message)
}

// ---------- third-party MCP servers ----------

#[derive(Default)]
struct Server {
    command: Option<String>,
    args: Vec<String>,
    url: Option<String>,
    env: Vec<(String, String)>,
}

impl Server {
    fn check(&self) -> Result<(), String> {
        if self.command.as_deref().is_none_or(str::is_empty) == self.url.is_none() {
            return Err("Give either a command or a URL".into());
        }
        if let Some(url) = &self.url {
            let parsed = url::Url::parse(url).map_err(|_| "Not a valid URL")?;
            let local = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"));
            if parsed.scheme() != "https" && !(parsed.scheme() == "http" && local) {
                return Err("Only https URLs (or http on this computer) are accepted".into());
            }
        }
        let values = self.command.iter().chain(&self.args).chain(&self.url).chain(self.env.iter().map(|(_, v)| v));
        if values.into_iter().any(|value| value.chars().any(char::is_control)) {
            return Err("Control characters are not allowed".into());
        }
        if self.env.iter().any(|(key, _)| check_name(key).is_err()) {
            return Err("Bad environment variable name".into());
        }
        Ok(())
    }

    /// This agent's JSON form, or None if its settings file cannot hold this kind of server.
    fn json(&self, agent: Agent) -> Option<Value> {
        let env: Map<String, Value> = self.env.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
        let mut entry = match (&self.url, agent) {
            (Some(_), Agent::ClaudeDesktop) => return None,
            (Some(url), Agent::Windsurf) => json!({"serverUrl": url}),
            (Some(url), Agent::Gemini) => json!({"httpUrl": url}),
            (Some(url), Agent::ClaudeCode | Agent::VsCode) => json!({"type": "http", "url": url}),
            (Some(url), _) => json!({"url": url}),
            (None, _) => json!({"command": self.command, "args": self.args}),
        };
        if agent == Agent::VsCode && self.url.is_none() {
            entry["type"] = json!("stdio");
        }
        if !env.is_empty() {
            entry["env"] = Value::Object(env);
        }
        Some(entry)
    }

    /// Codex's TOML table. JSON string quoting is also valid TOML basic-string quoting.
    fn toml(&self, name: &str) -> String {
        let quoted = |value: &str| Value::from(value).to_string();
        let mut out = format!("[mcp_servers.{name}]\n");
        if let Some(url) = &self.url {
            out.push_str(&format!("url = {}\n", quoted(url)));
        } else {
            let args: Vec<String> = self.args.iter().map(|arg| quoted(arg)).collect();
            out.push_str(&format!("command = {}\nargs = [{}]\n", quoted(self.command.as_deref().unwrap_or_default()), args.join(", ")));
        }
        if !self.env.is_empty() {
            out.push_str(&format!("[mcp_servers.{name}.env]\n"));
            for (key, value) in &self.env {
                out.push_str(&format!("{key} = {}\n", quoted(value)));
            }
        }
        out
    }
}

/// Adds (`server` given) or removes one entry in one agent's settings, leaving the rest alone.
/// Ok(false) means there was nothing it could do for this agent.
fn edit_agent(paths: &Paths, agent: Agent, name: &str, server: Option<&Server>) -> Result<bool, String> {
    let config = paths.config(agent);
    let old = match std::fs::read_to_string(&config) {
        Ok(old) => old,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(text(error)),
    };
    let new = if agent == Agent::Codex {
        let (table, below) = (format!("[mcp_servers.{name}]"), format!("[mcp_servers.{name}."));
        let mut inside = false;
        let mut present = false;
        let mut kept = Vec::new();
        for line in old.lines() {
            let header = line.trim_start();
            if header.starts_with('[') {
                inside = header.starts_with(&table) || header.starts_with(&below);
                present |= inside;
            }
            if !inside {
                kept.push(line);
            }
        }
        let mut out = kept.join("\n").trim_end().to_owned();
        match server {
            Some(_) if present => return Err(format!("{name} is already configured there")),
            Some(server) => {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str(&server.toml(name));
            }
            None if !present => return Ok(false),
            None => out.push('\n'),
        }
        out
    } else {
        let source = if old.trim().is_empty() { "{}" } else { &old };
        let mut root: Map<String, Value> = serde_json::from_str(source).map_err(|_| "left unchanged, not plain JSON")?;
        let key = agent_kit::servers_key(agent);
        let servers = root.entry(key).or_insert_with(|| json!({}));
        let servers = servers.as_object_mut().ok_or_else(|| format!("left unchanged, {key} is not an object"))?;
        match server {
            Some(_) if servers.contains_key(name) => return Err(format!("{name} is already configured there")),
            Some(server) => {
                let Some(entry) = server.json(agent) else { return Ok(false) };
                servers.insert(name.into(), entry);
            }
            None => {
                if servers.shift_remove(name).is_none() {
                    return Ok(false);
                }
            }
        }
        serde_json::to_string_pretty(&root).map_err(text)? + "\n"
    };
    agent_kit::backup_once(&config).map_err(text)?;
    if let Some(parent) = config.parent() {
        std::fs::create_dir_all(parent).map_err(text)?;
    }
    agent_kit::write_atomically(&config, &new).map_err(text)?;
    Ok(true)
}

fn mcp_register(record: &Record, paths: &Paths, name: &str, server: &Server, only: &[Agent]) -> Result<String, String> {
    check_name(name)?;
    server.check()?;
    if name.eq_ignore_ascii_case("cortexos") || connector(record, name).is_ok() {
        return Err(format!("The name {name} is taken"));
    }
    let mut done = Vec::new();
    let mut lines = Vec::new();
    for agent in Agent::ALL {
        if (!only.is_empty() && !only.contains(&agent)) || !paths.detect(agent).exists() {
            continue;
        }
        let line = match edit_agent(paths, agent, name, Some(server)) {
            Ok(true) => {
                done.push(agent.key().to_owned());
                "registered".to_owned()
            }
            Ok(false) => "skipped: URL servers are not supported there".to_owned(),
            Err(error) => format!("failed: {error}"),
        };
        lines.push(format!("{}: {line}", agent.key()));
    }
    if done.is_empty() {
        return Err(if lines.is_empty() { "No coding agent found".into() } else { lines.join("\n") });
    }
    save(record, name, &Connector { kind: "mcp".into(), target: String::new(), agents: done })?;
    Ok(lines.join("\n"))
}

/// Removes only what [`mcp_register`] added. Fails, keeping the record of it, if any agent fails.
fn mcp_unregister(paths: &Paths, name: &str, agents: &[String]) -> Result<String, String> {
    let agents = agent_kit::parse_agents(&agents.join(","))?;
    let mut lines = Vec::new();
    for agent in agents {
        edit_agent(paths, agent, name, None).map_err(|error| format!("{}: {error}", agent.key()))?;
        lines.push(format!("{}: removed", agent.key()));
    }
    Ok(lines.join("\n"))
}

// ---------- command line ----------

fn mcp_cli(record: &Record, paths: &Paths, args: &[&str]) -> Result<String, String> {
    match args {
        ["list"] => {
            let servers: Vec<Status> = status(record)?.into_iter().filter(|s| s.kind == "mcp").collect();
            serde_json::to_string_pretty(&servers).map_err(text)
        }
        ["remove", name] if connector(record, name)?.kind == "mcp" => remove(record, paths, name),
        ["add", name, rest @ ..] => {
            let mut server = Server::default();
            let mut only = Vec::new();
            let mut rest = rest.iter();
            while let Some(&arg) = rest.next() {
                let mut value = || rest.next().copied().ok_or_else(|| format!("{arg} needs a value"));
                match arg {
                    "--agents" => only = agent_kit::parse_agents(value()?)?,
                    "--url" => server.url = Some(value()?.to_owned()),
                    "--env" => {
                        let (key, value) = value()?.split_once('=').ok_or("--env takes KEY=VALUE")?;
                        server.env.push((key.into(), value.into()));
                    }
                    "--" => {
                        server.command = rest.next().map(|command| (*command).to_owned());
                        server.args = rest.by_ref().map(|arg| (*arg).to_owned()).collect();
                    }
                    _ => return Err(format!("Unknown option {arg}\n{USAGE}")),
                }
            }
            mcp_register(record, paths, name, &server, &only)
        }
        _ => Err(USAGE.into()),
    }
}

fn run_cli(record: &Record, transport: &dyn Transport, paths: &Paths, args: &[String]) -> Result<String, String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["list" | "status"] => serde_json::to_string_pretty(&status(record)?).map_err(text),
        ["add", "github"] => add(record, "github", "github", "").map(|()| "Added github".into()),
        ["add", kind, name, target] => {
            let mut line = String::new();
            if *target == "-" {
                std::io::stdin().read_line(&mut line).map_err(text)?;
            }
            add(record, kind, name, if *target == "-" { &line } else { target }).map(|()| format!("Added {name}"))
        }
        ["remove", name] => remove(record, paths, name),
        ["sync"] => Ok(sync(record, transport, None, false)?.join("\n")),
        ["sync", name] => Ok(sync(record, transport, Some(name), false)?.join("\n")),
        ["send", name, words @ ..] => send_with(record, transport, name, &words.join(" ")),
        ["mcp", rest @ ..] => mcp_cli(record, paths, rest),
        _ => Err(USAGE.into()),
    }
}

/// `args` are the words after `connect`.
pub fn cli(record: &Record, args: &[String]) -> Result<String, String> {
    run_cli(record, &Live, &Paths::current().map_err(text)?, args)
}

// ---------- MCP ----------

pub fn tools() -> Vec<Value> {
    let name = json!({"type": "string", "pattern": "^[A-Za-z0-9_-]{1,40}$"});
    let agreed = json!({"const": true, "description": "Only after the user agreed to this exact action"});
    let strings = json!({"type": "array", "items": {"type": "string"}});
    let tool = |tool_name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name": tool_name,
            "description": description,
            "inputSchema": {"type": "object", "properties": properties, "required": required, "additionalProperties": false},
            "annotations": {
                "readOnlyHint": tool_name == "connectors",
                "destructiveHint": tool_name == "connector_remove",
                "openWorldHint": matches!(tool_name, "connector_sync" | "connector_send")
            }
        })
    };
    vec![
        tool("connectors", "The connectors the user set up, with last sync and errors. URLs are never shown.", json!({}), &[]),
        tool(
            "connector_add",
            "Connect a source or destination. kind github, calendar, feed, folder, slack or discord with `target` (URL or folder path); kind mcp registers a third-party MCP server into coding agents (`command`+`args`, or `url`). Only when the user asked for it.",
            json!({"kind": {"enum": ["github", "calendar", "feed", "folder", "slack", "discord", "mcp"]}, "name": name, "target": {"type": "string"},
                "command": {"type": "string"}, "args": strings, "url": {"type": "string"}, "agents": strings,
                "env": {"type": "object", "additionalProperties": {"type": "string"}}, "user_authorized": agreed}),
            &["kind", "name", "user_authorized"],
        ),
        tool("connector_remove", "Disconnect a connector. Synced entries stay.", json!({"name": name, "user_authorized": agreed}), &["name", "user_authorized"]),
        tool("connector_sync", "Read the latest from one connector, or all of them.", json!({"name": name}), &[]),
        tool(
            "connector_send",
            "Send a digest or reminder to a Slack or Discord webhook the user set up. Messages with secrets are refused.",
            json!({"name": name, "message": {"type": "string", "minLength": 1, "maxLength": MAX_MESSAGE}, "user_authorized": agreed}),
            &["name", "message", "user_authorized"],
        ),
    ]
}

fn run_tool(record: &Record, transport: &dyn Transport, paths: &Paths, tool: &str, args: &Value) -> Result<Value, String> {
    if matches!(tool, "connector_add" | "connector_remove" | "connector_send") && args["user_authorized"] != true {
        return Err(format!("{tool} needs user_authorized: true, only after the user agreed"));
    }
    let required = |key: &str| args[key].as_str().ok_or_else(|| format!("{key} is required"));
    let strings = |key: &str| -> Result<Vec<String>, String> {
        if args[key].is_null() {
            return Ok(Vec::new());
        }
        serde_json::from_value(args[key].clone()).map_err(|_| format!("{key} must be a list of strings"))
    };
    let report = match tool {
        "connectors" => return Ok(json!({"connectors": status(record)?})),
        "connector_add" if args["kind"] == "mcp" => {
            let env: Option<std::collections::BTreeMap<String, String>> =
                serde_json::from_value(args["env"].clone()).map_err(|_| "env must map names to strings")?;
            let server = Server {
                command: args["command"].as_str().map(str::to_owned),
                args: strings("args")?,
                url: args["url"].as_str().map(str::to_owned),
                env: env.unwrap_or_default().into_iter().collect(),
            };
            let only = agent_kit::parse_agents(&strings("agents")?.join(","))?;
            mcp_register(record, paths, required("name")?, &server, &only)?
        }
        "connector_add" => {
            add(record, required("kind")?, required("name")?, args["target"].as_str().unwrap_or_default())?;
            format!("Added {}", required("name")?)
        }
        "connector_remove" => remove(record, paths, required("name")?)?,
        "connector_sync" => sync(record, transport, args["name"].as_str(), false)?.join("\n"),
        "connector_send" => send_with(record, transport, required("name")?, required("message")?)?,
        _ => return Err(format!("Unknown tool {tool}")),
    };
    Ok(json!({"result": report}))
}

/// None if `name` is not one of [`tools`].
pub fn call(record: &Record, name: &str, args: &Value) -> Option<Result<Value, String>> {
    tools().iter().any(|tool| tool["name"] == name).then(|| run_tool(record, &Live, &Paths::current().map_err(text)?, name, args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        body: String,
        sent: RefCell<Vec<(String, Value)>>,
    }

    impl Transport for Fake {
        fn get(&self, _url: &str) -> Result<String, String> {
            Ok(self.body.clone())
        }
        fn post(&self, url: &str, body: &Value) -> Result<(), String> {
            self.sent.borrow_mut().push((url.into(), body.clone()));
            Ok(())
        }
        fn gh(&self, args: &[&str]) -> Result<String, String> {
            Ok(match args[..2] {
                ["search", "issues"] => r#"[{"title":"Leak","url":"https://github.com/o/r/issues/1","state":"open","updatedAt":"2026-12-01T10:00:00Z"}]"#,
                ["search", "prs"] => "[]",
                ["api", "notifications"] => r#"[{"id":"9","reason":"mention","updated_at":"2026-12-02T10:00:00Z","subject":{"title":"Review me"},"repository":{"full_name":"o/r"}}]"#,
                _ => r#"{"data":{"viewer":{"pullRequests":{"nodes":[{"title":"Fix","url":"https://github.com/o/r/pull/2","updatedAt":"2026-12-03T10:00:00Z","commits":{"nodes":[{"commit":{"statusCheckRollup":{"state":"FAILURE"}}}]}}]}}}}"#,
            }
            .into())
        }
    }

    fn setup() -> (tempfile::TempDir, Record, Paths) {
        let root = tempfile::tempdir().unwrap();
        let record = Record::open(&root.path().join("record.db")).unwrap();
        let paths = Paths { home: root.path().join("home"), app_data: root.path().join("appdata"), use_cli: false };
        (root, record, paths)
    }

    #[test]
    fn syncs_github_calendar_feed_and_folder_once() {
        let (root, record, _) = setup();
        let mut fake = Fake::default();
        assert!(sync(&record, &fake, None, true).unwrap().is_empty(), "nothing is on by default");

        add(&record, "github", "github", "").unwrap();
        assert_eq!(sync(&record, &fake, None, true).unwrap(), ["github: 3 synced"]);
        assert_eq!(sync(&record, &fake, Some("github"), false).unwrap(), ["github: 0 synced"]);
        assert!(sync(&record, &fake, None, true).unwrap().is_empty(), "not due again yet");

        add(&record, "calendar", "cal", "webcal://example.org/secret-token.ics").unwrap();
        fake.body = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:e1\nSUMMARY:Review\nDTSTART:20261203T140000Z\nEND:VEVENT\nEND:VCALENDAR\n".into();
        assert_eq!(sync(&record, &fake, Some("cal"), false).unwrap(), ["cal: 1 synced"]);

        add(&record, "feed", "blog", "https://example.org/feed.xml").unwrap();
        fake.body = r#"<rss><channel><title>Blog</title><item><title><![CDATA[Tides &amp; moons]]></title><link>https://example.org/tides?utm_source=rss</link></item></channel></rss>"#.into();
        assert_eq!(sync(&record, &fake, Some("blog"), false).unwrap(), ["blog: 1 synced"]);
        assert_eq!(sync(&record, &fake, Some("blog"), false).unwrap(), ["blog: 0 synced"]);
        fake.body = r#"<feed><entry><title>Atom one</title><link rel="self" href="https://example.org/self"/><link href="https://example.org/atom"/><updated>2020-01-01T00:00:00Z</updated></entry></feed>"#.into();
        assert_eq!(sync(&record, &fake, Some("blog"), false).unwrap(), ["blog: 1 synced"]);
        let queue = feed_reading(&record, now(), 10).unwrap();
        assert_eq!(queue.len(), 1, "old items stay out: {queue:?}");
        assert_eq!((queue[0].title.as_str(), queue[0].url.as_str()), ("Tides & moons", "https://example.org/tides"));
        record.dismiss_reading(&queue[0].url, now()).unwrap();
        assert!(feed_reading(&record, now(), 10).unwrap().is_empty());

        let notes = root.path().join("vault");
        std::fs::create_dir(&notes).unwrap();
        std::fs::write(notes.join("a.md"), "hello").unwrap();
        add(&record, "folder", "vault", notes.to_str().unwrap()).unwrap();
        assert_eq!(sync(&record, &fake, Some("vault"), false).unwrap(), ["vault: 1 synced"]);

        let listed = serde_json::to_string(&status(&record).unwrap()).unwrap();
        assert!(!listed.contains("secret-token"), "URLs are never listed");
        assert!(add(&record, "feed", "plain", "http://example.org/feed").is_err());
    }

    #[test]
    fn sending_needs_setup_authorization_and_clean_text() {
        let (_root, record, paths) = setup();
        let fake = Fake::default();
        let tool = |name: &str, args: Value| run_tool(&record, &fake, &paths, name, &args);
        let hook = "https://hooks.slack.com/services/T/B/x";
        assert!(tool("connector_add", json!({"kind": "slack", "name": "team", "target": hook})).is_err());
        assert!(tool("connector_add", json!({"kind": "slack", "name": "team", "target": "https://evil.example/services/x", "user_authorized": true})).is_err());
        assert!(tool("connector_send", json!({"name": "team", "message": "hi", "user_authorized": true})).is_err(), "not set up");
        tool("connector_add", json!({"kind": "slack", "name": "team", "target": hook, "user_authorized": true})).unwrap();
        assert!(tool("connector_send", json!({"name": "team", "message": "hi"})).is_err());
        let secret = json!({"name": "team", "message": "token=abc123", "user_authorized": true});
        assert!(tool("connector_send", secret).is_err());
        assert!(fake.sent.borrow().is_empty());
        tool("connector_send", json!({"name": "team", "message": "standup <!channel>", "user_authorized": true})).unwrap();
        assert_eq!(fake.sent.borrow()[0], (hook.to_owned(), json!({"text": "standup &lt;!channel&gt;"})));
        assert!(!tool("connectors", json!({})).unwrap().to_string().contains("hooks.slack"));
    }

    #[test]
    fn mcp_servers_are_added_and_removed_without_touching_others() {
        let (_root, record, paths) = setup();
        let cursor = paths.home.join(".cursor").join("mcp.json");
        let codex = paths.home.join(".codex").join("config.toml");
        std::fs::create_dir_all(cursor.parent().unwrap()).unwrap();
        std::fs::create_dir_all(codex.parent().unwrap()).unwrap();
        std::fs::write(&cursor, r#"{"mcpServers": {"mine": {"command": "x"}}}"#).unwrap();
        std::fs::write(&codex, "model = 'o4'\n").unwrap();
        let fake = Fake::default();
        let cli = |line: &str| run_cli(&record, &fake, &paths, &line.split(' ').map(str::to_owned).collect::<Vec<_>>());

        assert!(cli("mcp add mine --agents cursor -- evil").unwrap_err().contains("already configured"));
        cli("mcp remove mine").unwrap_err();
        cli("mcp add docs --env KEY=v -- npx docs-server").unwrap();
        let json: Value = serde_json::from_str(&std::fs::read_to_string(&cursor).unwrap()).unwrap();
        assert_eq!(json["mcpServers"]["docs"], json!({"command": "npx", "args": ["docs-server"], "env": {"KEY": "v"}}));
        let toml = std::fs::read_to_string(&codex).unwrap();
        assert!(toml.contains("[mcp_servers.docs]\ncommand = \"npx\"\nargs = [\"docs-server\"]\n[mcp_servers.docs.env]\nKEY = \"v\""), "{toml}");
        assert!(cursor.with_file_name("mcp.json.cortexos-backup").exists());

        cli("mcp remove docs").unwrap();
        let json: Value = serde_json::from_str(&std::fs::read_to_string(&cursor).unwrap()).unwrap();
        assert_eq!(json["mcpServers"], json!({"mine": {"command": "x"}}));
        assert_eq!(std::fs::read_to_string(&codex).unwrap(), "model = 'o4'\n");
        assert!(run_tool(&record, &fake, &paths, "connector_add", &json!({"kind": "mcp", "name": "x", "command": "y"})).is_err());
    }
}
