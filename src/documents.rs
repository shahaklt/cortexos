//! Files: imported documents with previews and provenance.
//!
//! `--import-documents PATH...` brings text documents (Markdown, plain text, CSV, JSON, HTML, logs,
//! source code) in as T1 `document` entries, deduplicated by content hash; re-importing a changed
//! file appends a version to the entry it came from, so originals stay byte-for-byte and edits are
//! history. Binary files are skipped and reported, never stored.
//!
//! `--files` lists documents from every file-backed source (imports, the Markdown vault, AI chat
//! sessions) with a preview and the provenance needed to trust them: where it came from, when it
//! was imported, its content hash, how many versions it has and what links to it.

use crate::source::SourceResult;
use crate::{Attribution, Entry, Record, Tier};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const TEXT_EXTENSIONS: &[&str] = &[
    "md", "markdown", "txt", "text", "csv", "tsv", "json", "yaml", "yml", "toml", "html", "htm", "xml", "log", "rst",
    "org", "tex", "rs", "py", "js", "ts", "c", "cpp", "h", "java", "go", "rb", "sh", "ps1", "sql", "ini", "cfg",
];
const MAX_BYTES: u64 = 8 * 1024 * 1024;
const FILE_SOURCES: &str = "('import', 'vault', 'ai-chat')";

#[derive(Debug, Default, Serialize)]
pub struct DocumentImport {
    pub imported: u64,
    pub updated: u64,
    pub unchanged: u64,
    pub skipped: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Document {
    pub id: i64,
    pub source: String,
    pub kind: String,
    pub origin: String,
    pub title: String,
    pub preview: String,
    pub occurred_at: i64,
    pub imported_at: i64,
    pub bytes: i64,
    pub sha256: String,
    pub versions: i64,
    pub last_editor: Option<String>,
    pub links: i64,
    pub folder: Option<String>,
}

fn is_text(path: &Path, bytes: &[u8]) -> bool {
    let known = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| TEXT_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()));
    // Unknown extensions are accepted only when they are valid UTF-8 without NULs.
    known || (!bytes.contains(&0) && std::str::from_utf8(bytes).is_ok())
}

fn title_of(text: &str, fallback: &str) -> String {
    text.lines()
        .map(|line| line.trim().trim_start_matches('#').trim())
        .find(|line| !line.is_empty())
        .map(|line| line.chars().take(120).collect())
        .unwrap_or_else(|| fallback.to_owned())
}

impl Record {
    pub fn import_documents(&self, paths: &[PathBuf]) -> SourceResult<DocumentImport> {
        if self.source_paused("import")? {
            return Ok(DocumentImport::default());
        }
        let mut report = DocumentImport::default();
        let mut files = Vec::new();
        for path in paths {
            if path.is_dir() {
                let mut stack = vec![path.clone()];
                while let Some(directory) = stack.pop() {
                    for item in std::fs::read_dir(&directory)? {
                        let item = item?.path();
                        if item.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.starts_with('.')) {
                            continue;
                        }
                        if item.is_dir() { stack.push(item) } else { files.push(item) }
                    }
                }
            } else {
                files.push(path.clone());
            }
        }
        files.sort();
        // New documents are written in batches of 500 (one transaction each), not one per file.
        let mut fresh: Vec<(PathBuf, String, String, i64)> = Vec::new();
        for file in files {
            let display = file.display().to_string();
            // Same refusals as the rest of capture: no credential stores or key material.
            let name = file.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_ascii_lowercase();
            if name == ".env" || name.ends_with(".pem") || name.ends_with(".key") || name.contains("id_rsa") || name.contains("id_ed25519") {
                report.skipped.push(format!("{display}: looks like key material"));
                continue;
            }
            let Ok(metadata) = std::fs::metadata(&file) else {
                report.skipped.push(format!("{display}: unreadable"));
                continue;
            };
            if metadata.len() > MAX_BYTES {
                report.skipped.push(format!("{display}: larger than 8 MB"));
                continue;
            }
            let bytes = std::fs::read(&file)?;
            if !is_text(&file, &bytes) {
                report.skipped.push(format!("{display}: not a text document"));
                continue;
            }
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let origin = std::fs::canonicalize(&file).unwrap_or(file.clone()).display().to_string();
            let origin = origin.strip_prefix(r"\\?\").unwrap_or(&origin).to_owned();
            let occurred = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |age| age.as_secs() as i64);
            let existing: Option<(i64, Vec<u8>)> = self.read(|db| {
                db.query_row(
                    "SELECT e.id, coalesce((SELECT v.content FROM entry_versions v WHERE v.entry_id = e.id ORDER BY v.id DESC LIMIT 1), e.content)
                     FROM entries e WHERE e.source = 'import' AND e.source_ref = ?1 AND e.tombstoned = 0",
                    [&origin],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
            })?;
            match existing {
                Some((_, current)) if current == bytes => report.unchanged += 1,
                Some((id, _)) => {
                    let base: i64 = self.read(|db| {
                        db.query_row("SELECT coalesce(max(id), 0) FROM entry_versions WHERE entry_id = ?1", [id], |row| row.get(0))
                    })?;
                    self.append_edit(id, base, "import", text.as_bytes())?;
                    report.updated += 1;
                }
                None => {
                    fresh.push((file.clone(), origin, text, occurred));
                    report.imported += 1;
                }
            }
        }
        for chunk in fresh.chunks(500) {
            let entries: Vec<Entry<'_>> = chunk
                .iter()
                .map(|(file, origin, text, occurred)| Entry {
                    source: "import",
                    source_ref: origin,
                    kind: "document",
                    default_tier: Tier::Authored,
                    attribution: Attribution { file: Some(file), ..Attribution::default() },
                    occurred_at: *occurred,
                    content: text,
                })
                .collect();
            self.import(&entries)?;
        }
        Ok(report)
    }

    pub fn documents(&self, query: &str, offset: i64) -> SourceResult<Vec<Document>> {
        let pattern = format!("%{}%", query.trim().replace('%', "").replace('_', ""));
        Ok(self.read(|db| {
            let mut statement = db.prepare(&format!(
                "SELECT e.id, e.source, e.kind, e.source_ref, e.occurred_at, e.ingested_at,
                        CAST(coalesce(latest.content, e.content) AS TEXT), length(coalesce(latest.content, e.content)),
                        e.content_hash,
                        (SELECT count(*) FROM entry_versions v WHERE v.entry_id = e.id),
                        latest.editor,
                        (SELECT count(*) FROM links l WHERE l.to_entry = e.id OR l.from_entry = e.id),
                        (SELECT f.name FROM entry_folders ef JOIN folders f ON f.id = ef.folder_id WHERE ef.entry_id = e.id LIMIT 1)
                 FROM entries e
                 LEFT JOIN entry_versions latest ON latest.id = (SELECT max(id) FROM entry_versions WHERE entry_id = e.id)
                 WHERE e.tombstoned = 0 AND e.source IN {FILE_SOURCES}
                   AND (?1 = '%%' OR e.source_ref LIKE ?1 OR CAST(coalesce(latest.content, e.content) AS TEXT) LIKE ?1)
                 ORDER BY e.ingested_at DESC, e.id DESC LIMIT 200 OFFSET ?2"
            ))?;
            statement
                .query_map(params![pattern, offset.max(0)], |row| {
                    let text = crate::secret_screen::mask(&row.get::<_, Option<String>>(6)?.unwrap_or_default()).into_owned();
                    let origin: String = row.get(3)?;
                    let hash: Vec<u8> = row.get(8)?;
                    let fallback = Path::new(&origin).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or(origin.clone());
                    Ok(Document {
                        id: row.get(0)?,
                        source: row.get(1)?,
                        kind: row.get(2)?,
                        title: title_of(&text, &fallback),
                        preview: text.chars().take(1200).collect(),
                        origin,
                        occurred_at: row.get(4)?,
                        imported_at: row.get(5)?,
                        bytes: row.get(7)?,
                        sha256: hash.iter().map(|byte| format!("{byte:02x}")).collect(),
                        versions: row.get(9)?,
                        last_editor: row.get(10)?,
                        links: row.get(11)?,
                        folder: row.get(12)?,
                    })
                })?
                .collect()
        })?)
    }
}

/// The SHA-256 the record stores for a file's bytes, for checking provenance against the disk.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_import_once_version_on_change_and_skip_binaries() {
        let directory = tempfile::tempdir().unwrap();
        let docs = directory.path().join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::write(docs.join("tides.md"), "# Tide offsets\n\nThe gauge lags by 34 minutes.").unwrap();
        std::fs::write(docs.join("photo.bin"), [0u8, 159, 146, 150]).unwrap();
        std::fs::write(docs.join(".env"), "TOKEN=x").unwrap();
        std::fs::write(docs.join("server.key"), "-----BEGIN PRIVATE KEY-----").unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();

        let first = record.import_documents(&[docs.clone()]).unwrap();
        assert_eq!(first.imported, 1);
        assert_eq!(first.skipped.len(), 2, "binary and key material skipped; dotfiles never listed: {:?}", first.skipped);
        let again = record.import_documents(&[docs.clone()]).unwrap();
        assert_eq!((again.imported, again.unchanged), (0, 1));

        std::fs::write(docs.join("tides.md"), "# Tide offsets\n\nThe gauge lags by 34 minutes at springs.").unwrap();
        let changed = record.import_documents(&[docs.clone()]).unwrap();
        assert_eq!(changed.updated, 1);

        let listed = record.documents("", 0).unwrap();
        assert_eq!(listed.len(), 1);
        let document = &listed[0];
        assert_eq!(document.title, "Tide offsets");
        assert_eq!(document.versions, 1);
        assert_eq!(document.last_editor.as_deref(), Some("import"));
        assert!(document.preview.contains("at springs"));
        assert!(document.origin.ends_with("tides.md"));
        assert_eq!(document.sha256.len(), 64);
        assert_eq!(record.documents("springs", 0).unwrap().len(), 1);
        assert!(record.documents("nothing-like-this", 0).unwrap().is_empty());
    }
}
