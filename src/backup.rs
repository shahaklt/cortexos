//! Encrypted backups: sealed snapshots of the record in a folder you choose (another drive, a NAS,
//! or a cloud-synced folder, since the files are encrypted before they leave the record folder).
//!
//! - Setup takes a passphrase (12+ characters). The key is PBKDF2-HMAC-SHA256 of it with a random
//!   salt and 600,000 rounds. The passphrase is never stored. The derived key is kept sealed
//!   (DPAPI on Windows, bound to you on this machine; elsewhere inside the 0700 record folder, as
//!   other secrets are) so scheduled backups run without asking.
//! - A backup is an online SQLite snapshot of the record, encrypted in 1 MiB chunks with
//!   ChaCha20-Poly1305. Each chunk's nonce carries its index and the header and a last-chunk flag
//!   are authenticated, so a file that is cut short, reordered or altered fails to open.
//! - Restoring needs only the file and the passphrase (the salt and rounds are in the header), so
//!   a backup opens on a new machine after the old one is gone.
//! - The background recorder makes one when due (default every 24 hours) and the computer isn't
//!   busy (no game in front, not on battery), keeping the newest 7.
//!
//! File layout: "CXBK1\n", salt (16), rounds (u32 LE), nonce prefix (8), then chunks of
//! [length u32 LE][ciphertext + tag]. Chunk i uses nonce prefix || i (u32 BE) and associated data
//! header || i || last flag.

use crate::Record;
use crate::source::SourceResult;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use std::fs;
use std::io::{Read, Write};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 6] = b"CXBK1\n";
const HEADER: usize = 6 + 16 + 4 + 8;
const CHUNK: usize = 1 << 20;
pub const ROUNDS: u32 = 600_000;
const MIN_PASSPHRASE: usize = 12;
const EXTENSION: &str = "cxbk";

const FOLDER: &str = "backup.folder";
const SALT: &str = "backup.salt";
const KEY: &str = "backup.key";
const EVERY: &str = "backup.every_hours";
const KEEP: &str = "backup.keep";
const LAST: &str = "backup.last";

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct BackupFile {
    pub path: String,
    pub bytes: u64,
    pub at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct BackupStatus {
    pub configured: bool,
    pub folder: Option<String>,
    pub every_hours: i64,
    pub keep: usize,
    pub last: Option<i64>,
    pub next_due: Option<i64>,
    pub files: Vec<BackupFile>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> SourceResult<Vec<u8>> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2).ok_or("Bad hex")?, 16).map_err(Into::into))
        .collect()
}

pub fn derive_key(passphrase: &str, salt: &[u8], rounds: u32) -> [u8; 32] {
    let mut key = [0u8; 32];
    ring::pbkdf2::derive(ring::pbkdf2::PBKDF2_HMAC_SHA256, NonZeroU32::new(rounds.max(1)).unwrap(), salt, passphrase.as_bytes(), &mut key);
    key
}

fn cipher(key: &[u8; 32]) -> SourceResult<LessSafeKey> {
    Ok(LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, key).map_err(|_| "Bad key")?))
}

fn nonce(prefix: &[u8], index: u32) -> Nonce {
    let mut bytes = [0u8; 12];
    bytes[..8].copy_from_slice(prefix);
    bytes[8..].copy_from_slice(&index.to_be_bytes());
    Nonce::assume_unique_for_key(bytes)
}

fn associated(header: &[u8], index: u32, last: bool) -> Vec<u8> {
    let mut aad = header.to_vec();
    aad.extend_from_slice(&index.to_be_bytes());
    aad.push(last as u8);
    aad
}

/// Encrypts `input` to `output` under `key` (derived from a passphrase with `salt`).
pub fn seal_stream(mut input: impl Read, mut output: impl Write, key: &[u8; 32], salt: &[u8; 16], rounds: u32) -> SourceResult<u64> {
    let key = cipher(key)?;
    let mut prefix = [0u8; 8];
    getrandom::fill(&mut prefix).map_err(|err| err.to_string())?;
    let mut header = Vec::with_capacity(HEADER);
    header.extend_from_slice(MAGIC);
    header.extend_from_slice(salt);
    header.extend_from_slice(&rounds.to_le_bytes());
    header.extend_from_slice(&prefix);
    output.write_all(&header)?;
    let mut written = header.len() as u64;
    // Read one chunk ahead so the last chunk is known when it is sealed.
    let fill = |input: &mut dyn Read, buffer: &mut Vec<u8>| -> std::io::Result<()> {
        buffer.clear();
        input.take(CHUNK as u64).read_to_end(buffer)?;
        Ok(())
    };
    let mut current = Vec::with_capacity(CHUNK + 16);
    let mut next = Vec::with_capacity(CHUNK + 16);
    fill(&mut input, &mut current)?;
    let mut index: u32 = 0;
    loop {
        fill(&mut input, &mut next)?;
        let last = next.is_empty();
        key.seal_in_place_append_tag(nonce(&prefix, index), Aad::from(associated(&header, index, last)), &mut current)
            .map_err(|_| "Encryption failed")?;
        output.write_all(&(current.len() as u32).to_le_bytes())?;
        output.write_all(&current)?;
        written += 4 + current.len() as u64;
        if last {
            break;
        }
        index = index.checked_add(1).ok_or("Backup too large")?;
        std::mem::swap(&mut current, &mut next);
    }
    output.flush()?;
    Ok(written)
}

/// The salt and rounds in a backup's header.
pub fn read_header(mut input: impl Read) -> SourceResult<([u8; 16], u32)> {
    let mut header = [0u8; HEADER];
    input.read_exact(&mut header).map_err(|_| "Not a cortexOS backup (too short)")?;
    if &header[..6] != MAGIC {
        return Err("Not a cortexOS backup".into());
    }
    let mut salt = [0u8; 16];
    salt.copy_from_slice(&header[6..22]);
    Ok((salt, u32::from_le_bytes(header[22..26].try_into().unwrap())))
}

/// Decrypts a backup to `output`; fails if any chunk was changed, reordered or cut off.
pub fn open_stream(mut input: impl Read, mut output: impl Write, key: &[u8; 32]) -> SourceResult<u64> {
    let mut header = [0u8; HEADER];
    input.read_exact(&mut header).map_err(|_| "Not a cortexOS backup (too short)")?;
    if &header[..6] != MAGIC {
        return Err("Not a cortexOS backup".into());
    }
    let key = cipher(key)?;
    let prefix = header[26..34].to_vec();
    let mut index: u32 = 0;
    let mut total = 0u64;
    let mut length = [0u8; 4];
    input.read_exact(&mut length).map_err(|_| "The backup is cut short")?;
    loop {
        let size = u32::from_le_bytes(length) as usize;
        if !(16..=CHUNK + 16).contains(&size) {
            return Err("The backup is damaged".into());
        }
        let mut chunk = vec![0u8; size];
        input.read_exact(&mut chunk).map_err(|_| "The backup is cut short")?;
        let last = match input.read_exact(&mut length) {
            Ok(()) => false,
            Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => true,
            Err(err) => return Err(err.into()),
        };
        let plain = key
            .open_in_place(nonce(&prefix, index), Aad::from(associated(&header, index, last)), &mut chunk)
            .map_err(|_| "Wrong passphrase, or the backup was changed or cut short")?;
        output.write_all(plain)?;
        total += plain.len() as u64;
        if last {
            break;
        }
        index = index.checked_add(1).ok_or("The backup is damaged")?;
    }
    output.flush()?;
    Ok(total)
}

fn stamp(at: i64) -> String {
    let day = crate::timesheet::civil_day(at.div_euclid(86_400)).replace('-', "");
    let seconds = at.rem_euclid(86_400);
    format!("{day}-{:02}{:02}{:02}", seconds / 3600, seconds % 3600 / 60, seconds % 60)
}

fn backups_in(folder: &Path) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
    let mut files: Vec<_> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with("cortexos-") && name.ends_with(&format!(".{EXTENSION}"))
        })
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            Some((entry.path(), meta.len(), meta.modified().ok()?))
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

impl Record {
    /// Turns backups on: `folder` gets the files; the key comes from `passphrase`.
    pub fn configure_backup(&self, folder: &Path, passphrase: &str, every_hours: i64, keep: usize) -> SourceResult<()> {
        if passphrase.chars().count() < MIN_PASSPHRASE {
            return Err(format!("Use a passphrase of at least {MIN_PASSPHRASE} characters").into());
        }
        fs::create_dir_all(folder)?;
        let folder = folder.canonicalize()?;
        let record_dir = self.path.parent().and_then(|dir| dir.canonicalize().ok());
        if record_dir.as_deref().is_some_and(|dir| folder.starts_with(dir)) {
            return Err("Choose a folder outside the record folder (ideally another drive)".into());
        }
        let mut salt = [0u8; 16];
        getrandom::fill(&mut salt).map_err(|err| err.to_string())?;
        let key = derive_key(passphrase, &salt, ROUNDS);
        self.set_setting(FOLDER, &folder.to_string_lossy())?;
        self.set_setting(SALT, &hex(&salt))?;
        self.set_setting(KEY, &crate::google::seal(&key)?)?;
        self.set_setting(EVERY, &every_hours.clamp(1, 24 * 30).to_string())?;
        self.set_setting(KEEP, &keep.clamp(1, 365).to_string())?;
        Ok(())
    }

    pub fn disable_backup(&self) -> SourceResult<()> {
        for key in [FOLDER, SALT, KEY, EVERY, KEEP, LAST] {
            self.delete_setting(key)?;
        }
        Ok(())
    }

    pub fn backup_status(&self, now: i64) -> SourceResult<BackupStatus> {
        let folder = self.setting(FOLDER)?;
        let every_hours = self.setting(EVERY)?.and_then(|v| v.parse().ok()).unwrap_or(24);
        let keep = self.setting(KEEP)?.and_then(|v| v.parse().ok()).unwrap_or(7);
        let last = self.setting(LAST)?.and_then(|v| v.parse().ok());
        let files = folder
            .as_deref()
            .map(|folder| {
                backups_in(Path::new(folder))
                    .into_iter()
                    .rev()
                    .map(|(path, bytes, modified)| BackupFile {
                        path: path.to_string_lossy().into_owned(),
                        bytes,
                        at: modified.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(BackupStatus {
            configured: folder.is_some() && self.setting(KEY)?.is_some(),
            next_due: folder.as_ref().map(|_| last.map_or(now, |last: i64| last + every_hours * 3600)),
            folder,
            every_hours,
            keep,
            last,
            files,
        })
    }

    /// Makes one backup now. Returns the file written.
    pub fn backup_now(&self, now: i64) -> SourceResult<BackupFile> {
        let folder = PathBuf::from(self.setting(FOLDER)?.ok_or("Backups aren't set up: run cortexos backup setup <folder>")?);
        let salt: [u8; 16] = unhex(&self.setting(SALT)?.ok_or("Backup salt missing")?)?.try_into().map_err(|_| "Bad backup salt")?;
        let key: [u8; 32] = crate::google::unseal(&self.setting(KEY)?.ok_or("Backup key missing")?)?.try_into().map_err(|_| "Bad backup key")?;
        let keep: usize = self.setting(KEEP)?.and_then(|v| v.parse().ok()).unwrap_or(7);
        fs::create_dir_all(&folder)?;

        // An online snapshot next to the record (same protection), deleted when done.
        let record_dir = self.path.parent().ok_or("Record has no folder")?;
        let snapshot = tempfile::Builder::new().prefix(".backup-").suffix(".db").tempfile_in(record_dir)?;
        self.read(|db| {
            let mut copy = rusqlite::Connection::open(snapshot.path())?;
            let backup = rusqlite::backup::Backup::new(db, &mut copy)?;
            backup.run_to_completion(512, std::time::Duration::from_millis(2), None)
        })?;

        let name = format!("cortexos-{}.{EXTENSION}", stamp(now));
        let target = folder.join(&name);
        let partial = folder.join(format!("{name}.partial"));
        let result = (|| -> SourceResult<u64> {
            let input = std::io::BufReader::new(fs::File::open(snapshot.path())?);
            let mut output = std::io::BufWriter::new(fs::File::create(&partial)?);
            let bytes = seal_stream(input, &mut output, &key, &salt, ROUNDS)?;
            output.into_inner().map_err(|err| err.into_error())?.sync_all()?;
            fs::rename(&partial, &target)?;
            Ok(bytes)
        })();
        drop(snapshot);
        let bytes = result.inspect_err(|_| {
            let _ = fs::remove_file(&partial);
        })?;
        self.set_setting(LAST, &now.to_string())?;
        let files = backups_in(&folder);
        if files.len() > keep {
            for (path, ..) in &files[..files.len() - keep] {
                let _ = fs::remove_file(path);
            }
        }
        Ok(BackupFile { path: target.to_string_lossy().into_owned(), bytes, at: now })
    }

    /// Whether a scheduled backup is due now.
    pub fn backup_due(&self, now: i64) -> bool {
        self.backup_status(now).is_ok_and(|status| status.configured && status.next_due.is_some_and(|due| due <= now))
    }

    /// Checks a backup opens with the stored key (or a passphrase) without writing it anywhere.
    pub fn verify_backup(&self, file: &Path, passphrase: Option<&str>) -> SourceResult<u64> {
        let (salt, rounds) = read_header(fs::File::open(file)?)?;
        let key = match passphrase {
            Some(passphrase) => derive_key(passphrase, &salt, rounds),
            None => {
                let stored_salt = self.setting(SALT)?.map(|salt| unhex(&salt)).transpose()?;
                if stored_salt.as_deref() != Some(&salt[..]) {
                    return Err("This backup was made with another passphrase setup; give its passphrase".into());
                }
                crate::google::unseal(&self.setting(KEY)?.ok_or("Backup key missing")?)?.try_into().map_err(|_| "Bad backup key")?
            }
        };
        open_stream(std::io::BufReader::new(fs::File::open(file)?), std::io::sink(), &key)
    }
}

/// Decrypts `file` into a new record at `target` (which must not exist) and checks it.
pub fn restore(file: &Path, target: &Path, passphrase: &str) -> SourceResult<u64> {
    if target.exists() {
        return Err(format!("{} already exists; restore to a new path", target.display()).into());
    }
    let (salt, rounds) = read_header(fs::File::open(file)?)?;
    let key = derive_key(passphrase, &salt, rounds);
    let partial = target.with_extension("restoring");
    let result = (|| -> SourceResult<u64> {
        let mut output = std::io::BufWriter::new(fs::File::create(&partial)?);
        let bytes = open_stream(std::io::BufReader::new(fs::File::open(file)?), &mut output, &key)?;
        output.into_inner().map_err(|err| err.into_error())?.sync_all()?;
        let check: String = rusqlite::Connection::open(&partial)?.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        if check != "ok" {
            return Err(format!("The restored record failed its check: {check}").into());
        }
        fs::rename(&partial, target)?;
        Ok(bytes)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&partial);
    }
    result
}

/// Reads a passphrase from the terminal without echoing it, or from CORTEXOS_BACKUP_PASSPHRASE.
pub fn read_passphrase(prompt: &str) -> SourceResult<String> {
    if let Ok(passphrase) = std::env::var("CORTEXOS_BACKUP_PASSPHRASE") {
        return Ok(passphrase);
    }
    eprint!("{prompt}");
    std::io::stderr().flush()?;
    let _echo = EchoOff::new();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    eprintln!();
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

/// Turns terminal echo off until dropped (best effort; a pipe has no echo anyway).
struct EchoOff {
    #[cfg(windows)]
    restore: Option<(windows_sys::Win32::Foundation::HANDLE, u32)>,
    #[cfg(unix)]
    restore: Option<libc::termios>,
}

impl EchoOff {
    fn new() -> Self {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Console::{ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, SetConsoleMode};
            // SAFETY: console mode queries on this process's own stdin handle.
            unsafe {
                let handle = GetStdHandle(STD_INPUT_HANDLE);
                let mut mode = 0u32;
                if GetConsoleMode(handle, &mut mode) != 0 && SetConsoleMode(handle, mode & !ENABLE_ECHO_INPUT) != 0 {
                    return Self { restore: Some((handle, mode)) };
                }
            }
            Self { restore: None }
        }
        #[cfg(unix)]
        {
            // SAFETY: termios get/set on stdin with a zeroed, then filled, struct.
            unsafe {
                let mut term: libc::termios = std::mem::zeroed();
                if libc::tcgetattr(0, &mut term) == 0 {
                    let original = term;
                    term.c_lflag &= !libc::ECHO;
                    if libc::tcsetattr(0, libc::TCSANOW, &term) == 0 {
                        return Self { restore: Some(original) };
                    }
                }
            }
            Self { restore: None }
        }
    }
}

impl Drop for EchoOff {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some((handle, mode)) = self.restore {
            // SAFETY: restores the mode read in `new`.
            unsafe {
                windows_sys::Win32::System::Console::SetConsoleMode(handle, mode);
            }
        }
        #[cfg(unix)]
        if let Some(original) = self.restore {
            // SAFETY: restores the termios read in `new`.
            unsafe {
                libc::tcsetattr(0, libc::TCSANOW, &original);
            }
        }
    }
}

/// Backup state for the desktop's health dot, read without opening the record for writing.
pub fn quick_status(record: &Path) -> serde_json::Value {
    let read = || -> rusqlite::Result<(Option<String>, Option<String>, Option<String>)> {
        let db = rusqlite::Connection::open_with_flags(record, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let get = |key: &str| db.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| row.get(0)).ok();
        Ok((get(FOLDER), get(LAST), get(EVERY)))
    };
    match read() {
        Ok((folder, last, every)) => serde_json::json!({
            "configured": folder.is_some(),
            "last": last.and_then(|v| v.parse::<i64>().ok()),
            "every_hours": every.and_then(|v| v.parse::<i64>().ok()).unwrap_or(24),
        }),
        Err(_) => serde_json::json!({"configured": false}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(size: usize) {
        let data: Vec<u8> = (0..size).map(|i| (i * 31 % 251) as u8).collect();
        let salt = [7u8; 16];
        let key = derive_key("correct horse battery", &salt, 1000);
        let mut sealed = Vec::new();
        seal_stream(&data[..], &mut sealed, &key, &salt, 1000).unwrap();
        assert_eq!(read_header(&sealed[..]).unwrap(), (salt, 1000));
        let mut opened = Vec::new();
        open_stream(&sealed[..], &mut opened, &key).unwrap();
        assert_eq!(opened, data, "size {size}");
    }

    #[test]
    fn sealed_streams_round_trip_at_chunk_edges() {
        for size in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK + 5] {
            roundtrip(size);
        }
    }

    #[test]
    fn tampering_truncation_and_wrong_keys_fail() {
        let data = vec![42u8; CHUNK * 2 + 10];
        let salt = [1u8; 16];
        let key = derive_key("correct horse battery", &salt, 1000);
        let mut sealed = Vec::new();
        seal_stream(&data[..], &mut sealed, &key, &salt, 1000).unwrap();
        let wrong = derive_key("wrong horse battery", &salt, 1000);
        assert!(open_stream(&sealed[..], std::io::sink(), &wrong).is_err());
        let mut flipped = sealed.clone();
        let at = flipped.len() / 2;
        flipped[at] ^= 1;
        assert!(open_stream(&flipped[..], std::io::sink(), &key).is_err());
        // Dropping the whole last chunk leaves a valid-looking stream that must still fail.
        let first_two = HEADER + 2 * (4 + CHUNK + 16);
        assert!(open_stream(&sealed[..first_two], std::io::sink(), &key).is_err());
        let mut salted = sealed.clone();
        salted[10] ^= 1;
        assert!(open_stream(&salted[..], std::io::sink(), &key).is_err(), "the header is authenticated");
    }

    #[test]
    fn backs_up_prunes_verifies_and_restores_a_record() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record").join("record.db").tap_mkdir()).unwrap();
        record.set_setting("marker", "hello").unwrap();
        let folder = directory.path().join("backups");
        assert!(record.configure_backup(&folder, "short", 24, 2).is_err());
        assert!(record.configure_backup(&directory.path().join("record").join("inside"), "long enough passphrase", 24, 2).is_err());
        record.configure_backup(&folder, "long enough passphrase", 24, 2).unwrap();
        let now = 1_800_000_000;
        assert!(record.backup_due(now));
        for step in 0..3 {
            record.backup_now(now + step).unwrap();
        }
        assert!(!record.backup_due(now + 3));
        assert!(record.backup_due(now + 2 + 24 * 3600));
        let status = record.backup_status(now + 3).unwrap();
        assert_eq!(status.files.len(), 2, "keeps the newest two");
        let newest = PathBuf::from(&status.files[0].path);
        assert!(newest.to_string_lossy().ends_with("20270115-080002.cxbk"), "{}", newest.display());
        let plain = fs::read(&newest).unwrap();
        assert!(!plain.windows(5).any(|w| w == b"hello"), "nothing readable in the file");
        assert!(record.verify_backup(&newest, None).unwrap() > 0);
        assert!(record.verify_backup(&newest, Some("not the passphrase")).is_err());

        let restored = directory.path().join("restored.db");
        assert!(restore(&newest, &restored, "wrong passphrase!!").is_err());
        assert!(!restored.exists());
        restore(&newest, &restored, "long enough passphrase").unwrap();
        let copy = rusqlite::Connection::open(&restored).unwrap();
        let marker: String = copy.query_row("SELECT value FROM settings WHERE key = 'marker'", [], |row| row.get(0)).unwrap();
        assert_eq!(marker, "hello");
        assert!(restore(&newest, &restored, "long enough passphrase").is_err(), "never overwrites");
        assert!(fs::read_dir(directory.path().join("record")).unwrap().flatten().all(|entry| !entry.file_name().to_string_lossy().starts_with(".backup-")), "snapshot removed");
    }

    trait TapMkdir {
        fn tap_mkdir(self) -> Self;
    }
    impl TapMkdir for PathBuf {
        fn tap_mkdir(self) -> Self {
            fs::create_dir_all(self.parent().unwrap()).unwrap();
            self
        }
    }
}
