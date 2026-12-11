CREATE TABLE IF NOT EXISTS projects (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    root_paths TEXT NOT NULL DEFAULT '[]',
    domains TEXT NOT NULL DEFAULT '[]',
    git_remotes TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL CHECK(status IN ('proposed', 'active', 'archived')),
    description TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS entries (
    id INTEGER PRIMARY KEY,
    source TEXT NOT NULL,
    source_ref TEXT NOT NULL,
    kind TEXT NOT NULL,
    tier INTEGER NOT NULL CHECK(tier IN (1, 2)),
    project_id INTEGER REFERENCES projects(id),
    occurred_at INTEGER NOT NULL,
    ingested_at INTEGER NOT NULL DEFAULT (unixepoch()),
    content BLOB NOT NULL,
    content_hash BLOB NOT NULL UNIQUE CHECK(length(content_hash) = 32),
    tombstoned INTEGER NOT NULL DEFAULT 0 CHECK(tombstoned IN (0, 1)),
    CHECK(tier = 1 OR length(content) <= 2048)
);
CREATE INDEX IF NOT EXISTS entries_time ON entries(occurred_at);
CREATE TABLE IF NOT EXISTS entry_versions (
    id INTEGER PRIMARY KEY,
    entry_id INTEGER NOT NULL REFERENCES entries(id),
    content BLOB NOT NULL,
    editor TEXT NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX IF NOT EXISTS versions_entry ON entry_versions(entry_id, id);
CREATE TABLE IF NOT EXISTS schemas (id INTEGER PRIMARY KEY, definition TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS runs (
    id INTEGER PRIMARY KEY, schema_id INTEGER NOT NULL REFERENCES schemas(id),
    model TEXT NOT NULL, created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE TABLE IF NOT EXISTS derived (
    id INTEGER PRIMARY KEY, entry_id INTEGER NOT NULL REFERENCES entries(id),
    kind TEXT NOT NULL, value TEXT NOT NULL, model TEXT NOT NULL,
    schema_id INTEGER NOT NULL REFERENCES schemas(id), run_id INTEGER NOT NULL REFERENCES runs(id),
    confidence REAL NOT NULL CHECK(confidence BETWEEN 0 AND 1),
    accepted INTEGER CHECK(accepted IN (0, 1)),
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE TABLE IF NOT EXISTS links (
    id INTEGER PRIMARY KEY,
    from_entry INTEGER NOT NULL REFERENCES entries(id),
    to_entry INTEGER NOT NULL REFERENCES entries(id),
    kind TEXT NOT NULL CHECK(kind IN ('derived','user')),
    score REAL NOT NULL CHECK(score BETWEEN 0 AND 1),
    source TEXT NOT NULL,
    UNIQUE(from_entry, to_entry, kind, source)
);
CREATE TABLE IF NOT EXISTS moments (
    id INTEGER PRIMARY KEY,
    start INTEGER NOT NULL UNIQUE CHECK(start % 300 = 0),
    end INTEGER NOT NULL CHECK(end = start + 300),
    dominant_app TEXT NOT NULL,
    dominant_title TEXT NOT NULL,
    titles_json TEXT NOT NULL CHECK(json_type(titles_json) = 'array' AND json_array_length(titles_json) <= 8),
    clipboard_digest BLOB,
    screenshot_ids TEXT NOT NULL CHECK(json_type(screenshot_ids) = 'array'),
    keystrokes INTEGER NOT NULL CHECK(keystrokes >= 0),
    idle_seconds INTEGER NOT NULL CHECK(idle_seconds BETWEEN 0 AND 300),
    project_id INTEGER REFERENCES projects(id)
);
-- Foreground seconds per app within a moment: the per-app split behind dominant_app. Aggregates
-- only (T3 keeps no raw events); deleted with its moment.
CREATE TABLE IF NOT EXISTS moment_apps (
    moment_start INTEGER NOT NULL REFERENCES moments(start) ON DELETE CASCADE,
    app TEXT NOT NULL CHECK(length(app) BETWEEN 1 AND 128),
    seconds INTEGER NOT NULL CHECK(seconds BETWEEN 1 AND 300),
    PRIMARY KEY (moment_start, app)
) WITHOUT ROWID;
-- Google documents synced into the record: the last modified time fetched, so unchanged
-- documents are never exported again.
CREATE TABLE IF NOT EXISTS google_docs (
    file_id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    mime_type TEXT,
    modified_time TEXT NOT NULL,
    entry_id INTEGER REFERENCES entries(id),
    synced_at INTEGER NOT NULL
);
-- Linked devices (src/link.rs). `role` is what the other device is to this one; the secret is
-- sealed. Cursors make each side's record its own outbox.
CREATE TABLE IF NOT EXISTS device_links (
    id TEXT PRIMARY KEY CHECK(length(id) = 16),
    name TEXT NOT NULL UNIQUE,
    role TEXT NOT NULL CHECK(role IN ('hub', 'spoke')),
    address TEXT,
    secret TEXT NOT NULL,
    pushed_entry INTEGER NOT NULL DEFAULT 0,
    pushed_moment INTEGER NOT NULL DEFAULT 0,
    pushed_deletion INTEGER NOT NULL DEFAULT 0,
    pulled_entry INTEGER NOT NULL DEFAULT 0,
    pulled_deletion INTEGER NOT NULL DEFAULT 0,
    pushed_change INTEGER NOT NULL DEFAULT 0,
    pulled_change INTEGER NOT NULL DEFAULT 0,
    last_sync INTEGER
);
-- Every deleted entry's hash, so deletions reach linked devices and deleted entries never return.
CREATE TABLE IF NOT EXISTS deleted_hashes (
    id INTEGER PRIMARY KEY,
    content_hash BLOB NOT NULL UNIQUE CHECK(length(content_hash) = 32),
    deleted_at INTEGER NOT NULL DEFAULT (unixepoch())
);
-- Moments from linked devices: the same five-minute summaries, kept per device.
CREATE TABLE IF NOT EXISTS device_moments (
    device TEXT NOT NULL,
    start INTEGER NOT NULL CHECK(start % 300 = 0),
    dominant_app TEXT NOT NULL,
    dominant_title TEXT NOT NULL,
    idle_seconds INTEGER NOT NULL CHECK(idle_seconds BETWEEN 0 AND 300),
    apps_json TEXT NOT NULL CHECK(json_type(apps_json) = 'array' AND json_array_length(apps_json) <= 16),
    PRIMARY KEY (device, start)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS folders (
    id INTEGER PRIMARY KEY, name TEXT NOT NULL, parent_id INTEGER REFERENCES folders(id)
);
CREATE TABLE IF NOT EXISTS entry_folders (
    entry_id INTEGER REFERENCES entries(id), folder_id INTEGER REFERENCES folders(id),
    PRIMARY KEY(entry_id, folder_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS tags (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
CREATE TABLE IF NOT EXISTS entry_tags (
    entry_id INTEGER REFERENCES entries(id), tag_id INTEGER REFERENCES tags(id),
    PRIMARY KEY(entry_id, tag_id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS accepted_tag_entries
ON derived(entry_id, value) WHERE kind = 'tag' AND accepted = 1;
CREATE VIEW IF NOT EXISTS effective_entry_tags AS
    SELECT entry_id, tag_id FROM entry_tags
    UNION
    SELECT d.entry_id, t.id AS tag_id FROM derived d JOIN tags t ON t.name = d.value
    WHERE d.kind = 'tag' AND d.accepted = 1;
CREATE TABLE IF NOT EXISTS spaces (id INTEGER PRIMARY KEY, name TEXT NOT NULL, view TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS maintenance_runs (
    day_start INTEGER PRIMARY KEY,
    completed_at INTEGER NOT NULL,
    report TEXT NOT NULL CHECK (json_valid(report))
);
CREATE TABLE IF NOT EXISTS source_tiers (
    source TEXT NOT NULL,
    project_id INTEGER REFERENCES projects(id),
    tier INTEGER NOT NULL CHECK(tier BETWEEN 1 AND 3)
);
CREATE UNIQUE INDEX IF NOT EXISTS source_tiers_global ON source_tiers(source) WHERE project_id IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS source_tiers_project ON source_tiers(source, project_id) WHERE project_id IS NOT NULL;

CREATE VIRTUAL TABLE IF NOT EXISTS entry_search USING fts5(content);
CREATE TRIGGER IF NOT EXISTS entries_immutable BEFORE UPDATE OF content, content_hash ON entries
BEGIN
    SELECT RAISE(ABORT, 'Original entry content is immutable');
END;
CREATE TRIGGER IF NOT EXISTS versions_immutable BEFORE UPDATE ON entry_versions
BEGIN
    SELECT RAISE(ABORT, 'Entry versions are immutable');
END;
CREATE TRIGGER IF NOT EXISTS entries_search_insert AFTER INSERT ON entries WHEN NEW.tombstoned = 0
BEGIN
    INSERT INTO entry_search(rowid, content) VALUES (NEW.id, CAST(NEW.content AS TEXT));
END;
CREATE TRIGGER IF NOT EXISTS versions_search_insert AFTER INSERT ON entry_versions
WHEN EXISTS (SELECT 1 FROM entries WHERE id = NEW.entry_id AND tombstoned = 0)
BEGIN
    DELETE FROM entry_search WHERE rowid = NEW.entry_id;
    INSERT INTO entry_search(rowid, content) VALUES (NEW.entry_id, CAST(NEW.content AS TEXT));
END;
CREATE TRIGGER IF NOT EXISTS entries_search_tombstone AFTER UPDATE OF tombstoned ON entries
BEGIN
    DELETE FROM entry_search WHERE rowid = NEW.id;
    INSERT INTO entry_search(rowid, content)
    SELECT NEW.id, CAST(COALESCE(
        (SELECT content FROM entry_versions WHERE entry_id = NEW.id ORDER BY id DESC LIMIT 1),
        NEW.content
    ) AS TEXT) WHERE NEW.tombstoned = 0;
END;
CREATE TRIGGER IF NOT EXISTS entries_search_delete AFTER DELETE ON entries
BEGIN
    DELETE FROM entry_search WHERE rowid = OLD.id;
END;

CREATE TABLE IF NOT EXISTS shell_commands (
    entry_id INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
    exit_code INTEGER,
    duration_ns INTEGER CHECK(duration_ns >= 0),
    cwd TEXT,
    session_ref TEXT
);
CREATE INDEX IF NOT EXISTS shell_failures ON shell_commands(exit_code)
WHERE exit_code <> 0;

CREATE TABLE IF NOT EXISTS screenshots (
    id INTEGER PRIMARY KEY,
    occurred_at INTEGER NOT NULL,
    mime TEXT NOT NULL,
    image BLOB NOT NULL,
    ocr_text TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS screenshots_time ON screenshots(occurred_at);
-- Screenshot regions to pixelate before OCR, as fractions of the window, per window title.
CREATE TABLE IF NOT EXISTS blur_regions (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    x REAL NOT NULL CHECK(x BETWEEN 0 AND 1),
    y REAL NOT NULL CHECK(y BETWEEN 0 AND 1),
    width REAL NOT NULL CHECK(width > 0 AND width <= 1),
    height REAL NOT NULL CHECK(height > 0 AND height <= 1)
);

CREATE TABLE IF NOT EXISTS moment_promotions (
    moment_start INTEGER PRIMARY KEY,
    entry_id INTEGER NOT NULL UNIQUE REFERENCES entries(id)
);
CREATE TABLE IF NOT EXISTS entry_screenshots (
    entry_id INTEGER NOT NULL REFERENCES entries(id),
    screenshot_id INTEGER NOT NULL REFERENCES screenshots(id),
    PRIMARY KEY(entry_id, screenshot_id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS entry_screenshots_image ON entry_screenshots(screenshot_id);

CREATE UNIQUE INDEX IF NOT EXISTS daily_digest_identity
ON entries (source_ref) WHERE source = 'day-digest';

CREATE TABLE IF NOT EXISTS capture_domains (
    domain TEXT PRIMARY KEY,
    mode TEXT NOT NULL CHECK(mode IN ('allow', 'exclude', 'metadata'))
);

CREATE TABLE IF NOT EXISTS capture_discard_windows (
    start INTEGER NOT NULL,
    end INTEGER NOT NULL CHECK(end >= start),
    PRIMARY KEY(start, end)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS vault_notes (
    root TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    entry_id INTEGER NOT NULL UNIQUE REFERENCES entries(id),
    PRIMARY KEY(root, relative_path)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS review_folder_effects (
    derived_id INTEGER PRIMARY KEY REFERENCES derived(id) ON DELETE CASCADE,
    folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS tag_run_plans (
    run_id INTEGER PRIMARY KEY REFERENCES runs(id),
    sample_size INTEGER NOT NULL CHECK(sample_size > 0),
    estimated_tokens INTEGER NOT NULL CHECK(estimated_tokens >= 0),
    approved INTEGER NOT NULL DEFAULT 0 CHECK(approved IN (0, 1))
);

CREATE TABLE IF NOT EXISTS tag_run_entries (
    run_id INTEGER NOT NULL REFERENCES tag_run_plans(run_id),
    entry_id INTEGER NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
    version_id INTEGER REFERENCES entry_versions(id) ON DELETE CASCADE,
    state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending', 'processed', 'skipped')),
    PRIMARY KEY(run_id, entry_id)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS saved_tables (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    definition TEXT NOT NULL CHECK(json_valid(definition))
);

CREATE TABLE IF NOT EXISTS entry_promotions (
    entry_id INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
    promoted_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX IF NOT EXISTS entry_promotions_time ON entry_promotions(promoted_at);

CREATE TRIGGER IF NOT EXISTS record_activity_promotion
AFTER UPDATE OF tier ON entries WHEN OLD.tier = 2 AND NEW.tier = 1
BEGIN
    INSERT INTO entry_promotions(entry_id) VALUES(NEW.id)
    ON CONFLICT(entry_id) DO UPDATE SET promoted_at = excluded.promoted_at;
END;
-- OpenTimestamps checkpoints: the record's 32-byte digest and its .ots proof (pending, then upgraded).
CREATE TABLE IF NOT EXISTS checkpoints (
    id INTEGER PRIMARY KEY,
    created_at INTEGER NOT NULL,
    digest BLOB NOT NULL CHECK(length(digest) = 32),
    proof BLOB NOT NULL
);
-- Lab: named table and wave definitions authored over a saved space.
CREATE TABLE IF NOT EXISTS lab_items (
    id INTEGER PRIMARY KEY,
    space_id INTEGER NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK(kind IN ('table', 'wave')),
    name TEXT NOT NULL,
    definition TEXT NOT NULL CHECK(json_valid(definition)),
    updated_at INTEGER NOT NULL,
    UNIQUE(space_id, kind, name)
);
-- Learn: spaced-repetition state for promoted entries (never edits the entries themselves).
CREATE TABLE IF NOT EXISTS learn_reviews (
    entry_id INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
    due_at INTEGER NOT NULL,
    interval_days INTEGER NOT NULL CHECK(interval_days BETWEEN 1 AND 365),
    reviews INTEGER NOT NULL,
    last_grade TEXT NOT NULL CHECK(last_grade IN ('again', 'hard', 'good', 'easy')),
    reviewed_at INTEGER NOT NULL
);
CREATE TRIGGER IF NOT EXISTS link_log_tombstone AFTER UPDATE OF tombstoned ON entries
WHEN NEW.tombstoned = 1 AND OLD.tombstoned = 0
BEGIN
    INSERT OR IGNORE INTO deleted_hashes (content_hash) VALUES (NEW.content_hash);
END;
CREATE TRIGGER IF NOT EXISTS link_log_delete AFTER DELETE ON entries
BEGIN
    INSERT OR IGNORE INTO deleted_hashes (content_hash) VALUES (OLD.content_hash);
END;
-- Edits, tags and folder filings made here, for linked devices. Entries are matched across
-- devices by their original content hash; folders travel as name paths. Changes applied from a
-- linked device are logged with that device's name (so the hub relays them) while
-- link_applying holds its row, which keeps the triggers from logging them a second time.
CREATE TABLE IF NOT EXISTS link_changes (
    id INTEGER PRIMARY KEY,
    entry_hash BLOB NOT NULL CHECK(length(entry_hash) = 32),
    change TEXT NOT NULL CHECK(change IN ('version', 'tag', 'untag', 'folder', 'unfolder')),
    value BLOB NOT NULL,
    device TEXT
);
CREATE TABLE IF NOT EXISTS link_applying (one INTEGER PRIMARY KEY CHECK(one = 1));
CREATE TRIGGER IF NOT EXISTS link_log_version AFTER INSERT ON entry_versions
WHEN NOT EXISTS (SELECT 1 FROM link_applying)
BEGIN
    INSERT INTO link_changes (entry_hash, change, value)
    SELECT content_hash, 'version', NEW.content FROM entries WHERE id = NEW.entry_id;
END;
CREATE TRIGGER IF NOT EXISTS link_log_tag AFTER INSERT ON entry_tags
WHEN NOT EXISTS (SELECT 1 FROM link_applying)
BEGIN
    INSERT INTO link_changes (entry_hash, change, value)
    SELECT e.content_hash, 'tag', t.name FROM entries e, tags t WHERE e.id = NEW.entry_id AND t.id = NEW.tag_id;
END;
CREATE TRIGGER IF NOT EXISTS link_log_untag AFTER DELETE ON entry_tags
WHEN NOT EXISTS (SELECT 1 FROM link_applying)
BEGIN
    INSERT INTO link_changes (entry_hash, change, value)
    SELECT e.content_hash, 'untag', t.name FROM entries e, tags t WHERE e.id = OLD.entry_id AND t.id = OLD.tag_id;
END;
-- Folder changes keep the folder id; it becomes a name path when sent.
CREATE TRIGGER IF NOT EXISTS link_log_folder AFTER INSERT ON entry_folders
WHEN NOT EXISTS (SELECT 1 FROM link_applying)
BEGIN
    INSERT INTO link_changes (entry_hash, change, value)
    SELECT content_hash, 'folder', CAST(NEW.folder_id AS TEXT) FROM entries WHERE id = NEW.entry_id;
END;
CREATE TRIGGER IF NOT EXISTS link_log_unfolder AFTER DELETE ON entry_folders
WHEN NOT EXISTS (SELECT 1 FROM link_applying)
BEGIN
    INSERT INTO link_changes (entry_hash, change, value)
    SELECT content_hash, 'unfolder', CAST(OLD.folder_id AS TEXT) FROM entries WHERE id = OLD.entry_id;
END;
-- Which apps are games: detected from their install folder (detected = 1) or set by the user
-- (detected = 0, which detection never overrides).
CREATE TABLE IF NOT EXISTS app_kinds (
    app TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK(kind IN ('game', 'not-game')),
    detected INTEGER NOT NULL DEFAULT 1 CHECK(detected IN (0, 1))
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS file_origins (
    path TEXT PRIMARY KEY,
    fingerprint TEXT NOT NULL,
    size INTEGER NOT NULL,
    url TEXT,
    referrer TEXT,
    downloaded_at INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS file_origins_fingerprint ON file_origins(fingerprint);
CREATE INDEX IF NOT EXISTS file_origins_time ON file_origins(downloaded_at);
CREATE TABLE IF NOT EXISTS commitments (
    id INTEGER PRIMARY KEY,
    entry_id INTEGER NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK(kind IN ('promise', 'decision')),
    text TEXT NOT NULL,
    due INTEGER,
    said_at INTEGER NOT NULL,
    done_at INTEGER,
    UNIQUE(entry_id, text)
);
CREATE INDEX IF NOT EXISTS commitments_open ON commitments(done_at, due);
CREATE TABLE IF NOT EXISTS copies (
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    app TEXT NOT NULL,
    title TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS copies_time ON copies(at);
CREATE TABLE IF NOT EXISTS copy_prints (
    print BLOB NOT NULL,
    copy_id INTEGER NOT NULL REFERENCES copies(id) ON DELETE CASCADE,
    PRIMARY KEY (print, copy_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS reading_dismissed (
    url TEXT PRIMARY KEY,
    at INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS people_hidden (
    person TEXT PRIMARY KEY,
    alias_of TEXT
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS triggers (
    id INTEGER PRIMARY KEY,
    when_json TEXT NOT NULL,
    then_json TEXT NOT NULL,
    last_fired INTEGER
);
CREATE TABLE IF NOT EXISTS nudges (
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    rule_id INTEGER,
    title TEXT NOT NULL,
    lines_json TEXT NOT NULL,
    seen_at INTEGER
);
CREATE INDEX IF NOT EXISTS nudges_unseen ON nudges(seen_at, at);
CREATE TABLE IF NOT EXISTS chat_folders (
    entry_id INTEGER PRIMARY KEY REFERENCES entries(id),
    cwd TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS auto_tags (
    entry_id INTEGER PRIMARY KEY REFERENCES entries(id),
    project_id INTEGER REFERENCES projects(id),
    confidence REAL NOT NULL,
    model TEXT NOT NULL,
    at INTEGER NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('applied', 'below', 'undone'))
);
CREATE INDEX IF NOT EXISTS auto_tags_project ON auto_tags(project_id, state);

CREATE TABLE IF NOT EXISTS embeddings (
    entry_id INTEGER PRIMARY KEY REFERENCES entries(id),
    model TEXT NOT NULL,
    vector BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS entry_roots (
    entry_id INTEGER PRIMARY KEY REFERENCES entries(id),
    root TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS global_items (
    source TEXT NOT NULL,
    reference TEXT NOT NULL,
    at INTEGER NOT NULL,
    title TEXT NOT NULL,
    detail TEXT NOT NULL,
    lat REAL,
    lon REAL,
    value REAL,
    fetched_at INTEGER NOT NULL,
    PRIMARY KEY (source, reference)
) WITHOUT ROWID;
-- Text read from the window in front when the user pressed the grab hotkey (no image kept).
CREATE TABLE IF NOT EXISTS screen_grabs (
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    app TEXT NOT NULL,
    title TEXT NOT NULL,
    text TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS screen_grabs_at ON screen_grabs(at);

-- cortex-cli: one row per orchestrated run, one per model call (agent), and an exact-match cache.
CREATE TABLE IF NOT EXISTS cortex_runs (
    id INTEGER PRIMARY KEY,
    started_at INTEGER NOT NULL,
    finished_at INTEGER,
    task TEXT NOT NULL,
    project TEXT,
    mode TEXT NOT NULL,
    level INTEGER NOT NULL,
    status TEXT NOT NULL DEFAULT 'running'
);
CREATE TABLE IF NOT EXISTS cortex_calls (
    id INTEGER PRIMARY KEY,
    run_id INTEGER NOT NULL REFERENCES cortex_runs(id),
    agent TEXT NOT NULL,
    role TEXT NOT NULL,
    model TEXT NOT NULL,
    level INTEGER NOT NULL,
    task TEXT NOT NULL,
    tokens_in INTEGER NOT NULL,
    tokens_out INTEGER NOT NULL,
    exact INTEGER NOT NULL,
    cost_usd REAL NOT NULL,
    baseline_usd REAL NOT NULL,
    millis INTEGER NOT NULL,
    status TEXT NOT NULL,
    cached INTEGER NOT NULL DEFAULT 0,
    at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS cortex_calls_run ON cortex_calls(run_id);
CREATE INDEX IF NOT EXISTS cortex_calls_at ON cortex_calls(at);
CREATE TABLE IF NOT EXISTS cortex_cache (
    key BLOB PRIMARY KEY CHECK(length(key) = 32),
    text TEXT NOT NULL,
    tokens_out INTEGER NOT NULL,
    at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS cortex_run_branch (
    run_id INTEGER PRIMARY KEY REFERENCES cortex_runs(id),
    branch TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS cortex_locks (
    project TEXT NOT NULL,
    path TEXT NOT NULL,
    holder TEXT NOT NULL,
    at INTEGER NOT NULL,
    PRIMARY KEY (project, path)
);
CREATE TABLE IF NOT EXISTS cortex_cache_use (
    run_id INTEGER NOT NULL,
    agent TEXT NOT NULL,
    input_tokens INTEGER NOT NULL,
    cache_read INTEGER NOT NULL,
    cache_created INTEGER NOT NULL,
    PRIMARY KEY (run_id, agent)
);
CREATE TABLE IF NOT EXISTS cortex_prefix (
    run_id INTEGER PRIMARY KEY,
    project TEXT,
    rules TEXT NOT NULL,
    brief TEXT NOT NULL,
    handoff TEXT NOT NULL,
    extra TEXT NOT NULL,
    tokens INTEGER NOT NULL,
    at INTEGER NOT NULL
);
-- Cloud sync (src/cloud.rs): settings, cursors, free-plan counters and pins, one row each.
CREATE TABLE IF NOT EXISTS cloud_state (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
-- Things a finished run wants a human to look at (approval deck in the app).
CREATE TABLE IF NOT EXISTS cortex_approvals (
    id INTEGER PRIMARY KEY,
    run_id INTEGER NOT NULL,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    detail TEXT NOT NULL,
    files TEXT NOT NULL DEFAULT '[]',
    cwd TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'pending',
    at INTEGER NOT NULL
);
-- Which agents read which entries, and which skills were used (privacy lens, skill garden).
CREATE TABLE IF NOT EXISTS cortex_reads (
    entry_id INTEGER NOT NULL,
    client TEXT NOT NULL,
    at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS cortex_reads_entry ON cortex_reads(entry_id);
CREATE TABLE IF NOT EXISTS cortex_skill_use (
    name TEXT NOT NULL,
    client TEXT NOT NULL,
    at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS node_tags (
    entry_id INTEGER PRIMARY KEY REFERENCES entries(id),
    topic TEXT NOT NULL,
    tags TEXT NOT NULL,
    summary TEXT NOT NULL,
    model TEXT NOT NULL,
    at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS node_tags_topic ON node_tags(topic);

CREATE TABLE IF NOT EXISTS toolbox_todos (
    id INTEGER PRIMARY KEY,
    text TEXT NOT NULL CHECK(length(text) BETWEEN 1 AND 500),
    due INTEGER,
    created_at INTEGER NOT NULL,
    done_at INTEGER,
    notified_at INTEGER
);
CREATE INDEX IF NOT EXISTS toolbox_todos_due ON toolbox_todos(done_at, due);

CREATE VIRTUAL TABLE IF NOT EXISTS cortex_memory_metadata USING fts5(labels);
CREATE INDEX IF NOT EXISTS cortex_memory_handoffs ON entries(occurred_at DESC, id DESC)
WHERE source = 'agent' AND kind = 'agent-handoff' AND tombstoned = 0;
CREATE INDEX IF NOT EXISTS cortex_memory_tag_entries ON entry_tags(tag_id, entry_id);
CREATE TRIGGER IF NOT EXISTS cortex_memory_metadata_insert AFTER INSERT ON entries
WHEN NEW.tombstoned = 0
BEGIN
    INSERT INTO cortex_memory_metadata(rowid, labels)
    VALUES (NEW.id, substr(NEW.source, 1, 128) || ' ' || substr(NEW.kind, 1, 128) || ' ' || substr(NEW.source_ref, 1, 256));
END;
CREATE TRIGGER IF NOT EXISTS cortex_memory_metadata_delete AFTER DELETE ON entries
BEGIN
    DELETE FROM cortex_memory_metadata WHERE rowid = OLD.id;
END;
CREATE TRIGGER IF NOT EXISTS cortex_memory_metadata_tombstone AFTER UPDATE OF tombstoned ON entries
BEGIN
    DELETE FROM cortex_memory_metadata WHERE rowid = NEW.id;
    INSERT INTO cortex_memory_metadata(rowid, labels)
    SELECT NEW.id, substr(NEW.source, 1, 128) || ' ' || substr(NEW.kind, 1, 128) || ' ' || substr(NEW.source_ref, 1, 256)
    WHERE NEW.tombstoned = 0;
END;
