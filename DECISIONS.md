# Decisions

- Stage 1 exposes an explicit-path record CLI so the database can be exercised before the desktop canvas lands. Running it does not start a capture source.
- Timestamps are UTC Unix seconds. Moment boundaries are fixed 300-second intervals. Local dates are a presentation and scheduler concern.
- T2 stores at most 2,048 UTF-8 bytes. Hashes cover the full input before truncation so entries with identical prefixes can still be distinguished.
- Unattributed entries have a null project ID. Proposed and archived projects are excluded from attribution. The most specific matching root wins. Other matching ties use the lowest project ID.
- Search indexes the current version of visible entries. The original bytes and all edit versions remain in their own tables.
