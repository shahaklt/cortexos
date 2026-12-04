use corpusbrain::{Attribution, Entry, Moment, Record, Tier};
use rusqlite::Connection;
use std::{path::PathBuf, time::SystemTime};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("corpusbrain-test-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> PathBuf {
        self.0.join("record.db")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn entry(content: &str, default_tier: Tier, occurred_at: i64) -> Entry<'_> {
    Entry {
        source: "test",
        source_ref: "fixture",
        kind: "note",
        default_tier,
        attribution: Attribution::default(),
        occurred_at,
        content,
    }
}

#[test]
fn imports_dedupe_search_and_roll_back() {
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let originals: Vec<_> = (0..10_000).map(|i| format!("fixture {i}")).collect();
    let entries: Vec<_> = originals
        .iter()
        .enumerate()
        .map(|(i, original)| {
            let tier = if i % 2 == 0 {
                Tier::Authored
            } else {
                Tier::Activity
            };
            entry(original, tier, i as i64)
        })
        .collect();
    let started = std::time::Instant::now();
    let ids = record.import(&entries).unwrap();
    assert_eq!(record.import(&entries).unwrap(), ids);
    assert!(started.elapsed() < std::time::Duration::from_secs(120));
    assert_eq!(record.search("fixture", 20_000).unwrap().len(), 10_000);
    assert!(
        record
            .import(&[
                entry("rollback", Tier::Authored, 3),
                entry("raw", Tier::Ambient, 3)
            ])
            .is_err()
    );
    assert!(record.search("rollback", 10).unwrap().is_empty());
    let connection = Connection::open(fixture.path()).unwrap();
    assert_eq!(
        connection
            .query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
}

#[test]
fn version_and_tombstone_update_search_without_mutating_original() {
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let id = record
        .import(&[entry("original\r\ntext", Tier::Authored, 1)])
        .unwrap()[0];
    let connection = Connection::open(fixture.path()).unwrap();
    assert!(
        connection
            .execute("UPDATE entries SET content = X'00' WHERE id = ?1", [id])
            .is_err()
    );
    connection.execute("INSERT INTO entry_versions(entry_id, content, editor) VALUES (?1, X'656469746564', 'user')", [id]).unwrap();
    assert_eq!(record.search("edited", 10).unwrap(), [id]);
    assert!(record.search("original", 10).unwrap().is_empty());
    connection
        .execute("UPDATE entries SET tombstoned = 1 WHERE id = ?1", [id])
        .unwrap();
    assert!(record.search("edited", 10).unwrap().is_empty());
    assert_eq!(
        connection
            .query_row("SELECT content FROM entries WHERE id = ?1", [id], |row| row
                .get::<_, Vec<u8>>(0))
            .unwrap(),
        b"original\r\ntext"
    );
}

#[test]
fn moments_coalesce_and_attribution_prefers_cwd() {
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let connection = Connection::open(fixture.path()).unwrap();
    connection
        .execute_batch(
            r#"
        INSERT INTO projects(id, name, root_paths, domains, status)
        VALUES (1, 'repo', '["/repo"]', '[]', 'active'),
               (2, 'web', '[]', '["example.org"]', 'active');
    "#,
        )
        .unwrap();
    let mut moment = Moment {
        start: 300,
        dominant_app: "editor",
        dominant_title: "test",
        titles: &["test"],
        clipboard_digest: None,
        screenshot_ids: &[],
        keystrokes: 3,
        idle_seconds: 60,
        attribution: Attribution {
            cwd: Some(std::path::Path::new("/repo/notes")),
            domain: Some("example.org"),
            ..Attribution::default()
        },
    };
    let id = record.write_moment(&moment).unwrap();
    moment.keystrokes += 1;
    assert_eq!(record.write_moment(&moment).unwrap(), id);
    let row = connection
        .query_row(
            "SELECT count(*), max(project_id), max(keystrokes) FROM moments",
            [],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(row, (1, 1, 4));
}

#[cfg(target_os = "linux")]
#[test]
fn atuin_backfill_persists_command_metadata_and_respects_pause() {
    use corpusbrain::linux_capture::{HistoryFormat, ShellHistory};
    use corpusbrain::source::Source;

    let fixture = Fixture::new();
    let history_path = fixture.0.join("history.db");
    let history = Connection::open(&history_path).unwrap();
    history
        .execute_batch(
            "CREATE TABLE history (
            id TEXT PRIMARY KEY, command TEXT, timestamp INTEGER, duration INTEGER,
            exit INTEGER, cwd TEXT, deleted_at INTEGER
        );
        INSERT INTO history VALUES
            ('a', 'cargo test', 1700000000000000000, 4000000, 101, '/demo', NULL),
            ('b', 'deleted command', 1700000001000000000, 0, 0, '/demo', 1);",
        )
        .unwrap();
    let record = Record::open(&fixture.path()).unwrap();
    let mut source = ShellHistory::new(history_path, HistoryFormat::Atuin);
    assert!(source.backfill(&record).is_err());
    source.enable().unwrap();
    assert_eq!(source.backfill(&record).unwrap(), 1);
    assert_eq!(source.backfill(&record).unwrap(), 0);
    assert_eq!(source.health().captured, 1);
    source.pause().unwrap();
    assert!(!source.health().enabled);
    assert!(source.backfill(&record).is_err());

    let connection = Connection::open(fixture.path()).unwrap();
    let event = connection
        .query_row(
            "SELECT kind, occurred_at, exit_code, duration_ns, cwd
         FROM entries JOIN shell_commands ON entry_id = id",
            [],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i32>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        event,
        ("test".into(), 1_700_000_000, 101, 4_000_000, "/demo".into())
    );
    assert!(record.search("deleted", 10).unwrap().is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn file_watcher_coalesces_edits_and_ignores_excluded_files() {
    use corpusbrain::{file_capture::FileSource, source::Source};
    use std::time::{Duration, Instant};

    let fixture = Fixture::new();
    let root = fixture.0.join("watched");
    std::fs::create_dir(&root).unwrap();
    let record = Record::open(&fixture.path()).unwrap();
    let mut source = FileSource::new(root.clone());
    source.enable().unwrap();
    std::fs::write(root.join("note.md"), "initial fixture").unwrap();
    std::fs::write(root.join("note.md"), "updated fixture").unwrap();
    std::fs::write(root.join(".env"), "excluded fixture").unwrap();

    let deadline = Instant::now() + Duration::from_secs(8);
    while source.health().captured == 0 && Instant::now() < deadline {
        source.live(&record).unwrap();
    }
    assert_eq!(source.health().captured, 1);
    assert_eq!(record.search("updated", 10).unwrap().len(), 1);
    assert!(record.search("excluded", 10).unwrap().is_empty());
    source.pause().unwrap();
    assert!(source.live(&record).is_err());
}
