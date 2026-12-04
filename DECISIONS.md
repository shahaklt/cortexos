# Decisions

- Stage 1 exposes an explicit-path record CLI so the database can be exercised before the desktop canvas lands. Running it does not start a capture source.
- Timestamps are UTC Unix seconds. Moment boundaries are fixed 300-second intervals. Local dates are a presentation and scheduler concern.
- T2 stores at most 2,048 UTF-8 bytes. Hashes cover the full input before truncation so entries with identical prefixes can still be distinguished.
- Unattributed entries have a null project ID. Proposed and archived projects are excluded from attribution. The most specific matching root wins. Other matching ties use the lowest project ID.
- Search indexes the current version of visible entries. The original bytes and all edit versions remain in their own tables.

## Stage 2

- History parsers preserve missing timestamps, exit codes, working directories and durations as absent. Those values cannot be reconstructed reliably from history exports.
- Shell history parsing takes explicit text or a read-only Atuin database path. These functions do not enable capture or write to the record.
- Shell commands use a capture hash scoped to the canonical history path and ordinal so repeated commands survive deduplication. History rotation or rewriting can shift ordinals and create duplicate events. Undated entries use zero as an unknown-time sentinel in the record.
- Backfill is an explicit CLI operation. No startup scans or shell configuration changes. Use generated histories while the secret screen is pending.
- Git backfill reads all local refs and identifies a commit by its object ID, so switching the checked-out branch does not duplicate imported commits. The displayed branch is the checkout observed during import, not a reconstructed historical branch. Origin is used for attribution without storing its URL in the entry.
- File capture watches explicitly chosen roots with inotify. It observes live changes without inventing historical events for existing files. Edits coalesce over two seconds. The initial text allowlist limits snapshots, and path changes still record metadata for other file types. Rename sides are recorded by path.
- Hooks are opt-in scripts scoped to the current shell or repository. Bash uses prompt expansion with whole-second start time and observes cwd at completion. Zsh and Fish get the pre-execution cwd. Commands travel over stdin to keep their text out of capture process arguments.
- The optional Git post-commit script reuses commit backfill to capture new commits without editing hook configuration.
- The Linux terminal wrapper uses util-linux `script` for the PTY and records terminal output as one T2 entry. It records the first 2,048 bytes and uses an inherited session ID to associate commands emitted by enabled shell hooks. Transcript capture is explicit and uses a private temporary file.

## Stage 3

- Browser history backfill accepts an explicit profile database path. SQLite makes a consistent temporary snapshot from its read-only connection, including committed WAL rows. Firefox uses Unix microseconds and Chromium converts from the Windows epoch.
- Backfill identifies visits by profile path and native row ID. Search detection requires a recognised host and search route. Referral links require an actual recorded referrer visit ID. Visit inserts and referral upserts are separately atomic and re-import repairs missing links.
- The live browser transport uses native messaging over stdio to avoid opening a listening socket. The handler requires an explicit non-private marker and only accepts HTTP(S) URLs without embedded credentials. The record stores dwell in milliseconds.

## View research

Two reference clips (three supplied links led to the same clip): [15-second clip](https://www.tiktok.com/@ttttuay/video/7715276547657157902) and [20-second clip](https://www.tiktok.com/@ttttuay/video/7714506100711656734).

- Form controls visible in the clips include Grid, Wheel, Spheres, Clusters and Folders. Ribbon and Sheets are probable readings. The clips also show anatomy, a mind-map arrangement, and a 2D/3D switch.
- Axes follow their geometry. Wheel exposes wedges and rings. Clusters exposes columns and rows. An answer plot exposes across and bands. Each pair supports independent ordering and swapping.
- Axis dimensions include day, week, month, year, hour, weekday, month of year, source, file, space, tag, and hub. Added/updated dates and hub type appear in the dropdown, with some text hard to read. Many lower items are specific to the loaded schema.
- Presentation controls include counts, links, guides, colour, size, filter, split, merge/fold, and saved tables. Keep these independent of geometry so a saved query can be rendered more than one way.
- The Answers selector shows Stream, Flow, Chord, Clock, Calendar, Lifelines, Balance, Waves, Columns, Bars, and Ranks. Pattern(s) and Quilt are probable readings. These are research candidates for corpusbrain's own view design.
- Further frame inspection shows Boxes/Tree within Folders and Across/Down within Ribbon. Date, Name, and Count are visible sort choices. Saved Tables shows an export affordance. The final seconds of the 20-second clip show simultaneous panels.
- The extension tracks foreground tab dwell in browser-session storage, survives service worker suspension, and starts paused after browser restart. Explicit toolbar pause closes the active visit. Browser shutdown can prevent the final visit from reaching the host. Firefox and Chromium share the same event handling code with separate manifests.
- Project domain lists normalize hostnames, remove duplicates, and reject URLs and IP literals. Domain matching uses exact hostnames. The CLI can inspect or replace an existing project's list.
- Chromium native messaging was exercised using the unpacked extension and a generated user data directory. Its host manifest belongs beneath that directory.

## Stage 4 checkpoint

- Ambient aggregation partitions a non-overlapping sample interval at five-minute boundaries and retains only the aggregates. Dominant app and title are ranked by time. Ties use lexicographic order. The clipboard aggregate is the most recent digest in the interval, and screenshot IDs are deduplicated.
- The ribbon read API receives explicit day bounds in Unix seconds so the caller can resolve local dates and preserve 23- and 25-hour days. It returns hourly authored/activity counts, ambient moment counts and command failure counts.
- X11 focus uses `_NET_ACTIVE_WINDOW` and window class/title properties with a one-second sampling interval. XScreenSaver idle samples count as idle after 60 seconds. Sample gaps contribute at most two seconds, so suspend does not invent hours of activity. Known password manager and private-window labels are skipped. Wayland sessions receive an explicit error from this X11 entry point.
- The moment-card query returns the five-minute bucket containing the requested timestamp. It exposes clipboard change as a boolean and keeps digests out of card data.
- X11 clipboard sampling is separately opted in at launch. It uses a per-process random nonce for SHA-256 digests, so persisted clipboard hashes do not expose a stable identifier across restarts. An unchanged clipboard is ignored. Text is only observed in memory. Password-manager ownership signatures and the full secret-screen policy are still pending.
- X11 screenshots are separately opted in with `--screenshots`. Capture targets the foreground window, at most once a minute while active. ImageMagick and Tesseract run with time limits. The screenshot is discarded when OCR fails or a sensitive phrase is recognised. The full secret screen and region blur are pending. PNG and OCR are stored by screenshot ID and the moment holds the IDs.
- The Wayland focus source uses the foreign-toplevel activated state, applying pending titles, app IDs, and state at the protocol's Done boundary. It shares X11's focus exclusions and gives a capability error when the compositor lacks this protocol.
- Wayland uses the optional ext-idle-notify protocol and a 60-second notification on the default seat. The focus source remains usable when that protocol is absent.
- Wayland clipboard capture is separately opted in with `--clipboard`. It uses bounded `wl-paste` reads of plain text, skips selections advertising sensitive or password-manager MIME types, and shares the session-scoped digest with X11.
- The first desktop surface is a Qt Quick ribbon linked to the Rust CLI through asynchronous QProcess calls. The backend resolves local midnight using Qt and cancels stale scrub queries. Three-pixel columns encode hourly volume and each hit area has twelve five-minute stops. The anatomical canvas can consume the same timestamp selection later.
- The Wayland screenshot entry point requests user selection through the desktop portal. It shares the X11 OCR screen and attaches accepted screenshots to their moments in the same database transaction. Later aggregate writes merge screenshot IDs with existing IDs. Portal backends govern permission, so this path is an explicit capture rather than an unattended schedule.
- KDE and GNOME adapter files use their compositor focus/title signals and a local session D-Bus receiver. The recorder owns the receiver name while enabled. The adapter path samples the latest focus state and does not infer idle time. A recorder restart requires a fresh focus or title change.
- The open ribbon refreshes today's counts every 15 seconds. Moment responses carry the selected timestamp so a stale response cannot repopulate a cleared selection after a day change.
- Linux capture checks sysfs battery status. While a battery reports discharging, automatic X11 screenshots slow to five-minute intervals and X11/Wayland clipboard sampling pauses. Missing power-supply data leaves the standard schedule in effect.
- The spine query returns sparse minute rungs grouped by project, with counts for width, a nonzero-exit flag for the failure tick, and a screenshot flag for the film edge. Screenshots can mark a minute without T2 activity.
- Verified X11 focus, clipboard and screenshots on an isolated Xvfb display, the compositor receiver and screenshot portal on isolated D-Bus, and ribbon scrubbing with Qt Quick Test. Real Plasma/GNOME and Wayland portal sessions remain unverified. Wayland screenshots currently require an interactive request. Keystroke totals have an aggregation path and still need a platform signal. Anatomical rendering consumes the rung query in a later stage.

## Stage 5 in progress

- Entry promotion updates tier in place to preserve content, command metadata, links, and entry IDs. It preserves the content actually captured for T2, including any truncation that already occurred.
- Retention preview accepts an explicit Unix timestamp for reproducible previews. It counts expired activity, completed moments, and screenshots that no retained moment references. Preview is read-only.
- Retention apply shares its predicates with preview. It uses a single immediate transaction to remove expired activity, dependent metadata and links, expired moments, and unreferenced expired screenshots. Normal record deletion remains a tombstone. Expiry only applies to retained T2/T3 material. The nightly runner still needs wiring.
- Moment promotion freezes the captured aggregate in a T1 entry without copying the clipboard digest. A promotion keeps a stable entry ID and references its screenshots so they survive T3 expiry.
- The initial No-AI digest is deterministic. It includes a bounded excerpt and source entry ID for every visible T2 event in the day window, labels failed commands by exit code, and distinguishes commits from deployments or shipping. Explicit local-day bounds drive grouping. The first generation freezes one T1 digest per project/day. Review, editing, and scheduling integrations are pending.
- The desktop runs maintenance at the first minute tick at or after 04:00 local, or at startup if opened later. It processes the previous local day before expiring data and reports counts as JSON. A restart can repeat the idempotent job. A closed desktop does not schedule work, and the CLI entry point can be used by a system scheduler.
- The desktop moment card invokes promotion by timestamp and re-reads the card to display its persisted pin state. Qt Quick Test exercises the button and the state change against a fixture backend.

## Stage 6 checkpoint

- Linux shell backfill, live hooks, and terminal transcript import screen content before writing it to SQLite. Clipboard content that matches is skipped, and screenshots whose OCR matches are discarded to avoid preserving the visible secret in the PNG. This initial screen combines explicit credential patterns with a high-entropy token check. Secure reveal storage is pending.
- Global capture pause is stored per record and exposed through CLI status, pause, and resume commands. Existing desktop-source loops poll the setting and discard their pending ambient data while paused. Activity imports recheck pause inside the writer transaction. Manual authorship is independent of capture.
- The Capture dialog reads record-wide pause and stored totals from the CLI. The last-capture column comes from ingestion time for entries and the recorded time or bucket end for ambient sources. These counts describe the retained record. Live availability and individual source switches still need separate state.
- The Capture panel can now pause each retained source group independently. A source switch controls persistence and does not install or launch a source adapter. Global pause supersedes individual switches.
- Browser domain policy applies to both snapshot and native capture. The longest explicit matching hostname takes precedence, including its subdomains. Metadata mode stores hostname and available dwell without title, path, or query. Basic banking, patient portal, and password-manager defaults supplement explicit rules. Authentication routes and URLs embedding credentials are always skipped.
- Panic-window CLI pauses capture and discards known capture entries from the requested interval, plus overlapping moment buckets. The discarded timestamp interval persists to prevent backfill replay. User-authored entries are preserved. Digest excerpts and screenshots already attached to retained promotions may survive. The desktop hotkey and stronger purge semantics remain pending.
- The panic dialog is available from Capture and the application-scoped Ctrl+Alt+Meta+P shortcut. It confirms the chosen interval before permanent deletion and shows the reported counts. System-wide shortcut registration remains pending.
- Remaining privacy requirements include encrypted reveal, desktop tray integration, app policy controls, and screenshot region blur. Discard currently targets the live local record and does not rewrite old backups.

## Stage 7 in progress

- The canvas point query emits one compact row per visible T1 entry. It uses the latest version for word counts, link degree against visible endpoints, and pending derived status for the review ring. Multi-folder entries choose the lowest folder ID as their stable primary anchor. The detail query fetches the current content separately so point loading does not transfer note bodies to the renderer.
- The atlas extraction script pins and verifies the upstream Z-Anatomy archive, extracts only the blend file, and opens it with autoexecution disabled. The planned renderer consumes grouped indexed triangles in a Y-up coordinate system. The current ARM Linux environment has no Blender executable, so extraction still needs runtime verification.
