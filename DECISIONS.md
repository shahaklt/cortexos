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
