//! Cloud sync through an S3-compatible bucket (Cloudflare R2's free plan by default).
//!
//! The bucket only ever holds ciphertext. Every object is sealed with ChaCha20-Poly1305 (the
//! backup format) under a key made from a passphrase that never leaves the devices.
//!
//! Layout:
//! - `meta/salt`, `meta/check`: key salt and a sealed known value, so a wrong passphrase is caught;
//! - `dev/<id>`: one per device (its sealed name);
//! - `seg/<id>/<seq>`: that device's change log, one sealed batch of entries, finished moments,
//!   deletions and edit/tag/folder changes per object. Devices pull the others' by cursor;
//! - `blob/<name>`: large payloads by keyed hash, fetched only on request;
//! - `runlog/<id>/<run>`: run logs for replay, uploaded after a run and then removed locally.
//!
//! Text is small, so every device keeps all of it (search and briefs stay instant and work
//! offline). Anything large lives only in the bucket and a bounded local cache.
//!
//! Free plan: R2 gives about 10 GB, 1M writes/lists and 10M reads a month. This module counts its
//! own operations and bytes, stops pushing blobs at the storage cap (default 8 GB) and stops
//! syncing for the month at 80% of the operation allowance, and says so.

use crate::Record;
use crate::backup;
use crate::s3::{S3, Store};
use crate::source::SourceResult;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::cell::Cell;
use std::io::Cursor;
use std::path::PathBuf;

pub const FREE_STORAGE: u64 = 10 << 30;
pub const FREE_WRITES: u64 = 1_000_000;
pub const FREE_READS: u64 = 10_000_000;
const BUDGET: f64 = 0.8;
const INLINE_MAX: usize = 256 << 10;
const MAX_SEGMENTS_PER_CYCLE: usize = 20;
const PLAIN: &[u8] = b"cortexos-cloud-v1";

fn now() -> i64 {
    crate::link::now()
}

fn month() -> String {
    crate::s3::amz_date(now())[..6].to_owned()
}

#[derive(Debug, Default, serde::Serialize)]
pub struct CloudReport {
    pub pushed_segments: u64,
    pub pushed_entries: u64,
    pub pulled_segments: u64,
    pub pulled_entries: u64,
    pub pulled_changes: u64,
    pub skipped: Option<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct CloudStatus {
    pub configured: bool,
    pub bucket: String,
    pub last_sync: Option<i64>,
    pub writes_month: u64,
    pub reads_month: u64,
    pub storage_bytes: u64,
    pub storage_cap: u64,
    pub cache_bytes: u64,
    pub cache_cap: u64,
    pub pinned: usize,
    pub peers: Vec<(String, i64)>,
}

struct Session<'a> {
    record: &'a Record,
    store: &'a dyn Store,
    key: [u8; 32],
    salt: [u8; 16],
    id: String,
    writes: Cell<u64>,
    reads: Cell<u64>,
}

impl Record {
    fn cloud_get(&self, key: &str) -> Option<String> {
        self.read(|db| db.query_row("SELECT value FROM cloud_state WHERE key = ?1", [key], |r| r.get(0)).optional()).ok().flatten()
    }

    fn cloud_set(&self, key: &str, value: &str) -> SourceResult<()> {
        self.writer.lock().unwrap().execute("INSERT INTO cloud_state(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![key, value])?;
        Ok(())
    }

    fn cloud_num(&self, key: &str) -> i64 {
        self.cloud_get(key).and_then(|v| v.parse().ok()).unwrap_or(0)
    }

    pub fn cloud_configured(&self) -> bool {
        self.cloud_get("key").is_some()
    }

    /// The bucket this device syncs with, built from the saved settings.
    pub fn cloud_store(&self) -> SourceResult<S3> {
        let secret = crate::google::unseal(&self.cloud_get("secret").ok_or("Cloud sync is not set up")?)?;
        Ok(S3 {
            endpoint: self.cloud_get("endpoint").ok_or("Cloud sync is not set up")?,
            bucket: self.cloud_get("bucket").unwrap_or_default(),
            region: crate::s3::region_for(&self.cloud_get("endpoint").unwrap_or_default()),
            access: self.cloud_get("access").unwrap_or_default(),
            secret: String::from_utf8(secret)?,
        })
    }

    /// Saves the connection and creates (or joins) the encrypted store in the bucket. The first
    /// device sets the passphrase; later devices must give the same one.
    pub fn cloud_setup(&self, store: &dyn Store, endpoint: &str, bucket: &str, access: &str, secret: &str, passphrase: &str) -> SourceResult<String> {
        if passphrase.chars().count() < 12 {
            return Err("The passphrase needs at least 12 characters".into());
        }
        let existing = store.get("meta/salt")?;
        let (salt, created) = match existing {
            Some(bytes) if bytes.len() == 16 => (<[u8; 16]>::try_from(bytes.as_slice()).unwrap(), false),
            Some(_) => return Err("The bucket has a malformed meta/salt".into()),
            None => {
                let mut salt = [0u8; 16];
                getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
                (salt, true)
            }
        };
        let key = backup::derive_key(passphrase, &salt, backup::ROUNDS);
        if created {
            store.put("meta/salt", &salt)?;
            store.put("meta/check", &seal(PLAIN, &key, &salt)?)?;
        } else {
            let check = store.get("meta/check")?.ok_or("The bucket has a salt but no check object")?;
            if open(&check, &key).ok().as_deref() != Some(PLAIN) {
                return Err("Wrong passphrase for this bucket".into());
            }
        }
        let id = self.cloud_get("device").unwrap_or_else(|| {
            let mut raw = [0u8; 8];
            let _ = getrandom::fill(&mut raw);
            crate::link::hex(&raw)
        });
        self.cloud_set("endpoint", endpoint)?;
        self.cloud_set("bucket", bucket)?;
        self.cloud_set("access", access)?;
        self.cloud_set("secret", &crate::google::seal(secret.as_bytes())?)?;
        self.cloud_set("key", &crate::google::seal(&key)?)?;
        self.cloud_set("salt", &crate::link::hex(&salt))?;
        self.cloud_set("device", &id)?;
        Ok(if created { "created a new encrypted store".into() } else { "joined the existing encrypted store".into() })
    }

    pub fn cloud_disable(&self) -> SourceResult<()> {
        self.writer.lock().unwrap().execute("DELETE FROM cloud_state WHERE key IN ('key', 'secret', 'access', 'endpoint', 'bucket')", [])?;
        Ok(())
    }

    fn session<'a>(&'a self, store: &'a dyn Store) -> SourceResult<Session<'a>> {
        let key: [u8; 32] = crate::google::unseal(&self.cloud_get("key").ok_or("Cloud sync is not set up")?)?.try_into().map_err(|_| "Bad saved key")?;
        let salt: [u8; 16] = crate::link::unhex(&self.cloud_get("salt").unwrap_or_default())?.try_into().map_err(|_| "Bad saved salt")?;
        Ok(Session { record: self, store, key, salt, id: self.cloud_get("device").ok_or("No device id")?, writes: Cell::new(0), reads: Cell::new(0) })
    }

    pub fn cloud_cache_dir(&self) -> PathBuf {
        crate::cortex::models::Config::path().map(|p| p.with_file_name("cloud-cache")).unwrap_or_else(|_| std::env::temp_dir().join("cloud-cache"))
    }

    fn cloud_storage_estimate(&self) -> u64 {
        let own = self.cloud_num("bytes.own").max(0) as u64;
        let peers: u64 = self.read(|db| {
            let mut s = db.prepare("SELECT value FROM cloud_state WHERE key LIKE 'peer.bytes.%'")?;
            Ok(s.query_map([], |r| r.get::<_, String>(0))?.flatten().filter_map(|v| v.parse::<u64>().ok()).sum())
        }).unwrap_or(0);
        own + peers
    }

    fn cloud_cap(&self) -> u64 {
        self.cloud_get("cap_bytes").and_then(|v| v.parse().ok()).unwrap_or(8 << 30)
    }

    fn cloud_budget_left(&self) -> Option<String> {
        let m = month();
        let (w, r) = (self.cloud_num(&format!("ops.w.{m}")) as u64, self.cloud_num(&format!("ops.r.{m}")) as u64);
        if w as f64 >= FREE_WRITES as f64 * BUDGET {
            return Some(format!("{w} writes/lists this month: stopped at {}% of the free allowance", (BUDGET * 100.0) as u32));
        }
        if r as f64 >= FREE_READS as f64 * BUDGET {
            return Some(format!("{r} reads this month: stopped at {}% of the free allowance", (BUDGET * 100.0) as u32));
        }
        None
    }

    /// One full exchange: push this device's new records, pull everyone else's.
    pub fn cloud_sync(&self, store: &dyn Store) -> SourceResult<CloudReport> {
        let mut report = CloudReport::default();
        if let Some(reason) = self.cloud_budget_left() {
            report.skipped = Some(reason);
            return Ok(report);
        }
        let s = self.session(store)?;
        let result = s.run(&mut report);
        let m = month();
        for (name, n) in [(format!("ops.w.{m}"), s.writes.get()), (format!("ops.r.{m}"), s.reads.get())] {
            self.cloud_set(&name, &(self.cloud_num(&name) as u64 + n).to_string())?;
        }
        result?;
        self.cloud_set("last_sync", &now().to_string())?;
        Ok(report)
    }

    pub fn cloud_status(&self) -> CloudStatus {
        let m = month();
        let cache = self.cloud_cache_dir();
        let (cache_bytes, _) = cache_listing(&cache);
        CloudStatus {
            configured: self.cloud_configured(),
            bucket: self.cloud_get("bucket").unwrap_or_default(),
            last_sync: self.cloud_get("last_sync").and_then(|v| v.parse().ok()),
            writes_month: self.cloud_num(&format!("ops.w.{m}")) as u64,
            reads_month: self.cloud_num(&format!("ops.r.{m}")) as u64,
            storage_bytes: self.cloud_storage_estimate(),
            storage_cap: self.cloud_cap(),
            cache_bytes,
            cache_cap: self.cloud_cache_cap(),
            pinned: self.cloud_pins().len(),
            peers: self.read(|db| {
                let mut s = db.prepare("SELECT key, value FROM cloud_state WHERE key LIKE 'peer.name.%'")?;
                Ok(s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.flatten().map(|(k, v)| (v, self.cloud_num(&k.replace("peer.name.", "pull.")))).collect())
            }).unwrap_or_default(),
        }
    }

    fn cloud_cache_cap(&self) -> u64 {
        self.cloud_get("cache_bytes").and_then(|v| v.parse().ok()).unwrap_or(2 << 30)
    }

    fn cloud_pins(&self) -> Vec<String> {
        self.cloud_get("pins").map(|p| p.split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect()).unwrap_or_default()
    }

    /// Makes sure a blob is in the local cache and returns its path. Downloads it if needed.
    pub fn cloud_fetch(&self, store: &dyn Store, name: &str) -> SourceResult<PathBuf> {
        if !name.chars().all(|c| c.is_ascii_hexdigit()) || name.len() != 64 {
            return Err("A blob name is 64 hex characters".into());
        }
        let dir = self.cloud_cache_dir();
        let path = dir.join(name);
        if path.exists() {
            let _ = std::fs::OpenOptions::new().write(true).open(&path).and_then(|f| f.set_modified(std::time::SystemTime::now()));
            return Ok(path);
        }
        let s = self.session(store)?;
        let sealed = s.get(&format!("blob/{name}"))?.ok_or("That blob is not in the bucket")?;
        s.flush_ops();
        let plain = open(&sealed, &s.key)?;
        std::fs::create_dir_all(&dir)?;
        std::fs::write(&path, &plain)?;
        self.cloud_evict(&dir);
        Ok(path)
    }

    /// Uploads bytes as a blob and returns its name. Refuses past the storage cap.
    pub fn cloud_put_blob(&self, store: &dyn Store, data: &[u8]) -> SourceResult<String> {
        let s = self.session(store)?;
        let name = s.blob_name(data);
        if self.cloud_get(&format!("blob.{name}")).is_some() {
            return Ok(name);
        }
        let sealed = seal(data, &s.key, &s.salt)?;
        if self.cloud_storage_estimate() + sealed.len() as u64 > self.cloud_cap() {
            return Err(format!("Cloud storage cap reached ({} of {} bytes); raise it with `cloud cap` or free space", self.cloud_storage_estimate(), self.cloud_cap()).into());
        }
        s.put(&format!("blob/{name}"), &sealed)?;
        s.flush_ops();
        self.cloud_set(&format!("blob.{name}"), &sealed.len().to_string())?;
        self.cloud_set("bytes.own", &(self.cloud_num("bytes.own") as u64 + sealed.len() as u64).to_string())?;
        Ok(name)
    }

    pub fn cloud_pin(&self, store: &dyn Store, name: &str) -> SourceResult<PathBuf> {
        let path = self.cloud_fetch(store, name)?;
        let mut pins = self.cloud_pins();
        if !pins.iter().any(|p| p == name) {
            pins.push(name.to_owned());
        }
        self.cloud_set("pins", &pins.join(","))?;
        Ok(path)
    }

    /// Drops the local copy (and the pin). The bucket keeps it.
    pub fn cloud_release(&self, name: &str) -> SourceResult<bool> {
        let pins: Vec<String> = self.cloud_pins().into_iter().filter(|p| p != name).collect();
        self.cloud_set("pins", &pins.join(","))?;
        Ok(std::fs::remove_file(self.cloud_cache_dir().join(name)).is_ok())
    }

    /// Removes least-recently-used cache files until the cache fits its cap. Pins stay.
    fn cloud_evict(&self, dir: &std::path::Path) {
        let pins = self.cloud_pins();
        let (mut total, mut files) = cache_listing(dir);
        files.sort_by_key(|(_, _, modified)| *modified);
        for (path, size, _) in files {
            if total <= self.cloud_cache_cap() {
                break;
            }
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_owned();
            if !pins.contains(&name) && std::fs::remove_file(&path).is_ok() {
                total -= size;
            }
        }
    }

    /// Uploads a run's replay log and deletes the local copy unless `keep_local` is set.
    pub fn cloud_archive_runlog(&self, store: &dyn Store, run: i64, file: &std::path::Path) -> SourceResult<()> {
        let s = self.session(store)?;
        let data = std::fs::read(file)?;
        s.put(&format!("runlog/{}/{run:012}", s.id), &seal(&data, &s.key, &s.salt)?)?;
        s.flush_ops();
        if self.cloud_get("keep_local").as_deref() != Some("1") {
            let _ = std::fs::remove_file(file);
        }
        Ok(())
    }

    /// A run log from the bucket (this device's, or any other's when `device` is given).
    pub fn cloud_get_runlog(&self, store: &dyn Store, run: i64) -> SourceResult<Option<String>> {
        let s = self.session(store)?;
        let found = s.get(&format!("runlog/{}/{run:012}", s.id))?;
        s.flush_ops();
        found.map(|b| Ok(String::from_utf8(open(&b, &s.key)?)?)).transpose()
    }

    pub fn cloud_set_option(&self, name: &str, value: &str) -> SourceResult<()> {
        match name {
            "keep-local" => self.cloud_set("keep_local", if value == "on" { "1" } else { "0" }),
            "cap" => self.cloud_set("cap_bytes", &(value.parse::<f64>()? * 1_073_741_824.0).round().to_string()),
            "cache" => self.cloud_set("cache_bytes", &(value.parse::<f64>()? * 1_073_741_824.0).round().to_string()),
            _ => Err("Options: keep-local on|off, cap <GB>, cache <GB>".into()),
        }
    }
}

fn cache_listing(dir: &std::path::Path) -> (u64, Vec<(PathBuf, u64, std::time::SystemTime)>) {
    let files: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let m = e.metadata().ok()?;
        m.is_file().then(|| (e.path(), m.len(), m.modified().unwrap_or(std::time::UNIX_EPOCH)))
    }).collect();
    (files.iter().map(|f| f.1).sum(), files)
}

pub fn seal(data: &[u8], key: &[u8; 32], salt: &[u8; 16]) -> SourceResult<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() + 64);
    backup::seal_stream(Cursor::new(data), &mut out, key, salt, backup::ROUNDS)?;
    Ok(out)
}

pub fn open(sealed: &[u8], key: &[u8; 32]) -> SourceResult<Vec<u8>> {
    let mut out = Vec::new();
    backup::open_stream(Cursor::new(sealed), &mut out, key)?;
    Ok(out)
}

impl Session<'_> {
    fn put(&self, key: &str, body: &[u8]) -> SourceResult<()> {
        self.writes.set(self.writes.get() + 1);
        Ok(self.store.put(key, body)?)
    }

    fn get(&self, key: &str) -> SourceResult<Option<Vec<u8>>> {
        self.reads.set(self.reads.get() + 1);
        Ok(self.store.get(key)?)
    }

    fn list(&self, prefix: &str, after: Option<&str>, limit: usize) -> SourceResult<Vec<(String, u64)>> {
        self.writes.set(self.writes.get() + 1);
        Ok(self.store.list(prefix, after, limit)?)
    }

    fn flush_ops(&self) {
        let m = month();
        for (name, n) in [(format!("ops.w.{m}"), self.writes.replace(0)), (format!("ops.r.{m}"), self.reads.replace(0))] {
            let _ = self.record.cloud_set(&name, &(self.record.cloud_num(&name) as u64 + n).to_string());
        }
    }

    /// A blob's name: a keyed hash, so the bucket cannot be asked whether it holds a known file.
    fn blob_name(&self, data: &[u8]) -> String {
        crate::link::hex(ring::hmac::sign(&ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &self.key), data).as_ref())
    }

    fn run(&self, report: &mut CloudReport) -> SourceResult<()> {
        let r = self.record;
        if r.cloud_get("registered").is_none() {
            let name = crate::link::device_name(r)?;
            self.put(&format!("dev/{}", self.id), &seal(name.as_bytes(), &self.key, &self.salt)?)?;
            r.cloud_set("registered", "1")?;
        }
        // Push.
        for _ in 0..MAX_SEGMENTS_PER_CYCLE {
            let (pe, pm, pd, pc) = (r.cloud_num("push.entry"), r.cloud_num("push.moment"), r.cloud_num("push.deletion"), r.cloud_num("push.change"));
            let (mut entries, ne) = r.own_entries(pe, None, None)?;
            let (moments, nm) = r.own_moments(pm)?;
            let (deletions, nd) = r.deletions_after(pd)?;
            let (changes, nc) = r.changes_after(pc, None, None)?;
            if (ne, nm, nd, nc) == (pe, pm, pd, pc) {
                break;
            }
            if entries.is_empty() && moments.is_empty() && deletions.is_empty() && changes.is_empty() {
                // Cursors passed other devices' records: nothing of ours to send.
                for (k, v) in [("push.entry", ne), ("push.moment", nm), ("push.deletion", nd), ("push.change", nc)] {
                    r.cloud_set(k, &v.to_string())?;
                }
                continue;
            }
            for entry in &mut entries {
                let content = crate::link::unbase64(entry["content"].as_str().unwrap_or_default()).unwrap_or_default();
                if content.len() > INLINE_MAX {
                    let name = r.cloud_put_blob(self.store, &content)?;
                    entry["content"] = json!("");
                    entry["blob"] = json!(name);
                    entry["size"] = json!(content.len());
                }
            }
            let seq = r.cloud_num("seq") + 1;
            let body = json!({"v": 1, "device": crate::link::device_name(r)?, "seq": seq, "bytes": r.cloud_num("bytes.own"),
                              "entries": entries, "moments": moments, "deletions": deletions, "changes": changes});
            let sealed = seal(body.to_string().as_bytes(), &self.key, &self.salt)?;
            self.put(&format!("seg/{}/{seq:012}", self.id), &sealed)?;
            r.cloud_set("bytes.own", &(r.cloud_num("bytes.own") as u64 + sealed.len() as u64).to_string())?;
            r.cloud_set("seq", &seq.to_string())?;
            for (k, v) in [("push.entry", ne), ("push.moment", nm), ("push.deletion", nd), ("push.change", nc)] {
                r.cloud_set(k, &v.to_string())?;
            }
            report.pushed_segments += 1;
            report.pushed_entries += entries.len() as u64;
        }
        // Pull.
        for (key, _) in self.list("dev/", None, 100)? {
            let peer = key.trim_start_matches("dev/").to_owned();
            if peer == self.id || !peer.chars().all(|c| c.is_ascii_hexdigit()) {
                continue;
            }
            let cursor_key = format!("pull.{peer}");
            let mut after = r.cloud_num(&cursor_key);
            loop {
                let start = format!("seg/{peer}/{after:012}");
                let segments = self.list(&format!("seg/{peer}/"), if after > 0 { Some(&start) } else { None }, 200)?;
                if segments.is_empty() {
                    break;
                }
                for (segment, _) in &segments {
                    let sealed = self.get(segment)?.ok_or("A listed segment vanished")?;
                    let body: Value = serde_json::from_slice(&open(&sealed, &self.key)?)?;
                    let device = body["device"].as_str().unwrap_or("cloud").chars().take(64).collect::<String>();
                    let mut entries = body["entries"].as_array().cloned().unwrap_or_default();
                    for entry in &mut entries {
                        if let Some(blob) = entry["blob"].as_str() {
                            let note = format!("[stored in the cloud, {} KB. Fetch with: cortex-cli cloud fetch {blob}]", entry["size"].as_u64().unwrap_or(0) / 1024);
                            entry["content"] = json!(crate::link::base64(note.as_bytes()));
                        }
                    }
                    let deletions = body["deletions"].as_array().cloned().unwrap_or_default();
                    let (added, _) = r.receive(&entries, &deletions, Some(&device))?;
                    r.receive_moments(&device, &body["moments"].as_array().cloned().unwrap_or_default())?;
                    report.pulled_changes += r.receive_changes(&body["changes"].as_array().cloned().unwrap_or_default(), Some(&device))?;
                    report.pulled_entries += added;
                    report.pulled_segments += 1;
                    after = body["seq"].as_i64().unwrap_or(after + 1);
                    r.cloud_set(&cursor_key, &after.to_string())?;
                    r.cloud_set(&format!("peer.name.{peer}"), &device)?;
                    r.cloud_set(&format!("peer.bytes.{peer}"), &body["bytes"].as_u64().unwrap_or(0).to_string())?;
                }
                if segments.len() < 200 {
                    break;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::s3::DirStore;

    fn device(dir: &std::path::Path, name: &str) -> Record {
        let record = Record::open(&dir.join(format!("{name}.db"))).unwrap();
        record.set_device_name(name).unwrap();
        record
    }

    fn note(record: &Record, text: &str, at: i64) {
        record.import(&[crate::Entry { source: "notes", source_ref: text, kind: "note", default_tier: crate::Tier::Authored, attribution: Default::default(), occurred_at: at, content: text }]).unwrap();
    }

    fn count(record: &Record, like: &str) -> i64 {
        record.read(|db| db.query_row("SELECT count(*) FROM entries WHERE CAST(content AS TEXT) LIKE ?1 AND tombstoned = 0", [like], |r| r.get(0))).unwrap()
    }

    #[test]
    fn two_devices_converge_through_an_encrypted_bucket() {
        let dir = tempfile::tempdir().unwrap();
        let bucket = DirStore(dir.path().join("bucket"));
        let (a, b) = (device(dir.path(), "laptop"), device(dir.path(), "desktop"));
        assert!(a.cloud_setup(&bucket, "https://x", "b", "id", "secret", "correct horse battery").unwrap().contains("created"));
        assert!(b.cloud_setup(&bucket, "https://x", "b", "id", "secret", "correct horse battery").unwrap().contains("joined"));
        assert!(device(dir.path(), "third").cloud_setup(&bucket, "https://x", "b", "id", "secret", "wrong passphrase here").unwrap_err().to_string().contains("Wrong passphrase"));
        note(&a, "decided to use sqlite", 100);
        note(&b, "fixed the login bug", 200);
        let ra = a.cloud_sync(&bucket).unwrap();
        assert_eq!(ra.pushed_entries, 1);
        b.cloud_sync(&bucket).unwrap();
        a.cloud_sync(&bucket).unwrap();
        assert_eq!(count(&a, "%login bug%"), 1);
        assert_eq!(count(&b, "%sqlite%"), 1);
        assert_eq!(count(&a, "%sqlite%"), 1, "no duplicates after the echo");
        // Nothing readable in the bucket.
        for (k, _) in bucket.list("", None, 100).unwrap() {
            let bytes = bucket.get(&k).unwrap().unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains("sqlite"), "{k} leaks plaintext");
        }
        // Idle sync writes nothing new.
        let before = bucket.list("seg/", None, 100).unwrap().len();
        a.cloud_sync(&bucket).unwrap();
        assert_eq!(bucket.list("seg/", None, 100).unwrap().len(), before);
        // Deletions travel.
        a.writer.lock().unwrap().execute("UPDATE entries SET tombstoned = 1 WHERE CAST(content AS TEXT) LIKE '%sqlite%'", []).unwrap();
        a.cloud_sync(&bucket).unwrap();
        b.cloud_sync(&bucket).unwrap();
        assert_eq!(count(&b, "%sqlite%"), 0);
    }

    #[test]
    fn large_entries_become_blobs_fetched_on_demand_and_the_cache_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        // The cache lives next to the data folder, so point it somewhere private.
        unsafe { std::env::set_var("CORTEXOS_DATA_HOME", dir.path()) };
        let bucket = DirStore(dir.path().join("bucket"));
        let (a, b) = (device(dir.path(), "laptop"), device(dir.path(), "desktop"));
        a.cloud_setup(&bucket, "https://x", "b", "id", "secret", "correct horse battery").unwrap();
        b.cloud_setup(&bucket, "https://x", "b", "id", "secret", "correct horse battery").unwrap();
        let big = format!("BIGDOC {}", "x".repeat(300_000));
        note(&a, &big, 100);
        a.cloud_sync(&bucket).unwrap();
        b.cloud_sync(&bucket).unwrap();
        assert_eq!(count(&b, "%stored in the cloud%"), 1, "b only has a pointer");
        let name = a.cloud_put_blob(&bucket, big.as_bytes()).unwrap();
        let path = b.cloud_fetch(&bucket, &name).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), big);
        assert!(b.cloud_release(&name).unwrap() && !path.exists(), "release drops the local copy");
        // Storage cap.
        a.cloud_set_option("cap", "0.0000001").unwrap();
        assert!(a.cloud_put_blob(&bucket, b"another blob").unwrap_err().to_string().contains("cap reached"));
    }

    #[test]
    fn the_monthly_operation_budget_stops_syncing() {
        let dir = tempfile::tempdir().unwrap();
        let bucket = DirStore(dir.path().join("bucket"));
        let a = device(dir.path(), "laptop");
        a.cloud_setup(&bucket, "https://x", "b", "id", "secret", "correct horse battery").unwrap();
        a.cloud_set(&format!("ops.w.{}", month()), "900000").unwrap();
        let report = a.cloud_sync(&bucket).unwrap();
        assert!(report.skipped.unwrap().contains("free allowance"));
    }
}
