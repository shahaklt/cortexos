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
