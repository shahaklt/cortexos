use crate::{Record, source::SourceResult};
use rusqlite::{Result, TransactionBehavior, params};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct NoteRevision {
    pub version: i64,
    pub editor: String,
    pub created_at: i64,
    pub content: Vec<u8>,
}

impl Record {
    pub fn note_history(&self, id: i64) -> Result<Vec<NoteRevision>> {
        self.read(|db| {
            let mut statement = db.prepare_cached(
                "SELECT version, editor, time, body FROM (
                    SELECT 0 AS version, 'original' AS editor, ingested_at AS time, content AS body
                    FROM entries WHERE id = ?1 AND tier = 1 AND tombstoned = 0
                    UNION ALL
                    SELECT v.id, v.editor, v.created_at, v.content
                    FROM entry_versions v JOIN entries e ON e.id = v.entry_id
                    WHERE e.id = ?1 AND e.tier = 1 AND e.tombstoned = 0
                ) ORDER BY version DESC",
            )?;
            statement
                .query_map([id], |row| {
                    Ok(NoteRevision {
                        version: row.get(0)?,
                        editor: row.get(1)?,
                        created_at: row.get(2)?,
                        content: row.get(3)?,
                    })
                })?
                .collect()
        })
    }

    pub fn append_edit(&self, id: i64, base: i64, editor: &str, bytes: &[u8]) -> SourceResult<i64> {
        self.append_revision(id, base, editor, Revision::Edit(bytes))
    }

    pub fn restore_revision(
        &self,
        id: i64,
        base: i64,
        editor: &str,
        version: i64,
    ) -> SourceResult<i64> {
        self.append_revision(id, base, editor, Revision::Restore(version))
    }

    fn append_revision(
        &self,
        id: i64,
        base: i64,
        editor: &str,
        revision: Revision<'_>,
    ) -> SourceResult<i64> {
        if editor.trim().is_empty() {
            return Err("Missing editor".into());
        }
        let mut writer = self.writer.lock().unwrap();
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: i64 = tx.query_row(
            "SELECT coalesce((SELECT max(id) FROM entry_versions WHERE entry_id = entries.id), 0)
             FROM entries WHERE id = ?1 AND tier = 1 AND tombstoned = 0",
            [id],
            |row| row.get(0),
        )?;
        if current != base {
            return Err(format!(
                "Entry changed since version {base}; current version is {current}"
            )
            .into());
        }
        let restored;
        let content = match revision {
            Revision::Edit(bytes) => bytes,
            Revision::Restore(0) => {
                restored =
                    tx.query_row("SELECT content FROM entries WHERE id = ?1", [id], |row| {
                        row.get::<_, Vec<u8>>(0)
                    })?;
                &restored
            }
            Revision::Restore(version) => {
                restored = tx.query_row(
                    "SELECT content FROM entry_versions WHERE entry_id = ?1 AND id = ?2",
                    params![id, version],
                    |row| row.get::<_, Vec<u8>>(0),
                )?;
                &restored
            }
        };
        let version = tx.query_row(
            "INSERT INTO entry_versions(entry_id, content, editor)
             VALUES (?1, ?2, ?3) RETURNING id",
            params![id, content, editor],
            |row| row.get(0),
        )?;
        write_vault_file(&tx, id, content)?;
        use rusqlite::OptionalExtension;
        let root: Option<String> = tx
            .query_row(
                "SELECT root FROM vault_notes WHERE entry_id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(root) = root {
            update_wiki_links(&tx, &root)?;
        }
        tx.commit()?;
        Ok(version)
    }
}

fn write_vault_file(tx: &rusqlite::Transaction<'_>, id: i64, content: &[u8]) -> SourceResult<()> {
    use rusqlite::OptionalExtension;
    use std::{fs, io::Write, path::Path};

    let Some((root, relative, previous)) = tx.query_row(
        "SELECT root, relative_path, coalesce(
            (SELECT content FROM entry_versions WHERE entry_id = ?1 ORDER BY id DESC LIMIT 1 OFFSET 1),
            entries.content)
         FROM vault_notes JOIN entries ON entries.id = vault_notes.entry_id
         WHERE entry_id = ?1",
        [id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, Vec<u8>>(2)?)),
    ).optional()? else {
        return Ok(());
    };
    let root = Path::new(&root);
    let file = root.join(relative);
    if !file.starts_with(root) || file.canonicalize()? != file || !file.is_file() {
        return Err("Vault note path is no longer a regular file at its original location".into());
    }
    if fs::read(&file)? != previous {
        return Err("Vault file changed externally. Re-import before saving.".into());
    }
    let Some(parent) = file.parent() else {
        return Err("Vault file has no parent directory".into());
    };
    let mut replacement = tempfile::NamedTempFile::new_in(parent)?;
    replacement.write_all(content)?;
    replacement
        .as_file()
        .set_permissions(file.metadata()?.permissions())?;
    replacement.as_file().sync_all()?;
    if file.canonicalize()? != file || fs::read(&file)? != previous {
        return Err("Vault file changed while preparing the edit".into());
    }
    replacement.persist(&file)?;
    Ok(())
}

enum Revision<'a> {
    Edit(&'a [u8]),
    Restore(i64),
}

#[derive(Default, Serialize)]
pub struct VaultImport {
    pub created: u64,
    pub revised: u64,
    pub unchanged: u64,
    pub renamed: u64,
    pub deleted: u64,
}

impl Record {
    /// Import a selected Markdown directory without changing its files.
    pub fn import_vault(&self, root: &std::path::Path) -> crate::source::SourceResult<VaultImport> {
        use std::time::UNIX_EPOCH;

        let root = root.canonicalize()?;
        let root_key = root.to_str().ok_or("Vault path must be UTF-8")?;
        #[cfg(unix)]
        let root_identity = {
            use std::os::unix::fs::MetadataExt;
            let metadata = root.metadata()?;
            (metadata.dev(), metadata.ino())
        };
        let mut pending = vec![root.clone()];
        let mut files = Vec::new();
        while let Some(directory) = pending.pop() {
            for item in std::fs::read_dir(directory)? {
                let item = item?;
                if item.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                let kind = item.file_type()?;
                let path = item.path();
                if kind.is_dir() {
                    pending.push(path);
                } else if kind.is_file()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                {
                    files.push(path);
                }
            }
        }
        files.sort_unstable();
        let mut report = VaultImport::default();
        for file in files {
            if file.canonicalize()? != file {
                continue;
            }
            let relative = file
                .strip_prefix(&root)?
                .to_str()
                .ok_or("Note path must be UTF-8")?;
            let mut writer = self.writer.lock().unwrap();
            let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let content = std::fs::read(&file)?;
            let time = file
                .metadata()?
                .modified()?
                .duration_since(UNIX_EPOCH)?
                .as_secs() as i64;
            use rusqlite::OptionalExtension;
            let known = tx.query_row(
                "SELECT e.id, e.tombstoned, coalesce(
                    (SELECT content FROM entry_versions WHERE entry_id = e.id ORDER BY id DESC LIMIT 1), e.content)
                 FROM vault_notes v JOIN entries e ON e.id = v.entry_id
                 WHERE v.root = ?1 AND v.relative_path = ?2",
                params![root_key, relative],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, bool>(1)?, row.get::<_, Vec<u8>>(2)?)),
            ).optional()?;
            if let Some((id, deleted, current)) = known {
                if deleted || content == current {
                    report.unchanged += 1;
                } else {
                    tx.execute(
                        "INSERT INTO entry_versions(entry_id, content, editor) VALUES (?1, ?2, 'vault')",
                        params![id, content],
                    )?;
                    report.revised += 1;
                }
            } else {
                insert_vault_note(&tx, root_key, relative, time, &content)?;
                report.created += 1;
            }
            tx.commit()?;
        }
        let mut writer = self.writer.lock().unwrap();
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if root.canonicalize()? != root {
            return Err("Vault root changed during import".into());
        }
        let mapped = {
            let mut query =
                tx.prepare("SELECT relative_path, entry_id FROM vault_notes WHERE root = ?1")?;
            query
                .query_map([root_key], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                })?
                .collect::<Result<Vec<_>>>()?
        };
        for (relative, id) in mapped {
            match root.join(&relative).symlink_metadata() {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    report.deleted += tombstone_vault_note(&tx, root_key, &relative, id)?;
                }
                Err(err) => return Err(err.into()),
                Ok(_) => {}
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let metadata = root.symlink_metadata()?;
            if (metadata.dev(), metadata.ino()) != root_identity {
                return Err("Vault root was replaced during import".into());
            }
        }
        update_wiki_links(&tx, root_key)?;
        tx.commit()?;
        Ok(report)
    }
}

fn tombstone_vault_note(
    tx: &rusqlite::Transaction<'_>,
    root: &str,
    relative: &str,
    id: i64,
) -> Result<u64> {
    let deleted = tx.execute(
        "UPDATE entries SET tombstoned = 1 WHERE id = ?1 AND tombstoned = 0",
        [id],
    )?;
    tx.execute(
        "DELETE FROM links WHERE source = 'vault-wikilink' AND kind = 'derived' AND from_entry = ?1",
        [id],
    )?;
    tx.execute(
        "DELETE FROM vault_notes WHERE root = ?1 AND relative_path = ?2 AND entry_id = ?3",
        params![root, relative, id],
    )?;
    Ok(deleted as u64)
}

fn insert_vault_note(
    tx: &rusqlite::Transaction<'_>,
    root_key: &str,
    relative: &str,
    time: i64,
    content: &[u8],
) -> SourceResult<i64> {
    let identity = serde_json::to_string(&(root_key, relative))?;
    let id: i64 = tx.query_row(
        "INSERT INTO entries(source, source_ref, kind, tier, occurred_at, content, content_hash)
         VALUES ('markdown-vault', ?1, 'note', 1, ?2, ?3, randomblob(32)) RETURNING id",
        params![identity, time, content],
        |row| row.get(0),
    )?;
    tx.execute(
        "INSERT INTO vault_notes VALUES (?1, ?2, ?3)",
        params![root_key, relative, id],
    )?;
    Ok(id)
}

enum VaultLocation<'a> {
    Entry(i64),
    Root(&'a str),
}

impl Record {
    pub fn create_wiki_note(&self, from: i64, target: &str) -> SourceResult<i64> {
        self.ensure_vault_note(VaultLocation::Entry(from), target, None)
    }

    pub fn daily_note(&self, from: i64, date: &str) -> SourceResult<i64> {
        self.daily_note_in(VaultLocation::Entry(from), date)
    }

    pub fn daily_note_for_vault(&self, root: &std::path::Path, date: &str) -> SourceResult<i64> {
        let root = root.canonicalize()?;
        if !root.is_dir() {
            return Err("Expected a Markdown vault directory".into());
        }
        let root = root.to_str().ok_or("Invalid UTF-8 in vault directory")?;
        self.daily_note_in(VaultLocation::Root(root), date)
    }

    fn daily_note_in(&self, location: VaultLocation<'_>, date: &str) -> SourceResult<i64> {
        let [year, month, day]: [&str; 3] = date
            .split('-')
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| "Expected a date in YYYY-MM-DD form")?;
        let year_number: u32 = year.parse()?;
        let month_number: usize = month.parse()?;
        let day_number: u32 = day.parse()?;
        let leap = year_number.is_multiple_of(4)
            && (!year_number.is_multiple_of(100) || year_number.is_multiple_of(400));
        let lengths = [
            31,
            if leap { 29 } else { 28 },
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ];
        if format!("{year_number:04}-{month_number:02}-{day_number:02}") != date
            || year_number == 0
            || year_number > 9999
            || !(1..=12).contains(&month_number)
            || !(1..=lengths[month_number - 1]).contains(&day_number)
        {
            return Err("Invalid local calendar date".into());
        }
        let heading = format!("# {date}\n\n");
        self.ensure_vault_note(location, date, Some(heading.as_bytes()))
    }

    fn ensure_vault_note(
        &self,
        location: VaultLocation<'_>,
        target: &str,
        daily: Option<&[u8]>,
    ) -> SourceResult<i64> {
        use rusqlite::OptionalExtension;
        use std::{io::Write, path::Path, time::UNIX_EPOCH};
        let target = target.trim();
        if target.is_empty()
            || target.contains(['\\', '[', ']', '#', '|'])
            || target.chars().any(char::is_control)
            || target
                .split('/')
                .any(|part| part.is_empty() || part.starts_with('.'))
        {
            return Err("Expected a vault-relative Markdown note name".into());
        }
        let relative = format!("{target}.md");
        let mut writer = self.writer.lock().unwrap();
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let root_key: String = match location {
            VaultLocation::Root(root) => root.to_owned(),
            VaultLocation::Entry(from) => tx.query_row(
                "SELECT v.root FROM vault_notes v JOIN entries e ON e.id = v.entry_id
                 WHERE v.entry_id = ?1 AND e.tombstoned = 0",
                [from],
                |row| row.get(0),
            )?,
        };
        if daily.is_some() {
            let known = tx.query_row(
                "SELECT e.id, e.tombstoned FROM vault_notes v JOIN entries e ON e.id = v.entry_id
                 WHERE v.root = ?1 AND v.relative_path = ?2",
                params![root_key, relative],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, bool>(1)?)),
            ).optional()?;
            match known {
                Some((id, false)) => return Ok(id),
                Some((_, true)) => return Err("The daily note is deleted in the record".into()),
                None => {}
            }
        }
        let root = Path::new(&root_key);
        let file = root.join(&relative);
        let parent = file.parent().ok_or("Missing parent folder")?;
        if !parent.starts_with(root) || parent.canonicalize()? != parent {
            return Err("Target folder must be inside the vault and use its real path".into());
        }
        let now = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)?
            .as_secs() as i64;
        let existing;
        let import_existing = daily.is_some() && file.try_exists()?;
        let content = if import_existing {
            if file.canonicalize()? != file || !file.is_file() {
                return Err("Daily note must be a regular file inside the vault".into());
            }
            existing = std::fs::read(&file)?;
            existing.as_slice()
        } else {
            daily.unwrap_or_default()
        };
        let id = insert_vault_note(&tx, &root_key, &relative, now, content)?;
        if !import_existing {
            let mut created = tempfile::NamedTempFile::new_in(parent)?;
            created.write_all(content)?;
            created.as_file().sync_all()?;
            created.persist_noclobber(file)?;
        }
        update_wiki_links(&tx, &root_key)?;
        tx.commit()?;
        Ok(id)
    }
}

#[cfg(target_os = "linux")]
pub fn watch_vault(
    record: &Record,
    root: &std::path::Path,
    mut report: impl FnMut(VaultImport),
) -> crate::source::SourceResult<()> {
    use notify::{EventKind, RecursiveMode, Watcher};
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::{Duration, Instant};

    let root = root.canonicalize()?;
    let (send, receive) = mpsc::channel::<notify::Result<notify::Event>>();
    let mut watcher = notify::recommended_watcher(move |event| {
        let _ = send.send(event);
    })?;
    watcher.watch(&root, RecursiveMode::Recursive)?;
    report(record.import_vault(&root)?);

    loop {
        let event = receive.recv()??;
        if !vault_event(&event.kind) && !event.need_rescan() {
            continue;
        }
        let mut events = vec![event];
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(2) {
            match receive.recv_timeout(Duration::from_millis(200)) {
                Ok(event) => events.push(event?),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("Vault watcher disconnected".into());
                }
            }
        }
        let renamed = reconcile_vault_renames(record, &root, &events)?;
        let mut counts = record.import_vault(&root)?;
        counts.renamed = renamed;
        if counts.created + counts.revised + renamed + counts.deleted > 0 {
            report(counts);
        }
    }

    fn vault_event(kind: &EventKind) -> bool {
        matches!(
            kind,
            EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
        )
    }
}

impl Record {
    pub fn wiki_targets(&self, id: i64, prefix: &str) -> Result<Vec<String>> {
        self.read(|db| {
            let mut statement = db.prepare_cached(
                "WITH candidates AS (
                    SELECT substr(v.relative_path, 1, length(v.relative_path) - 3) AS target
                    FROM vault_notes v JOIN entries e ON e.id = v.entry_id
                    WHERE v.root = (SELECT root FROM vault_notes WHERE entry_id = ?1)
                      AND e.tombstoned = 0 AND e.id <> ?1
                 )
                 SELECT target FROM candidates
                 WHERE instr(lower(target), lower(?2)) > 0 OR ?2 = ''
                 ORDER BY CASE WHEN instr(lower(target), lower(?2)) = 1 THEN 0 ELSE 1 END,
                          target COLLATE NOCASE, target
                 LIMIT 12",
            )?;
            statement
                .query_map(params![id, prefix], |row| row.get(0))?
                .collect()
        })
    }
}

#[cfg(target_os = "linux")]
fn reconcile_vault_renames(
    record: &Record,
    root: &std::path::Path,
    events: &[notify::Event],
) -> SourceResult<u64> {
    use notify::{
        EventKind,
        event::{ModifyKind, RenameMode},
    };
    use std::path::Path;

    fn relative<'a>(root: &Path, path: &'a Path) -> Option<&'a str> {
        let path = path.strip_prefix(root).ok()?;
        if !path.extension()?.eq_ignore_ascii_case("md")
            || path
                .components()
                .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
        {
            return None;
        }
        path.to_str()
    }

    let root_key = root.to_str().ok_or("Vault path must be UTF-8")?;
    let mut writer = record.writer.lock().unwrap();
    let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut renamed = 0;
    for event in events {
        let [source, target] = event.paths.as_slice() else {
            continue;
        };
        if !matches!(
            event.kind,
            EventKind::Modify(ModifyKind::Name(RenameMode::Both))
        ) || source.try_exists()?
            || !target.is_file()
            || target.canonicalize()? != *target
        {
            continue;
        }
        let (Some(old), Some(new)) = (relative(root, source), relative(root, target)) else {
            continue;
        };
        let destination_exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM vault_notes WHERE root = ?1 AND relative_path = ?2)",
            params![root_key, new],
            |row| row.get(0),
        )?;
        if destination_exists {
            continue;
        }
        renamed += tx.execute(
            "UPDATE vault_notes SET relative_path = ?3 WHERE root = ?1 AND relative_path = ?2",
            params![root_key, old, new],
        )? as u64;
    }
    tx.commit()?;
    Ok(renamed)
}

fn update_wiki_links(tx: &rusqlite::Transaction<'_>, root: &str) -> Result<()> {
    use std::collections::{HashMap, HashSet};
    let mut statement = tx.prepare_cached(
        "SELECT e.id, substr(v.relative_path, 1, length(v.relative_path) - 3),
                coalesce((SELECT content FROM entry_versions WHERE entry_id = e.id ORDER BY id DESC LIMIT 1), e.content)
         FROM vault_notes v JOIN entries e ON e.id = v.entry_id
         WHERE v.root = ?1 AND e.tombstoned = 0",
    )?;
    let rows = statement
        .query_map([root], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Vec<u8>>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>>>()?;
    let mut exact = HashMap::new();
    let mut by_name = HashMap::new();
    for (id, path, _) in &rows {
        exact.insert(path.as_str(), *id);
        let name = path.rsplit('/').next().unwrap_or(path);
        by_name
            .entry(name)
            .and_modify(|id| *id = None)
            .or_insert(Some(*id));
    }
    tx.execute(
        "DELETE FROM links WHERE kind = 'derived' AND source = 'vault-wikilink'
         AND from_entry IN (SELECT entry_id FROM vault_notes WHERE root = ?1)",
        [root],
    )?;
    let mut insert = tx.prepare_cached(
        "INSERT INTO links(from_entry, to_entry, kind, score, source)
         VALUES (?1, ?2, 'derived', 1, 'vault-wikilink')",
    )?;
    for (id, _, content) in &rows {
        let Ok(content) = std::str::from_utf8(content) else {
            continue;
        };
        let mut linked = HashSet::new();
        let mut fence = None;
        for line in content.lines() {
            let trimmed = line.trim_start();
            let marker = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'));
            if let Some(marker) =
                marker.filter(|marker| trimmed.starts_with(&marker.to_string().repeat(3)))
            {
                if fence == Some(marker) {
                    fence = None;
                } else if fence.is_none() {
                    fence = Some(marker);
                }
                continue;
            }
            if fence.is_some() {
                continue;
            }
            // Skip inline code spans before looking for explicit bracket links.
            for prose in line.split('`').step_by(2) {
                let mut rest = prose;
                while let Some((before, tail)) = rest.split_once("[[") {
                    let Some((target, after)) = tail.split_once("]]") else {
                        break;
                    };
                    rest = after;
                    if before.ends_with('\\') || target.contains(['[', ']']) {
                        continue;
                    }
                    let target = target.split(['|', '#']).next().unwrap_or("").trim();
                    let target = target.strip_suffix(".md").unwrap_or(target);
                    let destination = exact
                        .get(target)
                        .copied()
                        .or_else(|| by_name.get(target).copied().flatten());
                    if let Some(destination) = destination.filter(|destination| destination != id) {
                        if linked.insert(destination) {
                            insert.execute(params![id, destination])?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}
