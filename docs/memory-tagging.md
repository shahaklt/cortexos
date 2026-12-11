# Memory tagging and shared-memory retrieval (cortex-cli)

## Local tagger setup

Tested on Apple M2, 16 GB RAM, Ollama running locally.

```sh
ollama serve                                              # or the Ollama app
ollama list                                               # check the model is installed
ollama pull qwen3:4b-instruct-2507-q4_K_M                 # tagger used in testing
cortex-cli local                                          # shows Ollama status and picks
export CORTEXOS_TAGGER_MODEL=qwen3:4b-instruct-2507-q4_K_M
```

`CORTEXOS_TAGGER_MODEL` falls back to `CORTEXOS_OLLAMA_MODEL`, then to nothing (tagging off).
Cloud-suffixed models are rejected. The router model (`qwen2.5-coder:1.5b`) is separate.

## Jev backend (opt-in)

```sh
export CORTEXOS_TAGGER_BACKEND=jev
export TYPESAFE_API_KEY=...          # required; without it Jev is not used
```

Jev receives an 800-character redacted excerpt of each entry plus the tag names and cues, sent to
`api.typesafe.ai`. Any Jev error falls back to the local tagger for the rest of the batch.
Jev was not run live here: no valid key was available. Only the fallback path was exercised
(an invalid key, then Ollama tagged the entries).

## How it works

- Vocabulary: the 128 most-used existing tags. The tagger can only assign those; it never creates tags.
  With no tags in the store, nothing is tagged.
- Write path: when an agent event is written (`log_agent_event`), the entry is tagged if it is the
  next one after the cursor. Tagger errors are ignored and the write still succeeds.
- Backfill: each `cortex_memory` read tags up to 8 entries after the cursor, oldest first. A failing
  backend stops the batch and leaves the cursor where it was, so the next read retries.
- Cursor: setting `cortex_memory.tagged` (entries up to this id have been considered).
- Tags are stored in the normal `entry_tags` table with confidence > 0.5.

## Verified (temp data home, `CORTEXOS_DATA_HOME`)

- `cargo test --lib memory`: 6 passed, including `memory_tagger_failure_keeps_entry_and_cursor`
  and `legacy_memory_is_scoped_ranked_and_bounded`.
- Ollama tagger (qwen3 4b): seeded legacy entries 1-6 and the first handoff (7) were backfilled; cursor
  advanced to 8. Later handoffs were tagged as they were written (9 by the write path).
- Failure: with `CORTEXOS_TAGGER_MODEL=cortexos-missing-tagger` (Ollama 404), claude-haiku run exited 0
  and still returned memory. Entries 10-12 stayed untagged and the cursor stayed at 9.
- Recovery: the next run with the valid tagger tagged 10-12 (`release`), cursor moved to 13.
  Jev with an invalid key failed and fell back to Ollama in that run.
- Two providers, one store:
  - claude-haiku (`--model claude-haiku`): memory "about 88-297 tokens"; answer cited shared memory #1.
  - codex-gpt-5.6-luna (`--model codex-gpt-5.6-luna --reasoning low --json`, default permission
    `acceptEdits`, which maps to Codex `--sandbox workspace-write`): memory "about 181 tokens";
    answered `Use \`<\` when comparing \`expires_at\`.`

## Prompt tokens: old path vs new path

Method: one record snapshot (13 entries, 8 tagged), six tasks, no model calls. Old path = HEAD
`shared_context` (`brief(task, 1200)` plus the latest project handoff, clipped). New path =
`cortex_memory(task, cwd, 1200)`. Tokens are estimated as `chars / 4` (`estimate_tokens`), not
provider tokenizer counts.

| Task | Old tokens | New tokens |
|---|---:|---:|
| auth token expiry check | 260 | 234 |
| release changelog version bump | 268 | 193 |
| why sqlite wal writer mutex | 83 | 74 |
| PDF crash renderer memory | 420 | 296 |
| ollama tagger json schema | 81 | 72 |
| session cookie after password change | 85 | 73 |
| **Total** | **1197** | **942** (-21%) |

This is a small corpus. The saving is on the memory block only, about 20 to 30% of it, and the
block is always capped at `brief_tokens` (1200 bytes). It was not measured as provider-reported
input tokens: the old binary was not built here (disk was low, and the worktree had other teams'
changes).

Provider-reported input tokens for the live runs: claude-haiku 42,633-43,004 per call, codex 18,561.
Almost all of that is agent system and tool overhead, not memory.

Provider-reported cache hits: not recorded separately. `claude_tokens` adds
`cache_read_input_tokens` and `cache_creation_input_tokens` into `tokens_in`, so `cortex_calls`
cannot show cache hits. Cache hits for these runs are therefore unknown.

## Usage audit findings

- The token figure is real. Run #9 used 2,057,617 tokens (shown as 2.1M). It is the sum of its
  calls, and SQLite call #37 matched its totals exactly.
- Most of it is per-call base overhead. Each Claude Code call carried about 42-43k input tokens
  before any memory was added. Shared memory is a few hundred tokens.
- Fixed: `/usage`, `/cost`, and `/stats` counted unverified prompt estimates from failed attempts.
  Legacy rows are kept. Live dashboard snapshots no longer double-count budget spend.
- Still open: a failed call with no final usage has unknown consumption, and nothing is recorded for it.
