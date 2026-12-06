use cortexos::{Attribution, Entry, Moment, Record, Tier};
use rusqlite::Connection;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);
        let sequence = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "cortexos-test-{}-{nonce}-{sequence}",
            std::process::id()
        ));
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
    // Project roots must be absolute for the platform; "/repo" is not absolute on Windows.
    let root = if cfg!(windows) { "C:\\repo" } else { "/repo" };
    let cwd = std::path::Path::new(root).join("notes");
    connection
        .execute(
            "INSERT INTO projects(id, name, root_paths, domains, status)
             VALUES (1, 'repo', json_array(?1), '[]', 'active'),
                    (2, 'web', '[]', json_array('example.org'), 'active')",
            [root],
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
        apps: &[("editor", 200), ("browser", 40)],
        attribution: Attribution {
            cwd: Some(&cwd),
            domain: Some("example.org"),
            ..Attribution::default()
        },
    };
    let id = record.write_moment(&moment).unwrap();
    moment.keystrokes += 1;
    assert_eq!(record.write_moment(&moment).unwrap(), id);
    // Writing the moment again replaces its per-app split instead of doubling it.
    let usage = record.app_usage(0, 600, 10).unwrap();
    let usage: Vec<_> = usage.iter().map(|app| (app.app.as_str(), app.seconds, app.moments)).collect();
    assert_eq!(usage, [("editor", 200, 1), ("browser", 40, 1)]);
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
    use cortexos::linux_capture::{HistoryFormat, ShellHistory};
    use cortexos::source::Source;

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
    use cortexos::{file_capture::FileSource, source::Source};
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

#[cfg(target_os = "linux")]
#[test]
fn browser_snapshot_reads_wal_and_links_only_recorded_referrals() {
    use cortexos::{
        browser_capture::{BrowserFormat, BrowserSource},
        source::Source,
    };

    let fixture = Fixture::new();
    let history_path = fixture.0.join("places.sqlite");
    let history = Connection::open(&history_path).unwrap();
    history.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA wal_autocheckpoint=0;
         CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT, title TEXT);
         CREATE TABLE moz_historyvisits (id INTEGER PRIMARY KEY, from_visit INTEGER, visit_date INTEGER, place_id INTEGER);
         INSERT INTO moz_places VALUES
            (1, 'https://www.google.com/search?q=tidal+instrument', 'Search'),
            (2, 'https://example.org/result', 'Result'),
            (3, 'https://example.org/unrelated', 'Unrelated'),
            (4, 'file:///private.txt', 'Local');
         INSERT INTO moz_historyvisits VALUES
            (1, 0, 1700000000000000, 1), (2, 1, 1700000001000000, 2),
            (3, 0, 1700000002000000, 3), (4, 0, 1700000003000000, 4);",
    ).unwrap();
    let record = Record::open(&fixture.path()).unwrap();
    let db = Connection::open(fixture.path()).unwrap();
    db.execute(
        "INSERT INTO projects (name, status) VALUES ('Harbour', 'active')",
        [],
    )
    .unwrap();
    use cortexos::browser_capture::project_domains;
    let domains = ["Example.ORG.".into(), "example.org".into()];
    assert_eq!(
        project_domains(&record, "Harbour", Some(&domains)).unwrap(),
        ["example.org"]
    );
    assert!(project_domains(&record, "Harbour", Some(&["https://example.org/".into()])).is_err());
    assert_eq!(
        project_domains(&record, "Harbour", None).unwrap(),
        ["example.org"]
    );
    let mut source = BrowserSource::new(history_path, BrowserFormat::Firefox);
    source.enable().unwrap();
    assert_eq!(source.backfill(&record).unwrap(), 3);
    assert_eq!(source.backfill(&record).unwrap(), 0);
    assert_eq!(record.search("\"tidal instrument\"", 10).unwrap(), [1]);
    let link = db
        .query_row("SELECT from_entry, to_entry FROM links", [], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        })
        .unwrap();
    assert_eq!(link, (1, 2));
    let project: i64 = db
        .query_row("SELECT project_id FROM entries WHERE id = 2", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(project, 1);
    source.pause().unwrap();
    assert!(source.backfill(&record).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn chromium_uses_native_visit_identity_and_converts_epoch() {
    use cortexos::{
        browser_capture::{BrowserFormat, BrowserSource},
        source::Source,
    };
    let fixture = Fixture::new();
    let history_path = fixture.0.join("History");
    let history = Connection::open(&history_path).unwrap();
    history.execute_batch(
        "CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT, title TEXT);
         CREATE TABLE visits (id INTEGER PRIMARY KEY, from_visit INTEGER, visit_time INTEGER, url INTEGER);
         INSERT INTO urls VALUES (1, 'https://kagi.com/search?q=violin', 'Search');
         INSERT INTO visits VALUES (1, 0, 13344473600000000, 1), (2, 0, 13344473601000000, 1);",
    ).unwrap();
    let record = Record::open(&fixture.path()).unwrap();
    let mut source = BrowserSource::new(history_path, BrowserFormat::Chromium);
    source.enable().unwrap();
    assert_eq!(source.backfill(&record).unwrap(), 2);
    assert_eq!(record.search("violin", 10).unwrap().len(), 2);
    let db = Connection::open(fixture.path()).unwrap();
    let time: i64 = db
        .query_row("SELECT min(occurred_at) FROM entries", [], |row| row.get(0))
        .unwrap();
    assert_eq!(time, 1_700_000_000);
}

#[cfg(target_os = "linux")]
#[test]
fn native_browser_capture_skips_private_visits() {
    use cortexos::browser_capture::native_host;
    use serde_json::json;
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let messages = [
        json!({"id":"synthetic-one","url":"https://example.org/visible","title":"Fixture visit",
               "startedAt":1700000000000_i64,"dwellMs":812,"private":false}),
        json!({"id":"synthetic-two","url":"https://example.org/secret","title":"Secret visit",
               "startedAt":1700000000000_i64,"dwellMs":812,"private":true}),
    ];
    let mut input = Vec::new();
    for message in messages {
        let bytes = serde_json::to_vec(&message).unwrap();
        input.extend_from_slice(&(bytes.len() as u32).to_ne_bytes());
        input.extend_from_slice(&bytes);
    }
    let mut output = Vec::new();
    native_host(&record, input.as_slice(), &mut output).unwrap();
    let length = u32::from_ne_bytes(output[..4].try_into().unwrap()) as usize;
    let response: serde_json::Value = serde_json::from_slice(&output[4..4 + length]).unwrap();
    assert_eq!(response, json!({"ok":true,"entryId":1}));
    let response: serde_json::Value = serde_json::from_slice(&output[8 + length..]).unwrap();
    assert_eq!(response, json!({"ok":true,"entryId":null}));
    assert!(record.search("secret", 10).unwrap().is_empty());
    assert_eq!(record.search("812", 10).unwrap(), [1]);
}

#[test]
fn ambient_aggregation_crosses_boundaries_and_drives_the_ribbon() {
    use cortexos::ambient::AmbientMoments;

    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let mut pending = AmbientMoments::default();
    pending.focus(3500, 3620, "editor", "Harbour notes", false);
    pending.focus(3620, 3720, "terminal", "Tide logger tests", true);
    pending.clipboard(3625, [7; 32]);
    {
        let db = Connection::open(fixture.path()).unwrap();
        db.execute(
            "INSERT INTO moments (start, end, dominant_app, dominant_title, titles_json, screenshot_ids, keystrokes, idle_seconds)
             VALUES (3600, 3900, '', '', '[]', '[5]', 0, 0)",
            [],
        ).unwrap();
    }
    pending.screenshot(3630, 9);
    pending.screenshot(3631, 9);
    pending.keystrokes(3650, 17);
    assert_eq!(pending.flush_before(&record, 3600).unwrap(), 1);
    let first = record.day_ribbon(0, 7200).unwrap();
    assert_eq!((first[0].ambient, first[1].ambient), (1, 1));
    assert_eq!(pending.flush_before(&record, 3900).unwrap(), 1);
    assert_eq!(pending.flush_before(&record, 3900).unwrap(), 0);

    let db = Connection::open(fixture.path()).unwrap();
    let moment = db
        .query_row(
            "SELECT dominant_app, dominant_title, titles_json, clipboard_digest,
                screenshot_ids, keystrokes, idle_seconds
         FROM moments WHERE start = 3600",
            [],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, u32>(5)?,
                    row.get::<_, u16>(6)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        moment,
        (
            "terminal".into(),
            "Tide logger tests".into(),
            r#"["Tide logger tests","Harbour notes"]"#.into(),
            vec![7; 32],
            "[5,9]".into(),
            17,
            100
        )
    );
    // Idle time counts for no app: the terminal was idle, the editor was used in both moments.
    let usage = record.app_usage(3300, 3900, 10).unwrap();
    let usage: Vec<_> = usage.iter().map(|app| (app.app.as_str(), app.seconds, app.moments)).collect();
    assert_eq!(usage, [("editor", 120, 2)]);
    record
        .import(&[
            entry("authored fixture", Tier::Authored, 3605),
            entry("activity fixture", Tier::Activity, 3606),
        ])
        .unwrap();
    let card = record.moment_at(3650).unwrap().unwrap();
    assert_eq!(card.start, 3600);
    assert_eq!(card.end, 3900);
    assert_eq!(card.screenshot_ids, [5, 9]);
    assert!(card.had_clipboard_change);
    assert!(record.moment_at(3900).unwrap().is_none());
    let reread = record.day_ribbon(0, 7200).unwrap();
    assert_eq!(reread[1].screenshots, 2);
    assert_eq!(
        (reread[1].authored, reread[1].activity, reread[1].ambient),
        (1, 1, 1)
    );
    assert_eq!(record.day_ribbon(0, 23 * 3600).unwrap().len(), 23);
    assert_eq!(record.day_ribbon(0, 25 * 3600).unwrap().len(), 25);
    assert!(record.day_ribbon(7200, 0).is_err());
}

#[test]
fn spine_rungs_group_activity_and_include_screenshot_only_minutes() {
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let ids = record
        .import(&[
            entry("first activity", Tier::Activity, 3662),
            entry("second activity", Tier::Activity, 3719),
            entry("authored note", Tier::Authored, 3665),
            entry("deleted command", Tier::Activity, 3840),
        ])
        .unwrap();
    let db = Connection::open(fixture.path()).unwrap();
    db.execute(
        "INSERT INTO shell_commands(entry_id, exit_code) VALUES (?1, 42)",
        [ids[0]],
    )
    .unwrap();
    db.execute("UPDATE entries SET tombstoned = 1 WHERE id = ?1", [ids[3]])
        .unwrap();
    db.execute(
        "INSERT INTO screenshots(occurred_at, mime, image, ocr_text)
                VALUES (3665, 'image/png', X'00', ''), (3740, 'image/png', X'00', '')",
        [],
    )
    .unwrap();
    let rungs = record.spine_rungs(3600, 7200).unwrap();
    assert_eq!(rungs.len(), 2);
    assert_eq!(
        (
            rungs[0].start,
            rungs[0].events,
            rungs[0].failed,
            rungs[0].screenshot
        ),
        (3660, 2, true, true)
    );
    assert_eq!(
        (
            rungs[1].start,
            rungs[1].events,
            rungs[1].failed,
            rungs[1].screenshot
        ),
        (3720, 0, false, true)
    );
}

#[test]
fn promotion_keeps_old_activity_out_of_retention_preview() {
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let ids = record
        .import(&[
            entry("pin this fixture", Tier::Activity, 100),
            entry("expire this fixture", Tier::Activity, 100),
            entry("authored fixture", Tier::Authored, 100),
        ])
        .unwrap();
    let now = 731 * 86_400;
    assert_eq!(record.retention_preview(now, 730, 90).unwrap().activity, 2);
    assert!(record.promote_entry(ids[0]).unwrap());
    assert!(!record.promote_entry(ids[0]).unwrap());
    assert_eq!(record.retention_preview(now, 730, 90).unwrap().activity, 1);
    assert_eq!(record.search("pin", 10).unwrap(), [ids[0]]);
}

#[test]
fn daily_maintenance_commits_digest_expiry_and_report_together() {
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let today = 731 * 86_400;
    let yesterday = today - 86_400;
    record
        .import(&[
            entry("recent evidence fixture", Tier::Activity, yesterday + 1),
            entry("obsolete fixture", Tier::Activity, 1),
        ])
        .unwrap();
    let db = Connection::open(fixture.path()).unwrap();
    db.execute_batch(
        "INSERT INTO moments(start, end, dominant_app, dominant_title, titles_json, screenshot_ids, keystrokes, idle_seconds)
         VALUES (0, 300, 'fixture', 'fixture', '[]', '[]', 0, 0);
         CREATE TRIGGER fail_maintenance BEFORE INSERT ON maintenance_runs
         BEGIN SELECT RAISE(ABORT, 'fixture failure'); END;",
    )
    .unwrap();
    assert!(record.daily_maintenance(yesterday, today, today).is_err());
    assert_eq!(record.search("obsolete", 10).unwrap().len(), 1);
    assert!(record.moment_at(100).unwrap().is_some());
    assert!(record.search("digest", 10).unwrap().is_empty());
    db.execute_batch("DROP TRIGGER fail_maintenance").unwrap();

    let report = record.daily_maintenance(yesterday, today, today).unwrap();
    assert_eq!(report.digest_ids.len(), 1);
    assert_eq!(report.expired.activity, 1);
    assert_eq!(report.expired.moments, 1);
    assert!(record.search("obsolete", 10).unwrap().is_empty());
    assert!(record.moment_at(100).unwrap().is_none());
    drop(record);
    let reopened = Record::open(&fixture.path()).unwrap();
    let repeated = reopened.daily_maintenance(yesterday, today, today + 60).unwrap();
    assert_eq!(repeated.digest_ids, report.digest_ids);
    assert_eq!(repeated.expired, report.expired);
}

#[test]
fn expiry_preserves_promoted_content_and_matches_preview() {
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let ids = record
        .import(&[
            entry("preserved fixture", Tier::Activity, 100),
            entry("expired fixture", Tier::Activity, 100),
        ])
        .unwrap();
    assert!(record.promote_entry(ids[0]).unwrap());
    let db = Connection::open(fixture.path()).unwrap();
    db.execute("INSERT INTO entry_versions(entry_id, content, editor) VALUES (?1, X'65787069726564', 'fixture')", [ids[1]]).unwrap();
    db.execute("INSERT INTO links(from_entry, to_entry, kind, score, source) VALUES (?1, ?2, 'user', 1, 'fixture')", [ids[0], ids[1]]).unwrap();
    db.execute_batch(
        "INSERT INTO screenshots(id, occurred_at, mime, image, ocr_text) VALUES (1, 100, 'image/png', X'00', '');
         INSERT INTO moments(start, end, dominant_app, dominant_title, titles_json, screenshot_ids, keystrokes, idle_seconds)
         VALUES (0, 300, 'fixture', 'fixture', '[]', '[1]', 0, 0);",
    ).unwrap();

    let now = 731 * 86_400;
    let preview = record.retention_preview(now, 730, 90).unwrap();
    assert_eq!(
        (preview.activity, preview.moments, preview.screenshots),
        (1, 1, 1)
    );
    assert_eq!(record.expire(now, 730, 90).unwrap(), preview);
    assert_eq!(record.expire(now, 730, 90).unwrap().activity, 0);
    assert_eq!(record.search("preserved", 10).unwrap(), [ids[0]]);
    assert!(record.search("expired", 10).unwrap().is_empty());
    assert!(record.moment_at(100).unwrap().is_none());
    assert_eq!(
        db.query_row("SELECT count(*) FROM links", [], |row| row.get::<_, u64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn promoted_moment_is_idempotent_and_preserves_its_screenshot() {
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let db = Connection::open(fixture.path()).unwrap();
    db.execute_batch(
        "INSERT INTO screenshots(id, occurred_at, mime, image, ocr_text) VALUES (1, 100, 'image/png', X'00', '');
         INSERT INTO moments(start, end, dominant_app, dominant_title, titles_json, screenshot_ids, keystrokes, idle_seconds)
         VALUES (0, 300, 'editor', 'harbour notebook', '[]', '[1]', 0, 0);",
    ).unwrap();
    let id = record.promote_moment(100).unwrap().unwrap();
    assert_eq!(record.promote_moment(299).unwrap(), Some(id));
    assert_eq!(
        record.moment_at(299).unwrap().unwrap().promoted_entry_id,
        Some(id)
    );
    assert_eq!(record.promote_moment(300).unwrap(), None);
    let preview = record.retention_preview(731 * 86400, 730, 90).unwrap();
    assert_eq!((preview.moments, preview.screenshots), (1, 0));
    assert_eq!(record.expire(731 * 86400, 730, 90).unwrap(), preview);
    assert_eq!(record.promote_moment(100).unwrap(), Some(id));
    assert_eq!(record.search("harbour", 10).unwrap(), [id]);
    assert_eq!(
        db.query_row(
            "SELECT screenshot_id FROM entry_screenshots WHERE entry_id = ?1",
            [id],
            |row| row.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
}

#[test]
fn day_digest_keeps_evidence_and_is_stable_on_retry() {
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let events = record
        .import(&[
            entry("cargo test thesis", Tier::Activity, 100),
            entry("authored outlines", Tier::Authored, 100),
        ])
        .unwrap();
    let db = Connection::open(fixture.path()).unwrap();
    db.execute(
        "INSERT INTO shell_commands(entry_id, exit_code) VALUES (?1, 101)",
        [events[0]],
    )
    .unwrap();
    let ids = record.day_digests(0, 86400).unwrap();
    assert_eq!(ids.len(), 1);
    assert_eq!(record.day_digests(0, 86400).unwrap(), ids);
    assert_eq!(record.search("digest", 10).unwrap(), ids);
    record.expire(731 * 86400, 730, 90).unwrap();
    let (text, tier) = db
        .query_row(
            "SELECT cast(content AS TEXT), tier FROM entries WHERE id = ?1",
            [ids[0]],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )
        .unwrap();
    assert_eq!(tier, 1);
    assert!(text.contains(&format!(
        "[entry:{}] Failed (exit 101) · cargo test thesis",
        events[0]
    )));
    assert!(!text.contains("authored outlines"));
}

#[test]
fn global_pause_is_shared_across_record_connections() {
    let fixture = Fixture::new();
    let first = Record::open(&fixture.path()).unwrap();
    let second = Record::open(&fixture.path()).unwrap();
    first.set_capture_paused(true).unwrap();
    let command = Entry {
        source: "shell-live",
        ..entry("fixture command", Tier::Activity, 100)
    };
    assert!(second.capture_paused().unwrap());
    assert!(second.import(&[command]).unwrap().is_empty());
    assert_eq!(
        second
            .import(&[entry("authored", Tier::Authored, 100)])
            .unwrap()
            .len(),
        1
    );
    second.set_capture_paused(false).unwrap();
    assert!(!first.capture_paused().unwrap());
    let command = Entry {
        source: "shell-live",
        ..entry("fixture command", Tier::Activity, 100)
    };
    assert_eq!(first.import(&[command]).unwrap().len(), 1);
}

#[test]
fn panic_window_pauses_capture_and_rejects_replayed_commands() {
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let command = || Entry {
        source: "shell-live",
        ..entry("captured fixture", Tier::Activity, 950)
    };
    record
        .import(&[command(), entry("handwritten fixture", Tier::Authored, 950)])
        .unwrap();
    let report = record.discard_capture_window(1000, 1).unwrap();
    assert_eq!(report.activity, 1);
    assert!(record.capture_paused().unwrap());
    assert!(record.search("captured", 10).unwrap().is_empty());
    assert_eq!(record.search("handwritten", 10).unwrap().len(), 1);
    record.set_capture_paused(false).unwrap();
    assert!(record.import(&[command()]).unwrap().is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn live_domain_policy_excludes_and_strips_visit_details() {
    use cortexos::browser_capture::{native_host, set_domain_policy};
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    set_domain_policy(&record, "example.invalid", "exclude").unwrap();
    set_domain_policy(&record, "work.example.invalid", "metadata").unwrap();
    let mut input = Vec::new();
    for (index, url) in [
        "https://personal.example.invalid/privatefixture",
        "https://work.example.invalid/workfixture?query=hidden",
        "https://work.example.invalid/login",
        "https://mychart.com/medicalfixture",
    ]
    .into_iter()
    .enumerate()
    {
        let bytes = serde_json::to_vec(&serde_json::json!({
            "id": format!("fixture-{index}"), "url": url, "title": "fixturetitle",
            "startedAt": 1700000000000_i64, "dwellMs": 123, "private": false,
        }))
        .unwrap();
        input.extend_from_slice(&(bytes.len() as u32).to_ne_bytes());
        input.extend_from_slice(&bytes);
    }
    native_host(&record, input.as_slice(), Vec::new()).unwrap();
    let db = Connection::open(fixture.path()).unwrap();
    let content: String = db
        .query_row("SELECT cast(content AS TEXT) FROM entries", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(content, "work.example.invalid\nDwell: 123 ms");
    assert_eq!(record.search("dwell", 10).unwrap().len(), 1);
    assert!(record.search("fixturetitle", 10).unwrap().is_empty());
    assert!(
        record
            .search("privatefixture OR workfixture OR medicalfixture", 10)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn brain_points_emit_one_per_visible_authored_entry_with_current_size() {
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let ids = record
        .import(&[
            entry("Original note", Tier::Authored, 10),
            entry("Activity fixture", Tier::Activity, 11),
            entry("Hidden note", Tier::Authored, 12),
        ])
        .unwrap();
    let db = Connection::open(fixture.path()).unwrap();
    db.execute("UPDATE entries SET tombstoned = 1 WHERE id = ?1", [ids[2]])
        .unwrap();
    db.execute("INSERT INTO entry_versions (entry_id, content, editor) VALUES (?1, CAST('Edited fixture note' AS BLOB), 'test')", [ids[0]]).unwrap();
    db.execute("INSERT INTO links (from_entry, to_entry, kind, score, source) VALUES (?1, ?2, 'user', 1, 'test')", [ids[0], ids[1]]).unwrap();
    let points = record.brain_points().unwrap();
    assert_eq!(points.len(), 1);
    assert_eq!(
        (points[0].id, points[0].words, points[0].links),
        (ids[0], 3, 1)
    );
    assert_eq!(
        record.canvas_entry(ids[0]).unwrap().unwrap().content,
        "Edited fixture note"
    );
    assert!(record.canvas_entry(ids[2]).unwrap().is_none());
}

#[test]
fn note_edits_restore_exact_bytes_and_detect_stale_writes() {
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let id = record
        .import(&[entry("original\r\n", Tier::Authored, 1)])
        .unwrap()[0];
    let edited = b"revised\r\n\xff";
    let version = record.append_edit(id, 0, "user", edited).unwrap();
    assert!(record.append_edit(id, 0, "stale editor", b"stale").is_err());
    assert_eq!(record.search("revised", 10).unwrap(), [id]);
    let restored = record.restore_revision(id, version, "user", 0).unwrap();
    let history = record.note_history(id).unwrap();
    assert_eq!(
        history.iter().map(|row| row.version).collect::<Vec<_>>(),
        [restored, version, 0]
    );
    assert_eq!(history[0].content, b"original\r\n");
    assert_eq!(history[1].content, edited);
    assert_eq!(history[2].content, b"original\r\n");
    assert!(record.search("revised", 10).unwrap().is_empty());
}

#[test]
fn vault_import_keeps_file_identity_and_appends_external_revisions() {
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let note = fixture.0.join("Notebook.md");
    std::fs::write(&note, b"original\r\n").unwrap();
    let hidden = fixture.0.join(".private.md");
    std::fs::write(hidden, b"hidden").unwrap();
    assert_eq!(record.import_vault(&fixture.0).unwrap().created, 1);
    assert_eq!(record.import_vault(&fixture.0).unwrap().unchanged, 1);
    let id = record.search("original", 10).unwrap()[0];
    std::fs::write(&note, b"external\r\n\xff").unwrap();
    assert_eq!(record.import_vault(&fixture.0).unwrap().revised, 1);
    assert_eq!(record.search("external", 10).unwrap(), [id]);
    let history = record.note_history(id).unwrap();
    assert_eq!(history[0].content, b"external\r\n\xff");
    assert_eq!(history[1].content, b"original\r\n");
    assert!(record.search("hidden", 10).unwrap().is_empty());

    std::fs::remove_file(&note).unwrap();
    assert_eq!(record.import_vault(&fixture.0).unwrap().deleted, 1);
    assert_eq!(record.import_vault(&fixture.0).unwrap().deleted, 0);
    assert!(record.search("external", 10).unwrap().is_empty());
    let database = rusqlite::Connection::open(fixture.path()).unwrap();
    let retained: Vec<u8> = database
        .query_row(
            "SELECT content FROM entry_versions WHERE entry_id = ?1 ORDER BY id DESC LIMIT 1",
            [id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(retained, b"external\r\n\xff");

    std::fs::write(&note, b"replacement").unwrap();
    assert_eq!(record.import_vault(&fixture.0).unwrap().created, 1);
    assert_ne!(record.search("replacement", 10).unwrap()[0], id);
}

#[test]
fn vault_note_edits_write_back_and_refuse_external_conflicts() {
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    let file = fixture.0.join("Note.md");
    std::fs::write(&file, b"original\r\n").unwrap();
    record.import_vault(&fixture.0).unwrap();
    let id = record.search("original", 10).unwrap()[0];
    let revision = record.append_edit(id, 0, "fixture", b"edited\r\n").unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"edited\r\n");
    assert_eq!(record.import_vault(&fixture.0).unwrap().unchanged, 1);
    std::fs::write(&file, b"outside").unwrap();
    assert!(record.restore_revision(id, revision, "fixture", 0).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), b"outside");
    assert_eq!(record.note_history(id).unwrap()[0].version, revision);
    record.import_vault(&fixture.0).unwrap();
    let latest = record.note_history(id).unwrap()[0].version;
    record.restore_revision(id, latest, "fixture", 0).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"original\r\n");
}

#[test]
fn wiki_links_follow_existing_notes_and_current_revision() {
    let fixture = Fixture::new();
    let record = Record::open(&fixture.path()).unwrap();
    std::fs::write(
        fixture.0.join("A.md"),
        "start [[B|label]]\n`[[C]]`\n```\n[[C]]\n```",
    )
    .unwrap();
    std::fs::write(fixture.0.join("B.md"), "second").unwrap();
    std::fs::write(fixture.0.join("C.md"), "third").unwrap();
    record.import_vault(&fixture.0).unwrap();
    let links = record.canvas_links().unwrap();
    assert_eq!(
        links
            .iter()
            .map(|link| (link.from, link.to))
            .collect::<Vec<_>>(),
        [(1, 2)]
    );
    record.append_edit(1, 0, "user", b"updated [[C]]").unwrap();
    let links = record.canvas_links().unwrap();
    assert_eq!(
        links
            .iter()
            .map(|link| (link.from, link.to))
            .collect::<Vec<_>>(),
        [(1, 3)]
    );
}

#[test]
fn safari_history_converts_cocoa_epoch_and_preserves_referrals() {
    use cortexos::browser_capture::{BrowserFormat, BrowserSource};
    use cortexos::source::Source;

    let fixture = Fixture::new();
    let safari_db = fixture.0.join("SafariHistory.db");
    let conn = Connection::open(&safari_db).unwrap();
    conn.execute_batch(
        "CREATE TABLE history_items (id INTEGER PRIMARY KEY, url TEXT NOT NULL);
         CREATE TABLE history_visits (
             id INTEGER PRIMARY KEY,
             history_item INTEGER NOT NULL,
             visit_time REAL NOT NULL,
             title TEXT,
             redirect_source INTEGER
         );
         INSERT INTO history_items VALUES (1, 'https://duckduckgo.com/?q=rust+sqlite');
         INSERT INTO history_items VALUES (2, 'https://docs.rs/rusqlite/latest/rusqlite/');
         INSERT INTO history_visits VALUES (10, 1, 700000000.5, 'rust sqlite at DuckDuckGo', NULL);
         INSERT INTO history_visits VALUES (11, 2, 700000010.2, 'rusqlite - Rust', 10);",
    )
    .unwrap();
    drop(conn);

    let record = Record::open(&fixture.path()).unwrap();
    let mut source = BrowserSource::new(safari_db, BrowserFormat::Safari);
    source.enable().unwrap();
    assert_eq!(source.backfill(&record).unwrap(), 2);

    let db = Connection::open(fixture.path()).unwrap();
    let occurred: i64 = db
        .query_row(
            "SELECT occurred_at FROM entries WHERE kind = 'search'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(occurred, 700_000_000 + 978_307_200);
    let link_count: i64 = db
        .query_row(
            "SELECT count(*) FROM links WHERE source = 'browser-referral'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(link_count, 1);
}
