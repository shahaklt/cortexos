use crate::source::{Health, Source, SourceResult};
use crate::{Attribution, Entry, Record, Tier};
use notify::event::{ModifyKind, RenameMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const DEBOUNCE: Duration = Duration::from_secs(2);

struct Watch {
    _watcher: RecommendedWatcher,
    events: Receiver<notify::Result<Event>>,
}

pub struct FileSource {
    root: PathBuf,
    watch: Option<Watch>,
    pending: BTreeMap<PathBuf, (Instant, &'static str)>,
    captured: u64,
    last_capture: Option<i64>,
}

impl FileSource {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            watch: None,
            pending: BTreeMap::new(),
            captured: 0,
            last_capture: None,
        }
    }

    fn queue(&mut self, event: Event) {
        let operation = match event.kind {
            EventKind::Create(_) => "file-create",
            EventKind::Remove(_) => "file-delete",
            EventKind::Modify(ModifyKind::Name(RenameMode::From)) => "file-rename-from",
            EventKind::Modify(ModifyKind::Name(RenameMode::To)) => "file-rename-to",
            EventKind::Modify(ModifyKind::Name(_)) => "file-rename",
            EventKind::Modify(ModifyKind::Data(_)) => "file-edit",
            _ => return,
        };
        for path in event.paths {
            if !allowed(&self.root, &path) {
                continue;
            }
            let kind = self.pending.get(&path).map_or(operation, |(_, previous)| {
                if operation == "file-edit" && *previous != "file-delete" {
                    previous
                } else {
                    operation
                }
            });
            self.pending.insert(path, (Instant::now() + DEBOUNCE, kind));
        }
    }
}

impl Source for FileSource {
    fn probe(&self) -> SourceResult<bool> {
        Ok(self.root.try_exists()? && self.root.is_dir())
    }

    fn enable(&mut self) -> SourceResult<()> {
        if self.watch.is_some() {
            return Ok(());
        }
        self.root = self.root.canonicalize()?;
        if !self.root.is_dir() {
            return Err("File capture root must be a directory".into());
        }
        let (sender, events) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |event| {
            let _ = sender.send(event);
        })?;
        watcher.watch(&self.root, RecursiveMode::Recursive)?;
        self.watch = Some(Watch {
            _watcher: watcher,
            events,
        });
        Ok(())
    }

    fn pause(&mut self) -> SourceResult<()> {
        self.watch = None;
        self.pending.clear();
        Ok(())
    }

    fn backfill(&mut self, _: &Record) -> SourceResult<u64> {
        if self.watch.is_none() {
            return Err("File source is paused".into());
        }
        // Existing files have no observed edit events.
        Ok(0)
    }

    fn live(&mut self, record: &Record) -> SourceResult<u64> {
        let watch = self.watch.as_ref().ok_or("File source is paused")?;
        if record.source_paused("file-events")? {
            self.pending.clear();
            while watch.events.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(200));
            return Ok(0);
        }
        match watch.events.recv_timeout(Duration::from_millis(200)) {
            Ok(event) => self.queue(event?),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("Inotify watcher stopped".into()),
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
        let due: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, (deadline, _))| *deadline <= Instant::now())
            .take(500)
            .map(|(path, (_, kind))| {
                let content = snapshot(&self.root, path).unwrap_or_default();
                (
                    path,
                    *kind,
                    // Shown without Windows' \\?\ canonical prefix.
                    format!("{}\n{content}", path.display().to_string().trim_start_matches(r"\\?\")),
                    format!("{}:{}:{kind}", now.as_nanos(), path.display()),
                )
            })
            .collect();
        let entries: Vec<_> = due
            .iter()
            .map(|(path, kind, content, event_id)| Entry {
                source: "file-events",
                source_ref: event_id,
                kind,
                default_tier: Tier::Activity,
                attribution: Attribution {
                    file: Some(path),
                    ..Attribution::default()
                },
                occurred_at: now.as_secs() as i64,
                content,
            })
            .collect();
        if entries.is_empty() {
            return Ok(0);
        }
        let count = record.import(&entries)?.len() as u64;
        let paths: Vec<_> = due.into_iter().map(|(path, ..)| path.clone()).collect();
        for path in paths {
            self.pending.remove(&path);
        }
        self.captured += count;
        self.last_capture = Some(now.as_secs() as i64);
        Ok(count)
    }

    fn health(&self) -> Health {
        Health {
            enabled: self.watch.is_some(),
            captured: self.captured,
            last_capture: self.last_capture,
            detail: Some(self.root.display().to_string()),
        }
    }
}

fn allowed(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root).is_ok_and(|relative| {
        relative.components().all(|component| {
            let name = component.as_os_str().to_string_lossy();
            !matches!(name.as_ref(), ".git" | ".ssh" | "node_modules" | "target")
                && !name.starts_with(".env")
        })
    })
}

fn snapshot(root: &Path, path: &Path) -> Option<String> {
    let extension = path.extension()?.to_str()?;
    if !matches!(
        extension,
        "md" | "txt" | "rs" | "js" | "ts" | "py" | "go" | "css" | "html"
    ) {
        return None;
    }
    let resolved = path.canonicalize().ok()?;
    if resolved != path || !allowed(root, &resolved) || !resolved.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(resolved)
        .ok()?
        .take(2052)
        .read_to_end(&mut bytes)
        .ok()?;
    match String::from_utf8(bytes) {
        Ok(text) => Some(text),
        Err(error) if error.utf8_error().error_len().is_none() => {
            let end = error.utf8_error().valid_up_to();
            String::from_utf8(error.into_bytes()[..end].to_vec()).ok()
        }
        Err(_) => None,
    }
}

/// Records files under `root` modified after `since` (Unix seconds): changes made while the
/// recorder wasn't running. Call it once the watcher is enabled, so nothing falls between the two.
/// Excluded folders are skipped as for live events, and the walk stops after 50,000 entries.
pub fn catch_up(record: &Record, root: &Path, since: i64) -> SourceResult<u64> {
    if record.source_paused("file-events")? {
        return Ok(0);
    }
    let root = root.canonicalize()?;
    let mut found = Vec::new();
    let mut stack = vec![root.clone()];
    let mut visited = 0;
    while let Some(directory) = stack.pop() {
        for item in std::fs::read_dir(&directory).into_iter().flatten().flatten() {
            visited += 1;
            if visited > 50_000 {
                stack.clear();
                break;
            }
            let path = item.path();
            if !allowed(&root, &path) {
                continue;
            }
            let Ok(kind) = item.file_type() else { continue };
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file() {
                let modified = item
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |age| age.as_secs() as i64);
                if modified > since {
                    found.push((path, modified));
                }
            }
        }
    }
    let rows: Vec<_> = found
        .iter()
        .map(|(path, modified)| {
            let content = snapshot(&root, path).unwrap_or_default();
            (
                format!("{}\n{content}", path.display().to_string().trim_start_matches(r"\\?\")),
                format!("catch-up:{modified}:{}", path.display()),
            )
        })
        .collect();
    let entries: Vec<_> = found
        .iter()
        .zip(&rows)
        .map(|((path, modified), (content, source_ref))| Entry {
            source: "file-events",
            source_ref,
            kind: "file-edit",
            default_tier: Tier::Activity,
            attribution: Attribution {
                file: Some(path),
                ..Attribution::default()
            },
            occurred_at: *modified,
            content,
        })
        .collect();
    if entries.is_empty() {
        return Ok(0);
    }
    Ok(record.import(&entries)?.len() as u64)
}

#[cfg(test)]
mod catch_up_tests {
    use crate::Record;

    #[test]
    fn records_files_changed_while_not_running_and_skips_excluded_folders() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let root = directory.path().join("Documents");
        std::fs::create_dir_all(root.join("notes")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join("notes/plan.md"), "Harbour plan").unwrap();
        std::fs::write(root.join(".git/config"), "secret").unwrap();
        assert_eq!(super::catch_up(&record, &root, 0).unwrap(), 1);
        let content: String = record
            .read(|db| db.query_row("SELECT CAST(content AS TEXT) FROM entries", [], |row| row.get(0)))
            .unwrap();
        assert!(!content.starts_with(r"\\?\") && content.ends_with("Harbour plan"), "{content}");
        // Nothing newer than now: nothing to record.
        assert_eq!(super::catch_up(&record, &root, i64::MAX / 2).unwrap(), 0);
    }
}
