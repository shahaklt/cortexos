use super::{Attribution, Entry, Record, Tier};
use rusqlite::Connection;
use std::{
    env, fs,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const CHILD_PATH: &str = "CORPUSBRAIN_IMPORT_RECOVERY_FIXTURE";

fn entry(content: &str, tier: Tier) -> Entry<'_> {
    Entry {
        source: "recovery-fixture",
        source_ref: content,
        kind: "note",
        default_tier: tier,
        attribution: Attribution::default(),
        occurred_at: 1,
        content,
    }
}

fn fixture_rows() -> Vec<String> {
    let payload = "generated payload ".repeat(120);
    (0..512)
        .map(|i| format!("interrupted {i} {payload}"))
        .collect()
}

fn batch(rows: &[String]) -> Vec<Entry<'_>> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let tier = if index % 2 == 0 {
                Tier::Authored
            } else {
                Tier::Activity
            };
            entry(row, tier)
        })
        .collect()
}

#[test]
fn kill_during_import_preserves_committed_rows_and_fts() {
    if let Some(directory) = env::var_os(CHILD_PATH) {
        let directory = std::path::PathBuf::from(directory);
        let record = Record::open(&directory.join("record.db")).unwrap();
        let marker = directory.join("commit-started");
        {
            let writer = record.writer.lock().unwrap();
            writer.execute_batch("PRAGMA cache_size = -64;").unwrap();
            writer.commit_hook(Some(move || -> bool {
                if fs::write(&marker, []).is_err() {
                    return true;
                }
                // Keep the transaction in progress until the parent sends SIGKILL.
                loop {
                    thread::park();
                }
            }));
        }
        record.import(&batch(&fixture_rows())).unwrap();
        panic!("fixture import returned before the parent terminated it");
    }

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("record.db");
    let record = Record::open(&path).unwrap();
    let original = record
        .import(&[entry("committed original", Tier::Authored)])
        .unwrap();
    drop(record);

    let mut child = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "import_recovery::kill_during_import_preserves_committed_rows_and_fts",
        ])
        .env(CHILD_PATH, directory.path())
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let marker = directory.path().join("commit-started");
    let deadline = Instant::now() + Duration::from_secs(30);
    let reached_commit = loop {
        if marker.exists() {
            break true;
        }
        if child.try_wait().unwrap().is_some() || Instant::now() >= deadline {
            break false;
        }
        thread::sleep(Duration::from_millis(10));
    };
    let spilled_to_wal = fs::metadata(directory.path().join("record.db-wal"))
        .is_ok_and(|metadata| metadata.len() > 64 * 1024);
    let killed = child.kill();
    let status = child.wait().unwrap();
    assert!(
        reached_commit,
        "child did not reach the SQLite commit hook: {status}"
    );
    killed.unwrap();
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(status.signal(), Some(9));
    assert!(spilled_to_wal, "transaction pages never reached the WAL");

    let connection = Connection::open(&path).unwrap();
    let integrity: String = connection
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    let count: i64 = connection
        .query_row("SELECT count(*) FROM entries", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 1);

    let record = Record::open(&path).unwrap();
    assert_eq!(record.search("original", 10).unwrap(), original);
    assert!(record.search("interrupted", 1024).unwrap().is_empty());
    let rows = fixture_rows();
    let entries = batch(&rows);
    let imported = record.import(&entries).unwrap();
    assert_eq!(imported.len(), rows.len());
    assert_eq!(record.import(&entries).unwrap(), imported);
    assert_eq!(
        record.search("interrupted", 1024).unwrap().len(),
        rows.len()
    );
}
