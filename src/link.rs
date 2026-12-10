//! Device linking: one always-on hub, and spokes (laptops, other PCs) that stream their record to
//! it and receive everyone else's. There is no cloud and no relay: devices talk directly over the
//! LAN, or over a private network such as Tailscale, and only to devices the user paired.
//!
//! Pairing: `--link-pair NAME` on the hub prints a one-time code holding a link ID and a 128-bit
//! secret; `--link-join CODE HOST` on the spoke stores it. The secret never crosses the network.
//!
//! Each session, both sides send a random nonce and an ephemeral X25519 key. Session keys come
//! from HKDF over the pairing secret and the X25519 result, salted with both nonces (the shape of
//! TLS 1.3's PSK+DHE mode). Each side proves it holds the secret with an HMAC over the whole
//! handshake, so a device without the code learns nothing and can't impersonate either end.
//! Every frame after that is ChaCha20-Poly1305 with a per-direction counter nonce, so frames can't
//! be read, altered, replayed or reordered, and a stolen code doesn't unlock earlier sessions.
//!
//! Sync is cursor-based, so a spoke that was offline catches up where it stopped (its outbox is
//! the record itself):
//! 1. push: the spoke's own new entries (T1 and T2, already secret-screened where they were
//!    captured), its finished moments with their per-app split, and its deletions;
//! 2. pull: everything the hub has that the spoke doesn't: the hub's own entries and other
//!    spokes', and every deletion.
//!
//! The hub records who sent what: an entry's `device` comes from the authenticated link, never
//! from what the peer claims. Deletions (tombstones, retention, discard windows) are logged by
//! trigger and propagate both ways, so deleting something deletes it everywhere. Moments stay
//! moments: per-device five-minute summaries, never raw events.

use crate::Record;
use crate::source::SourceResult;
use ring::{aead, agreement, hkdf, hmac, rand::SecureRandom, rand::SystemRandom};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

const MAGIC: &[u8; 4] = b"CXL1";
pub const DEFAULT_PORT: u16 = 47821;
const BATCH: i64 = 500;
const MAX_FRAME: usize = 16 << 20;
const MAX_CONNECTIONS: usize = 8;

#[derive(Debug, serde::Serialize)]
pub struct LinkInfo {
    pub id: String,
    /// The other device's name.
    pub name: String,
    /// What the other device is to this one.
    pub role: String,
    pub address: Option<String>,
    pub last_sync: Option<i64>,
}

#[derive(Debug, Default, serde::Serialize)]
pub struct SyncReport {
    pub hub: String,
    pub pushed_entries: u64,
    pub pushed_moments: u64,
    pub pushed_deletions: u64,
    pub pulled_entries: u64,
    pub pulled_deletions: u64,
    /// Edits, tags and folder filings.
    pub pushed_changes: u64,
    pub pulled_changes: u64,
    /// This device took the hub's whole-capture pause (it changed more recently).
    pub pause_adopted: bool,
}

/// A folder's name path ("Projects/Harbour"), or None when it no longer exists. A slash inside
/// a name travels as U+2215 (division slash).
fn folder_path(db: &rusqlite::Connection, id: i64) -> rusqlite::Result<Option<String>> {
    let mut names = Vec::new();
    let mut current = Some(id);
    while let Some(folder) = current {
        if names.len() > 32 {
            break; // A parent cycle; real folders are never that deep.
        }
        let row: Option<(String, Option<i64>)> = db
            .query_row("SELECT name, parent_id FROM folders WHERE id = ?1", [folder], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        let Some((name, parent)) = row else { return Ok(None) };
        names.push(name.replace('/', "\u{2215}"));
        current = parent;
    }
    names.reverse();
    Ok(Some(names.join("/")))
}

/// The folder at a name path, created along the way when `create` is set.
fn resolve_folder(db: &rusqlite::Connection, path: &str, create: bool) -> rusqlite::Result<Option<i64>> {
    let mut parent: Option<i64> = None;
    for name in path.split('/').filter(|name| !name.is_empty()).take(32) {
        let name = name.replace('\u{2215}', "/");
        let found: Option<i64> = db
            .query_row(
                "SELECT id FROM folders WHERE name = ?1 AND parent_id IS ?2 ORDER BY id LIMIT 1",
                params![name, parent],
                |row| row.get(0),
            )
            .optional()?;
        parent = Some(match found {
            Some(id) => id,
            None if create => {
                db.execute("INSERT INTO folders (name, parent_id) VALUES (?1, ?2)", params![name, parent])?;
                db.last_insert_rowid()
            }
            None => return Ok(None),
        });
    }
    Ok(parent)
}

pub(crate) fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

pub(crate) fn random<const N: usize>() -> SourceResult<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new().fill(&mut bytes).map_err(|_| "No system randomness")?;
    Ok(bytes)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn unhex(text: &str) -> SourceResult<Vec<u8>> {
    if text.len() % 2 != 0 {
        return Err("Bad hex".into());
    }
    (0..text.len()).step_by(2).map(|i| Ok(u8::from_str_radix(&text[i..i + 2], 16)?)).collect()
}

const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

fn base32(bytes: &[u8]) -> String {
    let mut out = String::new();
    let (mut buffer, mut bits) = (0u32, 0);
    for byte in bytes {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(BASE32[(buffer >> bits & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(BASE32[(buffer << (5 - bits) & 31) as usize] as char);
    }
    out
}

fn unbase32(text: &str) -> SourceResult<Vec<u8>> {
    let mut out = Vec::new();
    let (mut buffer, mut bits) = (0u32, 0);
    for c in text.chars().filter(|c| !matches!(c, '-' | ' ')) {
        let value = BASE32
            .iter()
            .position(|b| *b as char == c.to_ascii_uppercase())
            .ok_or("The code has a character that isn't in it")? as u32;
        buffer = (buffer << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Ok(out)
}

const STD64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub(crate) fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= chunk.len() { STD64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

pub(crate) fn unbase64(text: &str) -> SourceResult<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut buffer, mut bits) = (0u32, 0);
    for c in text.bytes().filter(|c| *c != b'=') {
        let value = STD64.iter().position(|b| *b == c).ok_or("Bad base64")? as u32;
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Ok(out)
}

/// This device's name, as other devices see it.
pub fn device_name(record: &Record) -> SourceResult<String> {
    if let Some(name) = record.setting("device_name")? {
        return Ok(name);
    }
    let name = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "this device".into());
    Ok(name.chars().filter(|c| !c.is_control()).take(64).collect())
}

struct Link {
    id: String,
    name: String,
    address: Option<String>,
    secret: Vec<u8>,
}

impl Record {
    pub fn set_device_name(&self, name: &str) -> SourceResult<()> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
            return Err("A device name is 1 to 64 printable characters".into());
        }
        self.set_setting("device_name", name)
    }

    /// On the hub: adds a spoke and returns the code to enter on it.
    pub fn link_pair(&self, spoke_name: &str) -> SourceResult<String> {
        let spoke_name = spoke_name.trim();
        if spoke_name.is_empty() || spoke_name.chars().count() > 64 || spoke_name == device_name(self)? {
            return Err("Give the new device a name (1 to 64 characters) different from this one".into());
        }
        let id = random::<8>()?;
        let secret = random::<16>()?;
        let sealed = crate::google::seal(&secret)?;
        self.writer
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO device_links (id, name, role, secret) VALUES (?1, ?2, 'spoke', ?3)",
                params![hex(&id), spoke_name, sealed],
            )
            .map_err(|_| "A device with that name is already linked")?;
        let code = base32(&[&id[..], &secret[..]].concat());
        Ok(format!("cx1-{}", code.as_bytes().chunks(5).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("-")))
    }

    /// On a spoke: stores the hub's code and address. The hub's name is learned on first sync.
    pub fn link_join(&self, code: &str, address: &str) -> SourceResult<String> {
        let bytes = unbase32(code.trim().strip_prefix("cx1-").ok_or("A link code starts with cx1-")?)?;
        if bytes.len() != 24 {
            return Err("That link code is incomplete".into());
        }
        let has_port = if address.starts_with('[') { address.contains("]:") } else { address.matches(':').count() == 1 };
        let address = if has_port {
            address.to_owned()
        } else {
            format!("{address}:{DEFAULT_PORT}")
        };
        let id = hex(&bytes[..8]);
        self.writer.lock().unwrap().execute(
            "INSERT INTO device_links (id, name, role, address, secret) VALUES (?1, 'hub', 'hub', ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET address = excluded.address",
            params![id, address, crate::google::seal(&bytes[8..])?],
        )?;
        Ok(id)
    }

    pub fn link_list(&self) -> SourceResult<Vec<LinkInfo>> {
        Ok(self.read(|db| {
            let mut statement = db.prepare("SELECT id, name, role, address, last_sync FROM device_links ORDER BY role, name")?;
            statement
                .query_map([], |row| {
                    Ok(LinkInfo { id: row.get(0)?, name: row.get(1)?, role: row.get(2)?, address: row.get(3)?, last_sync: row.get(4)? })
                })?
                .collect()
        })?)
    }

    /// Forgets a link. Its secret is deleted, so the other device can no longer connect.
    pub fn link_remove(&self, id: &str) -> SourceResult<bool> {
        Ok(self.writer.lock().unwrap().execute("DELETE FROM device_links WHERE id = ?1 OR name = ?1", [id])? > 0)
    }

    fn link(&self, id: &str) -> SourceResult<Option<Link>> {
        let row: Option<(String, String, Option<String>, String)> = self.read(|db| {
            db.query_row("SELECT id, name, address, secret FROM device_links WHERE id = ?1", [id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .optional()
        })?;
        row.map(|(id, name, address, secret)| Ok(Link { id, name, address, secret: crate::google::unseal(&secret)? })).transpose()
    }

    pub(crate) fn cursor(&self, id: &str, column: &str) -> SourceResult<i64> {
        Ok(self.read(|db| db.query_row(&format!("SELECT {column} FROM device_links WHERE id = ?1"), [id], |row| row.get(0)))?)
    }

    pub(crate) fn set_cursor(&self, id: &str, column: &str, value: i64) -> SourceResult<()> {
        self.writer.lock().unwrap().execute(&format!("UPDATE device_links SET {column} = ?2 WHERE id = ?1"), params![id, value])?;
        Ok(())
    }

    /// This device's own entries after `after`, for pushing.
    pub(crate) fn own_entries(&self, after: i64, device: Option<&str>, exclude: Option<&str>) -> SourceResult<(Vec<Value>, i64)> {
        Ok(self.read(|db| {
            let mut statement = db.prepare_cached(
                "SELECT id, source, source_ref, kind, tier, occurred_at, content, content_hash, device, tombstoned
                 FROM entries WHERE id > ?1 ORDER BY id LIMIT ?2",
            )?;
            let mut last = after;
            let mut out = Vec::new();
            let rows = statement.query_map(params![after, BATCH], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, Vec<u8>>(6)?,
                    row.get::<_, Vec<u8>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, bool>(9)?,
                ))
            })?;
            for row in rows {
                let (id, source, source_ref, kind, tier, occurred_at, content, hash, origin, tombstoned) = row?;
                last = id;
                // A spoke pushes only what it captured; the hub sends a spoke everything but its own.
                let skip = tombstoned
                    || match device {
                        None => origin.is_some(),
                        Some(_) => origin.as_deref() == exclude,
                    };
                if skip {
                    continue;
                }
                out.push(json!({
                    "source": source, "source_ref": source_ref, "kind": kind, "tier": tier,
                    "occurred_at": occurred_at, "content": base64(&content), "hash": hex(&hash),
                    "device": origin.as_deref().or(device),
                }));
            }
            Ok((out, last))
        })?)
    }

    pub(crate) fn deletions_after(&self, after: i64) -> SourceResult<(Vec<String>, i64)> {
        Ok(self.read(|db| {
            let mut statement = db.prepare_cached("SELECT id, content_hash FROM deleted_hashes WHERE id > ?1 ORDER BY id LIMIT ?2")?;
            let rows: Vec<(i64, Vec<u8>)> = statement.query_map(params![after, BATCH * 4], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<Result<_, _>>()?;
            let last = rows.last().map_or(after, |row| row.0);
            Ok((rows.iter().map(|(_, hash)| hex(hash)).collect(), last))
        })?)
    }

    /// Logged edits, tags and folder filings after `after`. A spoke sends only its own (`device`
    /// None); the hub sends a spoke everything that didn't come from that spoke.
    pub(crate) fn changes_after(&self, after: i64, device: Option<&str>, exclude: Option<&str>) -> SourceResult<(Vec<Value>, i64)> {
        Ok(self.read(|db| {
            let mut statement = db.prepare_cached(
                "SELECT id, entry_hash, change, CAST(value AS BLOB), device FROM link_changes WHERE id > ?1 ORDER BY id LIMIT ?2",
            )?;
            let rows: Vec<(i64, Vec<u8>, String, Vec<u8>, Option<String>)> = statement
                .query_map(params![after, BATCH], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)))?
                .collect::<Result<_, _>>()?;
            let last = rows.last().map_or(after, |row| row.0);
            let mut out = Vec::new();
            for (_, hash, change, value, origin) in rows {
                let skip = match device {
                    None => origin.is_some(),
                    Some(_) => origin.as_deref() == exclude,
                };
                if skip {
                    continue;
                }
                let value = if change.ends_with("folder") {
                    let id: i64 = String::from_utf8_lossy(&value).parse().unwrap_or_default();
                    match folder_path(db, id)? {
                        Some(path) => path.into_bytes(),
                        None => continue, // The folder was deleted since.
                    }
                } else {
                    value
                };
                out.push(json!({
                    "hash": hex(&hash), "change": change, "value": base64(&value),
                    "device": origin.as_deref().or(device),
                }));
            }
            Ok((out, last))
        })?)
    }

    /// Applies changes from a linked device. Entries this device doesn't have (deleted, or not
    /// synced) are skipped. Each applied change is logged under its origin device, so the hub
    /// relays it to the other spokes and nobody sends it back.
    pub(crate) fn receive_changes(&self, changes: &[Value], forced_device: Option<&str>) -> SourceResult<u64> {
        let mut writer = self.writer.lock().unwrap();
        let transaction = writer.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        transaction.execute("INSERT OR IGNORE INTO link_applying (one) VALUES (1)", [])?;
        let mut applied = 0;
        for change in changes {
            let hash = unhex(change["hash"].as_str().unwrap_or_default())?;
            let value = unbase64(change["value"].as_str().unwrap_or_default())?;
            let kind = change["change"].as_str().unwrap_or_default();
            let device = forced_device.or(change["device"].as_str()).ok_or("Change without a device")?;
            if hash.len() != 32 || !matches!(kind, "version" | "tag" | "untag" | "folder" | "unfolder") {
                return Err("Malformed change from linked device".into());
            }
            let entry: Option<i64> = transaction
                .query_row("SELECT id FROM entries WHERE content_hash = ?1 AND tombstoned = 0", [&hash], |row| row.get(0))
                .optional()?;
            let Some(entry) = entry else { continue };
            let text = || String::from_utf8(value.clone()).map_err(|_| "Tag or folder name is not UTF-8");
            let (changed, logged): (bool, Vec<u8>) = match kind {
                "version" => {
                    let current: Vec<u8> = transaction.query_row(
                        "SELECT coalesce((SELECT content FROM entry_versions WHERE entry_id = ?1 ORDER BY id DESC LIMIT 1),
                                         (SELECT content FROM entries WHERE id = ?1))",
                        [entry],
                        |row| row.get(0),
                    )?;
                    let new = current != value;
                    if new {
                        transaction.execute(
                            "INSERT INTO entry_versions (entry_id, content, editor) VALUES (?1, ?2, ?3)",
                            params![entry, value, format!("linked:{device}")],
                        )?;
                    }
                    (new, value.clone())
                }
                "tag" | "untag" => {
                    let name = text()?;
                    if name.is_empty() || name.len() > 200 {
                        return Err("Malformed tag from linked device".into());
                    }
                    transaction.execute("INSERT OR IGNORE INTO tags (name) VALUES (?1)", [&name])?;
                    let tag: i64 = transaction.query_row("SELECT id FROM tags WHERE name = ?1", [&name], |row| row.get(0))?;
                    let rows = if kind == "tag" {
                        transaction.execute("INSERT OR IGNORE INTO entry_tags (entry_id, tag_id) VALUES (?1, ?2)", [entry, tag])?
                    } else {
                        transaction.execute("DELETE FROM entry_tags WHERE entry_id = ?1 AND tag_id = ?2", [entry, tag])?
                    };
                    (rows > 0, value.clone())
                }
                _ => {
                    let path = text()?;
                    let Some(folder) = resolve_folder(&transaction, &path, kind == "folder")? else { continue };
                    let rows = if kind == "folder" {
                        transaction.execute("INSERT OR IGNORE INTO entry_folders (entry_id, folder_id) VALUES (?1, ?2)", [entry, folder])?
                    } else {
                        transaction.execute("DELETE FROM entry_folders WHERE entry_id = ?1 AND folder_id = ?2", [entry, folder])?
                    };
                    (rows > 0, folder.to_string().into_bytes())
                }
            };
            if changed {
                transaction.execute(
                    "INSERT INTO link_changes (entry_hash, change, value, device) VALUES (?1, ?2, ?3, ?4)",
                    params![hash, kind, logged, device],
                )?;
                applied += 1;
            }
        }
        transaction.execute("DELETE FROM link_applying", [])?;
        transaction.commit()?;
        Ok(applied)
    }

    pub(crate) fn own_moments(&self, after: i64) -> SourceResult<(Vec<Value>, i64)> {
        let finished = now() - 300;
        Ok(self.read(|db| {
            let mut statement = db.prepare_cached(
                "SELECT m.start, m.dominant_app, m.dominant_title, m.idle_seconds,
                        coalesce((SELECT json_group_array(json_array(app, seconds)) FROM moment_apps WHERE moment_start = m.start), '[]')
                 FROM moments m WHERE m.start > ?1 AND m.start <= ?2 ORDER BY m.start LIMIT ?3",
            )?;
            let rows: Vec<(i64, String, String, i64, String)> = statement
                .query_map(params![after, finished, BATCH], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)))?
                .collect::<Result<_, _>>()?;
            let last = rows.last().map_or(after, |row| row.0);
            let moments = rows
                .into_iter()
                .map(|(start, app, title, idle, apps)| {
                    json!({"start": start, "app": app, "title": title, "idle": idle,
                           "apps": serde_json::from_str::<Value>(&apps).unwrap_or_default()})
                })
                .collect();
            Ok((moments, last))
        })?)
    }

    /// Stores entries and deletions from another device. Returns (entries added, deletions applied).
    pub(crate) fn receive(&self, entries: &[Value], deletions: &[Value], forced_device: Option<&str>) -> SourceResult<(u64, u64)> {
        let mut writer = self.writer.lock().unwrap();
        let transaction = writer.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut added = 0;
        let mut deleted = 0;
        {
            let mut insert = transaction.prepare_cached(
                "INSERT INTO entries (source, source_ref, kind, tier, occurred_at, content, content_hash, device)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8
                 WHERE NOT EXISTS (SELECT 1 FROM deleted_hashes WHERE content_hash = ?7)
                 ON CONFLICT(content_hash) DO NOTHING",
            )?;
            for entry in entries {
                let hash = unhex(entry["hash"].as_str().unwrap_or_default())?;
                let tier = entry["tier"].as_i64().unwrap_or(0);
                if hash.len() != 32 || !(1..=2).contains(&tier) {
                    return Err("Malformed entry from linked device".into());
                }
                let device = forced_device.or(entry["device"].as_str()).ok_or("Entry without a device")?;
                added += insert.execute(params![
                    entry["source"].as_str().unwrap_or("linked"),
                    entry["source_ref"].as_str().unwrap_or_default(),
                    entry["kind"].as_str().unwrap_or("entry"),
                    tier,
                    entry["occurred_at"].as_i64().unwrap_or_default(),
                    unbase64(entry["content"].as_str().unwrap_or_default())?,
                    hash,
                    device,
                ])? as u64;
            }
            let mut tombstone = transaction.prepare_cached("UPDATE entries SET tombstoned = 1 WHERE content_hash = ?1 AND tombstoned = 0")?;
            let mut log = transaction.prepare_cached("INSERT OR IGNORE INTO deleted_hashes (content_hash) VALUES (?1)")?;
            for hash in deletions {
                let hash = unhex(hash.as_str().unwrap_or_default())?;
                if hash.len() != 32 {
                    return Err("Malformed deletion from linked device".into());
                }
                deleted += tombstone.execute([&hash])? as u64;
                log.execute([&hash])?;
            }
        }
        transaction.commit()?;
        Ok((added, deleted))
    }

    pub(crate) fn receive_moments(&self, device: &str, moments: &[Value]) -> SourceResult<u64> {
        let mut writer = self.writer.lock().unwrap();
        let transaction = writer.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut stored = 0;
        {
            let mut insert = transaction.prepare_cached(
                "INSERT INTO device_moments (device, start, dominant_app, dominant_title, idle_seconds, apps_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(device, start) DO UPDATE SET dominant_app = excluded.dominant_app,
                    dominant_title = excluded.dominant_title, idle_seconds = excluded.idle_seconds, apps_json = excluded.apps_json",
            )?;
            for moment in moments {
                let start = moment["start"].as_i64().ok_or("Malformed moment")?;
                let apps: Vec<Value> = moment["apps"]
                    .as_array()
                    .map(|apps| apps.iter().take(16).filter(|a| a[0].is_string() && a[1].is_i64()).cloned().collect())
                    .unwrap_or_default();
                stored += insert.execute(params![
                    device,
                    start,
                    moment["app"].as_str().unwrap_or_default(),
                    moment["title"].as_str().unwrap_or_default(),
                    moment["idle"].as_i64().unwrap_or(0).clamp(0, 300),
                    Value::Array(apps).to_string(),
                ])? as u64;
            }
        }
        transaction.commit()?;
        Ok(stored)
    }

    /// On a spoke: one full exchange with every hub it is linked to.
    pub fn link_sync(&self) -> SourceResult<Vec<Result<SyncReport, String>>> {
        let hubs: Vec<String> = self.read(|db| {
            let mut statement = db.prepare("SELECT id FROM device_links WHERE role = 'hub'")?;
            statement.query_map([], |row| row.get(0))?.collect()
        })?;
        Ok(hubs.iter().map(|id| self.sync_with(id).map_err(|error| error.to_string())).collect())
    }

    fn sync_with(&self, id: &str) -> SourceResult<SyncReport> {
        let link = self.link(id)?.ok_or("Unknown link")?;
        let address = link.address.clone().ok_or("This link has no hub address")?;
        let socket = address.to_socket_addrs()?.next().ok_or("Could not resolve the hub's address")?;
        let stream = TcpStream::connect_timeout(&socket, Duration::from_secs(10))?;
        let mut channel = Channel::client(stream, &link)?;
        let mut report = SyncReport::default();

        // The whole-capture pause travels with the greeting; an older hub ignores it.
        let hello = channel.request(&json!({"hello": device_name(self)?, "pause": self.pause_state()?}))?;
        if let Ok(pause) = serde_json::from_value::<crate::source::PauseState>(hello["pause"].clone()) {
            report.pause_adopted = self.adopt_pause_state(&pause)?;
        }
        let hub = hello["device"].as_str().unwrap_or("hub").chars().take(64).collect::<String>();
        if hub != link.name {
            self.writer.lock().unwrap().execute("UPDATE device_links SET name = ?2 WHERE id = ?1", params![link.id, hub])?;
        }
        report.hub = hub.clone();

        loop {
            let (entries, entry_cursor) = self.own_entries(self.cursor(id, "pushed_entry")?, None, None)?;
            let (moments, moment_cursor) = self.own_moments(self.cursor(id, "pushed_moment")?)?;
            let (deletions, deletion_cursor) = self.deletions_after(self.cursor(id, "pushed_deletion")?)?;
            let moved = entry_cursor != self.cursor(id, "pushed_entry")?
                || moment_cursor != self.cursor(id, "pushed_moment")?
                || deletion_cursor != self.cursor(id, "pushed_deletion")?;
            if !moved {
                break;
            }
            channel.request(&json!({"push": {"entries": entries, "moments": moments, "deletions": deletions}}))?;
            report.pushed_entries += entries.len() as u64;
            report.pushed_moments += moments.len() as u64;
            report.pushed_deletions += deletions.len() as u64;
            // Cursors move only after the hub confirmed, so a dropped connection resends.
            self.set_cursor(id, "pushed_entry", entry_cursor)?;
            self.set_cursor(id, "pushed_moment", moment_cursor)?;
            self.set_cursor(id, "pushed_deletion", deletion_cursor)?;
        }

        // Changes go after all entries, so the entries they refer to are already there.
        loop {
            let after = self.cursor(id, "pushed_change")?;
            let (changes, next) = self.changes_after(after, None, None)?;
            if next == after {
                break;
            }
            channel.request(&json!({"push_changes": changes}))?;
            report.pushed_changes += changes.len() as u64;
            self.set_cursor(id, "pushed_change", next)?;
        }

        loop {
            let (after_entry, after_deletion) = (self.cursor(id, "pulled_entry")?, self.cursor(id, "pulled_deletion")?);
            let reply = channel.request(&json!({"pull": {"after_entry": after_entry, "after_deletion": after_deletion}}))?;
            let entries = reply["entries"].as_array().cloned().unwrap_or_default();
            let deletions = reply["deletions"].as_array().cloned().unwrap_or_default();
            let (added, deleted) = self.receive(&entries, &deletions, None)?;
            report.pulled_entries += added;
            report.pulled_deletions += deleted;
            let (next_entry, next_deletion) = (reply["next_entry"].as_i64().unwrap_or(after_entry), reply["next_deletion"].as_i64().unwrap_or(after_deletion));
            self.set_cursor(id, "pulled_entry", next_entry)?;
            self.set_cursor(id, "pulled_deletion", next_deletion)?;
            if next_entry == after_entry && next_deletion == after_deletion {
                break;
            }
        }
        loop {
            let after = self.cursor(id, "pulled_change")?;
            let reply = channel.request(&json!({"pull_changes": after}))?;
            let changes = reply["changes"].as_array().cloned().unwrap_or_default();
            report.pulled_changes += self.receive_changes(&changes, None)?;
            let next = reply["next"].as_i64().unwrap_or(after);
            self.set_cursor(id, "pulled_change", next)?;
            if next == after {
                break;
            }
        }
        let _ = channel.send(&json!({"bye": true}));
        self.set_cursor(id, "last_sync", now())?;
        Ok(report)
    }

    /// On the hub: answers linked spokes until `stop` is set.
    pub fn link_serve(&self, listener: TcpListener, stop: &AtomicBool) -> SourceResult<()> {
        listener.set_nonblocking(true)?;
        let active = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            while !stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, peer)) => {
                        if active.load(Ordering::Relaxed) >= MAX_CONNECTIONS {
                            continue;
                        }
                        active.fetch_add(1, Ordering::Relaxed);
                        let active = &active;
                        scope.spawn(move || {
                            if let Err(error) = self.answer(stream) {
                                eprintln!("Link from {peer} ended: {error}");
                            }
                            active.fetch_sub(1, Ordering::Relaxed);
                        });
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(200)),
                    Err(error) => eprintln!("Link listener: {error}"),
                }
            }
        });
        Ok(())
    }

    fn answer(&self, stream: TcpStream) -> SourceResult<()> {
        stream.set_nonblocking(false)?;
        let (mut channel, link) = Channel::server(stream, |id| self.link(id).ok().flatten())?;
        let hub = device_name(self)?;
        loop {
            let Ok(message) = channel.receive() else { return Ok(()) };
            let reply = if message.get("hello").is_some() {
                if let Ok(pause) = serde_json::from_value::<crate::source::PauseState>(message["pause"].clone()) {
                    self.adopt_pause_state(&pause)?;
                }
                json!({"device": hub, "pause": self.pause_state()?})
            } else if let Some(push) = message.get("push") {
                let entries = push["entries"].as_array().cloned().unwrap_or_default();
                let deletions = push["deletions"].as_array().cloned().unwrap_or_default();
                let moments = push["moments"].as_array().cloned().unwrap_or_default();
                // Provenance comes from the link the spoke authenticated with.
                let (added, deleted) = self.receive(&entries, &deletions, Some(&link.name))?;
                let moments = self.receive_moments(&link.name, &moments)?;
                json!({"added": added, "deleted": deleted, "moments": moments})
            } else if let Some(pull) = message.get("pull") {
                let after_entry = pull["after_entry"].as_i64().unwrap_or(0);
                let after_deletion = pull["after_deletion"].as_i64().unwrap_or(0);
                let (entries, next_entry) = self.own_entries(after_entry, Some(&hub), Some(&link.name))?;
                let (deletions, next_deletion) = self.deletions_after(after_deletion)?;
                json!({"entries": entries, "deletions": deletions, "next_entry": next_entry, "next_deletion": next_deletion})
            } else if let Some(changes) = message.get("push_changes") {
                let changes = changes.as_array().cloned().unwrap_or_default();
                json!({"applied": self.receive_changes(&changes, Some(&link.name))?})
            } else if let Some(after) = message.get("pull_changes") {
                let (changes, next) = self.changes_after(after.as_i64().unwrap_or(0), Some(&hub), Some(&link.name))?;
                json!({"changes": changes, "next": next})
            } else if message.get("bye").is_some() {
                self.set_cursor(&link.id, "last_sync", now())?;
                return Ok(());
            } else {
                return Err("Unknown request".into());
            };
            channel.send(&reply)?;
        }
    }
}

struct Len(usize);

impl hkdf::KeyType for Len {
    fn len(&self) -> usize {
        self.0
    }
}

/// An authenticated, encrypted connection to a linked device.
struct Channel {
    stream: TcpStream,
    send_key: aead::LessSafeKey,
    receive_key: aead::LessSafeKey,
    sent: u64,
    received: u64,
}

struct Keys {
    auth: hmac::Key,
    client_to_server: aead::LessSafeKey,
    server_to_client: aead::LessSafeKey,
}

fn derive(secret: &[u8], shared: &[u8], client_nonce: &[u8], server_nonce: &[u8]) -> SourceResult<Keys> {
    let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, &[client_nonce, server_nonce].concat());
    let prk = salt.extract(&[secret, shared].concat());
    let mut okm = [0u8; 96];
    prk.expand(&[b"cortexos link v1".as_slice()], Len(96)).and_then(|okm_| okm_.fill(&mut okm)).map_err(|_| "Key derivation failed")?;
    let key = |bytes: &[u8]| -> SourceResult<aead::LessSafeKey> {
        Ok(aead::LessSafeKey::new(aead::UnboundKey::new(&aead::CHACHA20_POLY1305, bytes).map_err(|_| "Bad key")?))
    };
    Ok(Keys {
        auth: hmac::Key::new(hmac::HMAC_SHA256, &okm[..32]),
        client_to_server: key(&okm[32..64])?,
        server_to_client: key(&okm[64..])?,
    })
}

fn ephemeral() -> SourceResult<(agreement::EphemeralPrivateKey, [u8; 32])> {
    let private = agreement::EphemeralPrivateKey::generate(&agreement::X25519, &SystemRandom::new()).map_err(|_| "No X25519 key")?;
    let public: [u8; 32] = private.compute_public_key().map_err(|_| "No X25519 key")?.as_ref().try_into()?;
    Ok((private, public))
}

fn agree(private: agreement::EphemeralPrivateKey, peer: &[u8]) -> SourceResult<Vec<u8>> {
    agreement::agree_ephemeral(private, &agreement::UnparsedPublicKey::new(&agreement::X25519, peer), |shared| shared.to_vec())
        .map_err(|_| "Key agreement failed".into())
}

impl Channel {
    fn client(mut stream: TcpStream, link: &Link) -> SourceResult<Channel> {
        stream.set_read_timeout(Some(Duration::from_secs(60)))?;
        stream.set_write_timeout(Some(Duration::from_secs(60)))?;
        let nonce = random::<32>()?;
        let (private, public) = ephemeral()?;
        let mut hello = Vec::with_capacity(76);
        hello.extend_from_slice(MAGIC);
        hello.extend_from_slice(&unhex(&link.id)?);
        hello.extend_from_slice(&nonce);
        hello.extend_from_slice(&public);
        stream.write_all(&hello)?;
        let mut reply = [0u8; 96];
        stream.read_exact(&mut reply)?;
        let (server_nonce, server_public, server_proof) = (&reply[..32], &reply[32..64], &reply[64..]);
        let keys = derive(&link.secret, &agree(private, server_public)?, &nonce, server_nonce)?;
        let transcript = [&hello[..], &reply[..64]].concat();
        hmac::verify(&keys.auth, &[b"server".as_slice(), &transcript].concat(), server_proof)
            .map_err(|_| "The hub could not prove it holds this link's secret")?;
        stream.write_all(hmac::sign(&keys.auth, &[b"client".as_slice(), &transcript].concat()).as_ref())?;
        Ok(Channel { stream, send_key: keys.client_to_server, receive_key: keys.server_to_client, sent: 0, received: 0 })
    }

    fn server(mut stream: TcpStream, find: impl Fn(&str) -> Option<Link>) -> SourceResult<(Channel, Link)> {
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(60)))?;
        let mut hello = [0u8; 76];
        stream.read_exact(&mut hello)?;
        if &hello[..4] != MAGIC {
            return Err("Not a cortexOS link".into());
        }
        let link = find(&hex(&hello[4..12])).ok_or("Unknown link")?;
        let nonce = random::<32>()?;
        let (private, public) = ephemeral()?;
        let keys = derive(&link.secret, &agree(private, &hello[44..76])?, &hello[12..44], &nonce)?;
        let mut reply = Vec::with_capacity(96);
        reply.extend_from_slice(&nonce);
        reply.extend_from_slice(&public);
        let transcript = [&hello[..], &reply[..]].concat();
        reply.extend_from_slice(hmac::sign(&keys.auth, &[b"server".as_slice(), &transcript].concat()).as_ref());
        stream.write_all(&reply)?;
        let mut proof = [0u8; 32];
        stream.read_exact(&mut proof)?;
        hmac::verify(&keys.auth, &[b"client".as_slice(), &transcript].concat(), &proof)
            .map_err(|_| "The device could not prove it holds this link's secret")?;
        stream.set_read_timeout(Some(Duration::from_secs(300)))?;
        Ok((Channel { stream, send_key: keys.server_to_client, receive_key: keys.client_to_server, sent: 0, received: 0 }, link))
    }

    fn nonce(counter: u64) -> aead::Nonce {
        let mut bytes = [0u8; 12];
        bytes[4..].copy_from_slice(&counter.to_be_bytes());
        aead::Nonce::assume_unique_for_key(bytes)
    }

    fn send(&mut self, message: &Value) -> SourceResult<()> {
        let mut buffer = serde_json::to_vec(message)?;
        if buffer.len() > MAX_FRAME {
            return Err("Frame too large".into());
        }
        self.send_key
            .seal_in_place_append_tag(Self::nonce(self.sent), aead::Aad::empty(), &mut buffer)
            .map_err(|_| "Encryption failed")?;
        self.sent += 1;
        self.stream.write_all(&(buffer.len() as u32).to_be_bytes())?;
        self.stream.write_all(&buffer)?;
        Ok(())
    }

    fn receive(&mut self) -> SourceResult<Value> {
        let mut length = [0u8; 4];
        self.stream.read_exact(&mut length)?;
        let length = u32::from_be_bytes(length) as usize;
        if length > MAX_FRAME + 16 {
            return Err("Frame too large".into());
        }
        let mut buffer = vec![0u8; length];
        self.stream.read_exact(&mut buffer)?;
        let plain = self
            .receive_key
            .open_in_place(Self::nonce(self.received), aead::Aad::empty(), &mut buffer)
            .map_err(|_| "A frame failed authentication")?;
        self.received += 1;
        Ok(serde_json::from_slice(plain)?)
    }

    fn request(&mut self, message: &Value) -> SourceResult<Value> {
        self.send(message)?;
        self.receive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribution, Entry, Moment, Tier};

    fn record(directory: &tempfile::TempDir, name: &str) -> Record {
        let record = Record::open(&directory.path().join(format!("{name}.db"))).unwrap();
        record.set_device_name(name).unwrap();
        record
    }

    fn note(record: &Record, text: &str, at: i64) -> i64 {
        record
            .import(&[Entry {
                source: "import",
                source_ref: text,
                kind: "note",
                default_tier: Tier::Authored,
                attribution: Attribution::default(),
                occurred_at: at,
                content: text,
            }])
            .unwrap()[0]
    }

    fn texts(record: &Record) -> Vec<(String, Option<String>)> {
        record
            .read(|db| {
                let mut statement = db.prepare("SELECT CAST(content AS TEXT), device FROM entries WHERE tombstoned = 0 ORDER BY content")?;
                statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect()
            })
            .unwrap()
    }

    #[test]
    fn spokes_share_through_the_hub_and_deletions_follow() {
        let directory = tempfile::tempdir().unwrap();
        let hub = record(&directory, "desktop");
        let laptop = record(&directory, "laptop");
        let work = record(&directory, "work-pc");
        note(&hub, "hub note", 100);
        let laptop_note = note(&laptop, "laptop note", 200);
        note(&work, "work note", 300);
        laptop
            .write_moment(&Moment {
                start: 600,
                dominant_app: "game",
                dominant_title: "Match",
                titles: &["Match"],
                clipboard_digest: None,
                screenshot_ids: &[],
                keystrokes: 0,
                idle_seconds: 0,
                apps: &[("game", 280), ("discord", 20)],
                attribution: Attribution::default(),
            })
            .unwrap();

        let laptop_code = hub.link_pair("laptop").unwrap();
        let work_code = hub.link_pair("work-pc").unwrap();
        assert!(hub.link_pair("laptop").is_err(), "names are unique");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        laptop.link_join(&laptop_code, &address).unwrap();
        work.link_join(&work_code.to_lowercase(), &address).unwrap();

        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| hub.link_serve(listener, &stop).unwrap());

            let report = laptop.link_sync().unwrap().remove(0).unwrap();
            assert_eq!((report.hub.as_str(), report.pushed_entries, report.pushed_moments, report.pulled_entries), ("desktop", 1, 1, 1));
            let report = work.link_sync().unwrap().remove(0).unwrap();
            assert_eq!((report.pushed_entries, report.pulled_entries), (1, 2));
            // The laptop now gets the work PC's note; nothing is sent twice.
            let report = laptop.link_sync().unwrap().remove(0).unwrap();
            assert_eq!((report.pushed_entries, report.pulled_entries), (0, 1));

            let hub_view = texts(&hub);
            assert_eq!(hub_view, [
                ("hub note".into(), None),
                ("laptop note".into(), Some("laptop".into())),
                ("work note".into(), Some("work-pc".into())),
            ]);
            assert_eq!(texts(&laptop), [
                ("hub note".into(), Some("desktop".into())),
                ("laptop note".into(), None),
                ("work note".into(), Some("work-pc".into())),
            ]);
            // The laptop's moment reached the hub, with its app split.
            let usage = hub.app_usage(0, 1200, 10).unwrap();
            assert_eq!((usage[0].app.as_str(), usage[0].seconds), ("game", 280));

            // Deleting on the laptop deletes on the hub, then on the work PC.
            laptop.writer.lock().unwrap().execute("UPDATE entries SET tombstoned = 1 WHERE id = ?1", [laptop_note]).unwrap();
            let report = laptop.link_sync().unwrap().remove(0).unwrap();
            assert_eq!(report.pushed_deletions, 1);
            assert!(!texts(&hub).iter().any(|(text, _)| text == "laptop note"));
            work.link_sync().unwrap().remove(0).unwrap();
            assert!(!texts(&work).iter().any(|(text, _)| text == "laptop note"));

            // Edits, tags and folder filings on one spoke reach the hub, then the other spoke.
            let hub_note = |record: &Record| -> i64 {
                record.read(|db| db.query_row("SELECT id FROM entries WHERE CAST(content AS TEXT) = 'hub note'", [], |row| row.get(0))).unwrap()
            };
            {
                let writer = laptop.writer.lock().unwrap();
                let id = hub_note(&laptop);
                writer.execute("INSERT INTO entry_versions (entry_id, content, editor) VALUES (?1, CAST('hub note, edited' AS BLOB), 'user')", [id]).unwrap();
                writer.execute("INSERT INTO tags (name) VALUES ('harbour')", []).unwrap();
                writer.execute("INSERT INTO entry_tags (entry_id, tag_id) SELECT ?1, id FROM tags WHERE name = 'harbour'", [id]).unwrap();
                writer.execute("INSERT INTO folders (name) VALUES ('Projects')", []).unwrap();
                writer.execute("INSERT INTO folders (name, parent_id) SELECT 'Sensors', id FROM folders WHERE name = 'Projects'", []).unwrap();
                writer.execute("INSERT INTO entry_folders (entry_id, folder_id) SELECT ?1, id FROM folders WHERE name = 'Sensors'", [id]).unwrap();
            }
            let report = laptop.link_sync().unwrap().remove(0).unwrap();
            assert_eq!(report.pushed_changes, 3);
            let report = work.link_sync().unwrap().remove(0).unwrap();
            assert_eq!(report.pulled_changes, 3);
            for record in [&hub, &work] {
                let (latest, tag, folder): (String, String, String) = record
                    .read(|db| {
                        db.query_row(
                            "SELECT (SELECT CAST(content AS TEXT) FROM entry_versions WHERE entry_id = ?1 ORDER BY id DESC LIMIT 1),
                                    (SELECT t.name FROM entry_tags et JOIN tags t ON t.id = et.tag_id WHERE et.entry_id = ?1),
                                    (SELECT p.name || '/' || f.name FROM entry_folders ef JOIN folders f ON f.id = ef.folder_id
                                     JOIN folders p ON p.id = f.parent_id WHERE ef.entry_id = ?1)",
                            [hub_note(record)],
                            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                        )
                    })
                    .unwrap();
                assert_eq!((latest.as_str(), tag.as_str(), folder.as_str()), ("hub note, edited", "harbour", "Projects/Sensors"));
            }
            // Nothing echoes back: the laptop gets none of its own changes, and a second pass is empty.
            let report = laptop.link_sync().unwrap().remove(0).unwrap();
            assert_eq!((report.pushed_changes, report.pulled_changes), (0, 0));
            // Untagging on the work PC follows to the hub and the laptop.
            work.writer.lock().unwrap().execute("DELETE FROM entry_tags", []).unwrap();
            assert_eq!(work.link_sync().unwrap().remove(0).unwrap().pushed_changes, 1);
            assert_eq!(laptop.link_sync().unwrap().remove(0).unwrap().pulled_changes, 1);
            let tags: i64 = laptop.read(|db| db.query_row("SELECT count(*) FROM entry_tags", [], |row| row.get(0))).unwrap();
            assert_eq!(tags, 0);

            // Private mode on the laptop reaches the hub, then the work PC; nothing echoes back.
            laptop.pause_capture_for(30).unwrap();
            assert!(laptop.capture_paused().unwrap());
            assert!(!laptop.link_sync().unwrap().remove(0).unwrap().pause_adopted);
            assert!(hub.capture_paused().unwrap());
            assert!(work.link_sync().unwrap().remove(0).unwrap().pause_adopted);
            assert!(work.capture_paused().unwrap());
            assert_eq!(work.pause_state().unwrap(), laptop.pause_state().unwrap());
            assert!(!work.link_sync().unwrap().remove(0).unwrap().pause_adopted);
            // A pause stamped far in the future (a wrong clock) is refused.
            let mut wrong = laptop.pause_state().unwrap();
            wrong.changed_at += 10 * 86_400;
            assert!(!work.adopt_pause_state(&wrong).unwrap());

            // A removed link can no longer connect.
            assert!(hub.link_remove("work-pc").unwrap());
            assert!(work.link_sync().unwrap().remove(0).is_err());
            stop.store(true, Ordering::Relaxed);
        });
    }

    #[test]
    fn a_wrong_secret_or_a_tampered_frame_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let hub = record(&directory, "desktop");
        let spoke = record(&directory, "laptop");
        let code = hub.link_pair("laptop").unwrap();
        // Same link ID, different secret.
        let mut forged = unbase32(code.strip_prefix("cx1-").unwrap()).unwrap();
        forged[20] ^= 1;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        spoke.link_join(&format!("cx1-{}", base32(&forged)), &address).unwrap();
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| hub.link_serve(listener, &stop).unwrap());
            let error = spoke.link_sync().unwrap().remove(0).unwrap_err();
            assert!(error.contains("prove"), "{error}");
            stop.store(true, Ordering::Relaxed);
        });
        assert!(texts(&hub).is_empty());

        // Frames: a flipped bit or a replayed frame fails authentication.
        let secret = [7u8; 16];
        let keys = derive(&secret, &[1; 32], &[2; 32], &[3; 32]).unwrap();
        let mut frame = b"{\"hello\":1}".to_vec();
        keys.client_to_server.seal_in_place_append_tag(Channel::nonce(0), aead::Aad::empty(), &mut frame).unwrap();
        let mut flipped = frame.clone();
        flipped[0] ^= 1;
        assert!(keys.client_to_server.open_in_place(Channel::nonce(0), aead::Aad::empty(), &mut flipped).is_err());
        let mut replayed = frame.clone();
        assert!(keys.client_to_server.open_in_place(Channel::nonce(1), aead::Aad::empty(), &mut replayed).is_err());
        assert!(keys.client_to_server.open_in_place(Channel::nonce(0), aead::Aad::empty(), &mut frame).is_ok());
    }

    #[test]
    fn codes_round_trip() {
        assert_eq!(unbase32(&base32(b"hello world, 24 bytes!!!")).unwrap(), b"hello world, 24 bytes!!!");
        assert_eq!(unbase64(&base64(b"\x00\xffab\x10")).unwrap(), b"\x00\xffab\x10");
        assert_eq!(base64(b"hi"), "aGk=");
    }
}
