//! `cortex backup`: an encrypted, incremental copy of your files (and the cortexOS record) in a
//! folder you choose, normally an external drive.
//!
//! Layout under `<destination>/cortex-backup/`: `salt`, `objects/<aa>/<id>` and
//! `snapshots/<time>.manifest`. File contents and manifests use the sealed format of `backup.rs`
//! (ChaCha20-Poly1305). An object's id is a keyed hash of its contents, so identical files are
//! stored once and the folder tells a reader nothing about names or contents. A later run only
//! reads files whose size or modification time changed.

use crate::backup::{derive_key, open_stream, seal_stream};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read};
use std::path::{Path, PathBuf};

const ROUNDS: u32 = 600_000;
const DIR: &str = "cortex-backup";

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Settings {
    pub destination: PathBuf,
    /// The key derived from your passphrase, kept so later runs need no typing (file mode 0600).
    pub key: String,
    pub salt: String,
    /// Extra names or home-relative paths to leave out.
    #[serde(default)]
    pub skip: Vec<String>,
}

/// Folders that are rebuilt, re-downloaded, or that macOS will not let a program read.
const SKIP_NAMES: [&str; 10] = ["node_modules", "target", "__pycache__", ".venv", "venv", "DerivedData", ".Trash", ".cache", ".npm", ".rustup"];
const SKIP_PATHS: [&str; 7] = ["Library/Caches", "Library/Developer", "Library/Containers", "Library/Group Containers", "Library/Logs", ".cargo/registry", "Library/CloudStorage"];

fn skipped(rel: &str, name: &str, extra: &[String]) -> bool {
    SKIP_NAMES.contains(&name) || SKIP_PATHS.contains(&rel) || extra.iter().any(|s| s == name || s.trim_end_matches('/') == rel)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Result<Vec<u8>, String> {
    (0..text.len()).step_by(2).map(|i| text.get(i..i + 2).and_then(|p| u8::from_str_radix(p, 16).ok()).ok_or_else(|| "damaged settings".to_owned())).collect()
}

impl Settings {
    fn key(&self) -> Result<[u8; 32], String> {
        unhex(&self.key)?.try_into().map_err(|_| "damaged key".into())
    }
    fn salt(&self) -> Result<[u8; 16], String> {
        unhex(&self.salt)?.try_into().map_err(|_| "damaged salt".into())
    }
    fn root(&self) -> PathBuf {
        self.destination.join(DIR)
    }

    pub fn load(path: &Path) -> Option<Settings> {
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        std::io::Write::write_all(&mut options.open(path).map_err(|e| e.to_string())?, text.as_bytes()).map_err(|e| e.to_string())
    }
}

/// Prepares `destination`. Reusing a folder that already holds a backup needs its passphrase.
pub fn configure(destination: &Path, passphrase: &str, home: &Path) -> Result<Settings, String> {
    if passphrase.chars().count() < 12 {
        return Err("Use a passphrase of 12 characters or more".into());
    }
    if !destination.is_dir() {
        return Err(format!("{} is not a folder (is the drive plugged in?)", destination.display()));
    }
    let destination = destination.canonicalize().map_err(|e| e.to_string())?;
    if home.canonicalize().is_ok_and(|h| destination == h) {
        return Err("Pick a folder or drive other than your home folder itself".into());
    }
    let root = destination.join(DIR);
    std::fs::create_dir_all(root.join("snapshots")).map_err(|e| e.to_string())?;
    let salt: [u8; 16] = match std::fs::read(root.join("salt")) {
        Ok(bytes) => bytes.try_into().map_err(|_| "the backup's salt file is damaged")?,
        Err(_) => {
            let mut salt = [0u8; 16];
            getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
            std::fs::write(root.join("salt"), salt).map_err(|e| e.to_string())?;
            salt
        }
    };
    let key = derive_key(passphrase, &salt, ROUNDS);
    let settings = Settings { destination, key: hex(&key), salt: hex(&salt), skip: Vec::new() };
    if let Some(newest) = snapshots(&settings).last() {
        read_manifest(&settings, newest).map_err(|_| "That passphrase does not open the backup already in this folder")?;
    }
    Ok(settings)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub rel: String,
    pub path: PathBuf,
    pub size: u64,
    pub modified: u64,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub files: Vec<Found>,
    pub bytes: u64,
    /// Folders or files that could not be read (usually macOS privacy protection).
    pub unreadable: Vec<String>,
    /// Cloud placeholders whose contents are not on this computer.
    pub placeholders: usize,
}

impl Scan {
    /// Size per top-level folder, largest first.
    pub fn by_folder(&self) -> Vec<(String, u64)> {
        let mut sizes: HashMap<&str, u64> = HashMap::new();
        for f in &self.files {
            let top = f.rel.split_once('/').map_or("(files in home)", |(t, _)| t);
            *sizes.entry(top).or_default() += f.size;
        }
        let mut out: Vec<(String, u64)> = sizes.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        out
    }
}

/// Everything under `home` that would be backed up. Links are not followed; `avoid` (the
/// destination) is never read.
pub fn scan(home: &Path, avoid: Option<&Path>, extra: &[String]) -> Scan {
    let mut scan = Scan::default();
    let mut stack = vec![home.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => { scan.unreadable.push(dir.display().to_string()); continue; }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { scan.unreadable.push(path.display().to_string()); continue };
            let rel = path.strip_prefix(home).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            let name = entry.file_name().to_string_lossy().into_owned();
            if skipped(&rel, &name, extra) || avoid.is_some_and(|a| path == a) {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                // A file with a size but no blocks lives in the cloud; reading it would download it.
                #[cfg(target_os = "macos")]
                if meta.len() > 0 && std::os::unix::fs::MetadataExt::blocks(&meta) == 0 {
                    scan.placeholders += 1;
                    continue;
                }
                let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
                scan.bytes += meta.len();
                scan.files.push(Found { rel, path, size: meta.len(), modified });
            }
        }
    }
    scan.files.sort_by(|a, b| a.rel.cmp(&b.rel));
    scan
}

#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    size: u64,
    modified: u64,
    object: String,
}

type Manifest = BTreeMap<String, Entry>;

fn snapshots(settings: &Settings) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(settings.root().join("snapshots")).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "manifest")).collect()).unwrap_or_default();
    all.sort();
    all
}

fn read_manifest(settings: &Settings, path: &Path) -> Result<Manifest, String> {
    let mut plain = Vec::new();
    open_stream(BufReader::new(File::open(path).map_err(|e| e.to_string())?), &mut plain, &settings.key()?).map_err(|e| e.to_string())?;
    serde_json::from_slice(&plain).map_err(|e| e.to_string())
}

fn object_path(settings: &Settings, id: &str) -> PathBuf {
    settings.root().join("objects").join(&id[..2]).join(id)
}

/// Seals into a temporary file and renames, so an interrupted run never leaves half an object.
fn seal_to(settings: &Settings, input: impl Read, target: &Path) -> Result<(), String> {
    let parent = target.parent().ok_or("no folder")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let part = target.with_extension("part");
    let result = File::create(&part).map_err(|e| e.to_string()).and_then(|f| {
        let mut out = BufWriter::new(f);
        seal_stream(input, &mut out, &settings.key()?, &settings.salt()?, ROUNDS).map_err(|e| e.to_string())?;
        std::io::Write::flush(&mut out).map_err(|e| e.to_string())
    });
    match result {
        Ok(()) => std::fs::rename(&part, target).map_err(|e| e.to_string()),
        Err(e) => { let _ = std::fs::remove_file(&part); Err(e) }
    }
}

fn content_id(settings: &Settings, path: &Path) -> std::io::Result<String> {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &settings.key().map_err(std::io::Error::other)?);
    let mut mac = ring::hmac::Context::with_key(&key);
    let mut file = File::open(path)?;
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 { break; }
        mac.update(&buffer[..n]);
    }
    Ok(hex(mac.sign().as_ref()))
}

#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub files: usize,
    pub stored: usize,
    pub stored_bytes: u64,
    pub unchanged: usize,
    pub failed: Vec<String>,
}

/// Bytes a run would have to add: files that are new or changed since the last snapshot.
pub fn pending_bytes(settings: &Settings, scan: &Scan) -> u64 {
    let last = snapshots(settings).last().and_then(|p| read_manifest(settings, p).ok()).unwrap_or_default();
    scan.files.iter().filter(|f| !last.get(&f.rel).is_some_and(|e| e.size == f.size && e.modified == f.modified)).map(|f| f.size).sum()
}

/// Copies what is new or changed and writes a snapshot. `stamp` names it (seconds since 1970).
pub fn run(settings: &Settings, scan: &Scan, stamp: u64, progress: &dyn Fn(usize, usize)) -> Result<Report, String> {
    if !settings.root().join("salt").is_file() {
        return Err(format!("{} is not there. Plug the drive in.", settings.root().display()));
    }
    let last = match snapshots(settings).last() {
        Some(p) => read_manifest(settings, p)?,
        None => Manifest::new(),
    };
    let mut manifest = Manifest::new();
    let mut report = Report::default();
    for (i, f) in scan.files.iter().enumerate() {
        if i % 500 == 0 { progress(i, scan.files.len()); }
        if let Some(e) = last.get(&f.rel).filter(|e| e.size == f.size && e.modified == f.modified && object_path(settings, &e.object).is_file()) {
            manifest.insert(f.rel.clone(), e.clone());
            report.unchanged += 1;
            continue;
        }
        let id = match content_id(settings, &f.path) {
            Ok(id) => id,
            Err(_) => { report.failed.push(f.rel.clone()); continue; }
        };
        let target = object_path(settings, &id);
        if !target.is_file() {
            let source = match File::open(&f.path) {
                Ok(s) => s,
                Err(_) => { report.failed.push(f.rel.clone()); continue; }
            };
            // A failure here is the destination (full, unplugged): stop rather than fail 100,000 times.
            seal_to(settings, BufReader::new(source), &target).map_err(|e| format!("stopped at {}: {e}. What was copied is kept; run it again to continue.", f.rel))?;
            report.stored += 1;
            report.stored_bytes += f.size;
        }
        manifest.insert(f.rel.clone(), Entry { size: f.size, modified: f.modified, object: id });
    }
    report.files = manifest.len();
    let bytes = serde_json::to_vec(&manifest).map_err(|e| e.to_string())?;
    seal_to(settings, bytes.as_slice(), &settings.root().join("snapshots").join(format!("{stamp:012}.manifest")))?;
    Ok(report)
}

/// (how many snapshots, files in the newest, when it was made)
pub fn status(settings: &Settings) -> Result<(usize, usize, Option<u64>), String> {
    let all = snapshots(settings);
    let Some(newest) = all.last() else { return Ok((0, 0, None)) };
    let files = read_manifest(settings, newest)?.len();
    Ok((all.len(), files, newest.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse().ok())))
}

/// Writes the files under `prefix` (empty: everything) from the newest snapshot into `out`,
/// never over a file that is already there.
pub fn restore(settings: &Settings, prefix: &str, out: &Path) -> Result<(usize, usize), String> {
    let all = snapshots(settings);
    let manifest = read_manifest(settings, all.last().ok_or("there is no snapshot to restore")?)?;
    let prefix = prefix.trim_matches('/');
    let (mut written, mut skipped_existing) = (0, 0);
    for (rel, entry) in manifest.iter().filter(|(r, _)| prefix.is_empty() || r.as_str() == prefix || r.starts_with(&format!("{prefix}/"))) {
        if Path::new(rel).components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            return Err(format!("the snapshot holds an unsafe path: {rel}"));
        }
        let target = out.join(rel);
        if target.exists() { skipped_existing += 1; continue; }
        std::fs::create_dir_all(target.parent().ok_or("no folder")?).map_err(|e| e.to_string())?;
        let object = BufReader::new(File::open(object_path(settings, &entry.object)).map_err(|e| format!("{rel}: {e}"))?);
        let mut file = BufWriter::new(File::create(&target).map_err(|e| e.to_string())?);
        open_stream(object, &mut file, &settings.key()?).map_err(|e| format!("{rel}: {e}"))?;
        written += 1;
    }
    Ok((written, skipped_existing))
}

/// A consistent copy of the cortexOS record, safe to take while it is being written.
pub fn copy_record(record: &crate::Record, target: &Path) -> Result<(), String> {
    let _ = std::fs::remove_file(target);
    record.read(|db| db.execute("VACUUM INTO ?1", [target.to_string_lossy().as_ref()])).map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn backup_is_incremental_encrypted_and_restores() {
        let (home, drive, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        write(home.path(), "Documents/secret-plan.txt", "the launch code is 1234");
        write(home.path(), "Documents/copy.txt", "the launch code is 1234");
        write(home.path(), "code/app/node_modules/x.js", "dependency");
        write(home.path(), "Library/Caches/c", "cache");
        let settings = configure(drive.path(), "correct horse battery", home.path()).unwrap();
        let first = scan(home.path(), None, &[]);
        assert_eq!(first.files.iter().map(|f| f.rel.as_str()).collect::<Vec<_>>(), ["Documents/copy.txt", "Documents/secret-plan.txt"]);
        let r = run(&settings, &first, 100, &|_, _| {}).unwrap();
        assert_eq!((r.files, r.stored, r.unchanged), (2, 1, 0), "identical contents are stored once");
        for entry in walk(drive.path()) {
            let data = std::fs::read(&entry).unwrap();
            assert!(!String::from_utf8_lossy(&data).contains("launch code") && !entry.to_string_lossy().contains("secret"), "{entry:?}");
        }
        let again = run(&settings, &scan(home.path(), None, &[]), 200, &|_, _| {}).unwrap();
        assert_eq!((again.stored, again.unchanged), (0, 2));
        assert_eq!(status(&settings).unwrap(), (2, 2, Some(200)));
        assert_eq!(restore(&settings, "Documents", out.path()).unwrap(), (2, 0));
        assert_eq!(std::fs::read_to_string(out.path().join("Documents/secret-plan.txt")).unwrap(), "the launch code is 1234");
        assert_eq!(restore(&settings, "", out.path()).unwrap(), (0, 2), "nothing is overwritten");
        assert!(configure(drive.path(), "a different passphrase", home.path()).is_err());
        assert!(configure(drive.path(), "short", home.path()).is_err());
    }

    fn walk(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir).unwrap().flatten().flat_map(|e| if e.path().is_dir() { walk(&e.path()) } else { vec![e.path()] }).collect()
    }
}
