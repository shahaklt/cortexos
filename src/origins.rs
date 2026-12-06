//! Where a downloaded file came from.
//!
//! Every OS tags downloads with the page they came from, and cortexOS only reads that tag:
//! - Windows: the `Zone.Identifier` stream (`HostUrl`, `ReferrerUrl`);
//! - macOS: the `com.apple.metadata:kMDItemWhereFroms` attribute (a binary plist of URLs);
//! - Linux: the `user.xdg.origin.url` and `user.xdg.referrer.url` attributes.
//!
//! The background recorder looks at the Downloads folder every two minutes and keeps each file's
//! origin with a fingerprint (size plus a hash of its first and last 64 KiB). The tag usually
//! survives a move or rename, but not a copy to another disk, a sync, or an edit-and-save. The
//! fingerprint still finds an unchanged copy. Sign-in codes and tokens are removed from the URLs
//! before they are stored.

use crate::Record;
use rusqlite::{OptionalExtension, Result, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const EDGE: u64 = 64 * 1024;
const SCAN_LIMIT: usize = 5000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Origin {
    pub url: Option<String>,
    pub referrer: Option<String>,
}

impl Origin {
    fn is_empty(&self) -> bool {
        self.url.is_none() && self.referrer.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileOrigin {
    pub path: String,
    pub url: Option<String>,
    pub referrer: Option<String>,
    pub downloaded_at: Option<i64>,
    /// "file" (read from the file just now), "record" (kept at download time, same path) or
    /// "fingerprint" (an unchanged copy of a file kept at download time).
    pub matched_by: &'static str,
}

fn clean(url: &str) -> Option<String> {
    let url = url.trim();
    let parsed = url::Url::parse(url).ok()?;
    matches!(parsed.scheme(), "http" | "https" | "ftp").then(|| crate::browser_capture::without_credentials(&parsed))
}

/// Reads the OS's own download tag from `path`.
pub fn read_origin(path: &Path) -> Origin {
    #[cfg(windows)]
    {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        std::fs::read_to_string(PathBuf::from(stream)).map(|text| parse_zone_identifier(&text)).unwrap_or_default()
    }
    #[cfg(target_os = "macos")]
    {
        xattr(path, "com.apple.metadata:kMDItemWhereFroms").map(|bytes| parse_where_froms(&bytes)).unwrap_or_default()
    }
    #[cfg(target_os = "linux")]
    {
        let text = |name| xattr(path, name).and_then(|bytes| String::from_utf8(bytes).ok()).and_then(|url| clean(&url));
        Origin { url: text("user.xdg.origin.url"), referrer: text("user.xdg.referrer.url") }
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = path;
        Origin::default()
    }
}

#[cfg(unix)]
fn xattr(path: &Path, name: &str) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let name = std::ffi::CString::new(name).ok()?;
    let mut buffer = vec![0u8; 16 * 1024];
    #[cfg(target_os = "macos")]
    let length = unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), buffer.as_mut_ptr().cast(), buffer.len(), 0, 0) };
    #[cfg(not(target_os = "macos"))]
    let length = unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), buffer.as_mut_ptr().cast(), buffer.len()) };
    (length > 0).then(|| {
        buffer.truncate(length as usize);
        buffer
    })
}

/// `[ZoneTransfer]` text as Windows writes it: `HostUrl=` and `ReferrerUrl=` lines.
pub fn parse_zone_identifier(text: &str) -> Origin {
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.trim().strip_prefix(key))
            .and_then(|url| clean(url))
            // Windows writes about:internet when the browser didn't say.
            .filter(|url| !url.starts_with("about:"))
    };
    Origin { url: value("HostUrl="), referrer: value("ReferrerUrl=") }
}

/// The URLs in a binary plist array of ASCII strings, as macOS stores kMDItemWhereFroms:
/// the download URL first, then the page it was on.
pub fn parse_where_froms(bytes: &[u8]) -> Origin {
    let mut urls = Vec::new();
    if bytes.starts_with(b"bplist00") {
        let mut index = 8;
        while index < bytes.len() {
            let marker = bytes[index];
            if marker & 0xF0 == 0x50 {
                let (mut length, mut start) = (usize::from(marker & 0x0F), index + 1);
                if length == 0x0F {
                    // The length follows as an integer object: 0x10 (1 byte) or 0x11 (2 bytes).
                    match bytes.get(index + 1) {
                        Some(0x10) => {
                            length = usize::from(*bytes.get(index + 2).unwrap_or(&0));
                            start = index + 3;
                        }
                        Some(0x11) => {
                            length = usize::from(u16::from_be_bytes([*bytes.get(index + 2).unwrap_or(&0), *bytes.get(index + 3).unwrap_or(&0)]));
                            start = index + 4;
                        }
                        _ => {}
                    }
                }
                if let Some(text) = bytes.get(start..start + length).and_then(|raw| std::str::from_utf8(raw).ok())
                    && let Some(url) = clean(text)
                {
                    urls.push(url);
                    index = start + length;
                    continue;
                }
            }
            index += 1;
        }
    }
    let mut urls = urls.into_iter();
    Origin { url: urls.next(), referrer: urls.next() }
}

/// Size plus a hash of the first and last 64 KiB: cheap for large files, and the same for an
/// unchanged copy wherever it goes.
pub fn fingerprint(path: &Path) -> std::io::Result<(String, u64)> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut hash = Sha256::new();
    hash.update(size.to_le_bytes());
    let mut buffer = vec![0u8; EDGE as usize];
    let read = file.read(&mut buffer)?;
    hash.update(&buffer[..read]);
    if size > 2 * EDGE {
        file.seek(SeekFrom::End(-(EDGE as i64)))?;
        file.read_exact(&mut buffer)?;
        hash.update(&buffer);
    }
    Ok((format!("{:x}", hash.finalize()), size))
}

fn modified(path: &Path) -> Option<i64> {
    let time = std::fs::metadata(path).and_then(|meta| meta.modified()).ok()?;
    Some(time.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64)
}

impl Record {
    /// Notes the origin of each file in `folder` (not its subfolders) that has one and isn't
    /// noted yet. Each new download also becomes a searchable entry. Returns how many it noted.
    pub fn scan_downloads(&self, folder: &Path) -> crate::source::SourceResult<u64> {
        if self.capture_paused()? || self.source_paused("file-events")? {
            return Ok(0);
        }
        let mut noted = 0;
        let mut files: Vec<PathBuf> = std::fs::read_dir(folder)?
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .map(|entry| entry.path())
            // Partial downloads: the browser renames them when done.
            .filter(|path| !path.extension().is_some_and(|ext| matches!(ext.to_str(), Some("crdownload" | "part" | "partial" | "download" | "tmp"))))
            .collect();
        files.sort();
        files.truncate(SCAN_LIMIT);
        for path in files {
            let shown = path.display().to_string();
            let Ok(size) = std::fs::metadata(&path).map(|meta| meta.len()) else { continue };
            let known: Option<i64> = self.read(|db| {
                db.query_row("SELECT size FROM file_origins WHERE path = ?1", [&shown], |row| row.get(0)).optional()
            })?;
            if known == Some(size as i64) {
                continue;
            }
            let origin = read_origin(&path);
            if origin.is_empty() {
                continue;
            }
            let Ok((print, size)) = fingerprint(&path) else { continue };
            let at = modified(&path).unwrap_or_default();
            if self.capture_discarded(at)? {
                continue;
            }
            self.writer.lock().unwrap().execute(
                "INSERT INTO file_origins (path, fingerprint, size, url, referrer, downloaded_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(path) DO UPDATE SET fingerprint = excluded.fingerprint, size = excluded.size,
                     url = excluded.url, referrer = excluded.referrer, downloaded_at = excluded.downloaded_at",
                params![shown, print, size as i64, origin.url, origin.referrer, at],
            )?;
            let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            let mut content = format!("Downloaded {name}\n{shown}");
            if let Some(url) = &origin.url {
                content.push_str(&format!("\nFrom: {url}"));
            }
            if let Some(referrer) = &origin.referrer {
                content.push_str(&format!("\nOn page: {referrer}"));
            }
            let content: String = content.chars().take(2000).collect();
            self.import(&[crate::Entry {
                source: "downloads",
                source_ref: &format!("{shown}\u{1f}{print}"),
                kind: "download",
                default_tier: crate::Tier::Activity,
                attribution: crate::Attribution { file: Some(&path), ..Default::default() },
                occurred_at: at,
                content: &content,
            }])?;
            noted += 1;
        }
        Ok(noted)
    }

    /// Where `path` came from: the OS tag on the file, else what was kept at download time,
    /// else an unchanged copy's fingerprint. None when nothing is known.
    pub fn file_origin(&self, path: &Path) -> Result<Option<FileOrigin>> {
        let shown = path.display().to_string();
        let live = read_origin(path);
        let kept = |sql: &str, key: &str, matched_by: &'static str| -> Result<Option<FileOrigin>> {
            self.read(|db| {
                db.query_row(sql, [key], |row| {
                    Ok(FileOrigin { path: shown.clone(), url: row.get(0)?, referrer: row.get(1)?, downloaded_at: row.get(2)?, matched_by })
                })
                .optional()
            })
        };
        if !live.is_empty() {
            let at = kept("SELECT url, referrer, downloaded_at FROM file_origins WHERE path = ?1", &shown, "file")?.and_then(|kept| kept.downloaded_at);
            return Ok(Some(FileOrigin { path: shown, url: live.url, referrer: live.referrer, downloaded_at: at.or_else(|| modified(path)), matched_by: "file" }));
        }
        if let Some(found) = kept("SELECT url, referrer, downloaded_at FROM file_origins WHERE path = ?1", &shown, "record")? {
            return Ok(Some(found));
        }
        let Ok((print, _)) = fingerprint(path) else { return Ok(None) };
        kept("SELECT url, referrer, downloaded_at FROM file_origins WHERE fingerprint = ?1 ORDER BY downloaded_at DESC LIMIT 1", &print, "fingerprint")
    }

    /// Downloads noted since `since`, newest first.
    pub fn recent_downloads(&self, since: i64, limit: u32) -> Result<Vec<FileOrigin>> {
        self.read(|db| {
            let mut statement = db.prepare(
                "SELECT path, url, referrer, downloaded_at FROM file_origins WHERE downloaded_at >= ?1 ORDER BY downloaded_at DESC LIMIT ?2",
            )?;
            statement
                .query_map(params![since, limit], |row| {
                    Ok(FileOrigin { path: row.get(0)?, url: row.get(1)?, referrer: row.get(2)?, downloaded_at: row.get(3)?, matched_by: "record" })
                })?
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_windows_and_macos_tags_without_credentials() {
        let zone = "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://example.org/papers\r\nHostUrl=https://cdn.example.org/paper.pdf?token=abc&v=2\r\n";
        assert_eq!(
            parse_zone_identifier(zone),
            Origin { url: Some("https://cdn.example.org/paper.pdf?v=2".into()), referrer: Some("https://example.org/papers".into()) }
        );
        assert_eq!(parse_zone_identifier("[ZoneTransfer]\nZoneId=3\nHostUrl=about:internet\n"), Origin::default());

        // bplist00, array of two ASCII strings: one short (0x5N) and one long (0x5F 0x10 len).
        let short = b"https://a.io/x"; // under 15 bytes: the length fits in the marker
        let long = b"https://files.example.org/downloads/report-2026.pdf";
        let mut plist = b"bplist00\xa2\x01\x02".to_vec();
        plist.push(0x50 | short.len() as u8);
        plist.extend_from_slice(short);
        plist.extend_from_slice(&[0x5F, 0x10, long.len() as u8]);
        plist.extend_from_slice(long);
        plist.extend_from_slice(&[0; 32]);
        let origin = parse_where_froms(&plist);
        assert_eq!(origin.url.as_deref(), Some("https://a.io/x"));
        assert_eq!(origin.referrer.as_deref(), Some("https://files.example.org/downloads/report-2026.pdf"));
    }

    #[test]
    fn a_moved_copy_is_found_by_fingerprint() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let downloads = directory.path().join("Downloads");
        std::fs::create_dir_all(&downloads).unwrap();
        let file = downloads.join("paper.pdf");
        std::fs::write(&file, vec![7u8; 300 * 1024]).unwrap();
        // Tests can't set OS tags everywhere, so note the origin the way a scan would.
        let (print, size) = fingerprint(&file).unwrap();
        record.writer.lock().unwrap().execute(
            "INSERT INTO file_origins (path, fingerprint, size, url, referrer, downloaded_at) VALUES (?1, ?2, ?3, 'https://example.org/paper.pdf', NULL, 100)",
            params![file.display().to_string(), print, size as i64],
        ).unwrap();
        assert_eq!(record.file_origin(&file).unwrap().unwrap().matched_by, "record");
        let copy = directory.path().join("Thesis").join("sources.pdf");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::copy(&file, &copy).unwrap();
        let found = record.file_origin(&copy).unwrap().expect("found by fingerprint");
        assert_eq!((found.matched_by, found.url.as_deref()), ("fingerprint", Some("https://example.org/paper.pdf")));
        // An edited file is a different file.
        std::fs::write(&copy, b"changed").unwrap();
        assert!(record.file_origin(&copy).unwrap().is_none());
        assert_eq!(record.recent_downloads(0, 10).unwrap().len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn a_tagged_download_is_noted_once_and_searchable() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let file = directory.path().join("slides.pptx");
        std::fs::write(&file, b"slides").unwrap();
        let mut stream = file.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        std::fs::write(PathBuf::from(stream), "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.org/slides.pptx\r\n").unwrap();
        std::fs::write(directory.path().join("untagged.txt"), b"mine").unwrap();
        assert_eq!(record.scan_downloads(directory.path()).unwrap(), 1);
        assert_eq!(record.scan_downloads(directory.path()).unwrap(), 0, "noted once");
        assert_eq!(record.file_origin(&file).unwrap().unwrap().matched_by, "file");
        assert_eq!(record.search("\"slides\"", 5).unwrap().len(), 1);
    }
}
