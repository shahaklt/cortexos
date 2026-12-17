# cortexOS

A second brain that lives on your own devices. cortexOS keeps a private, local record of what you
write, read, run and use:

- notes and documents
- conversations with coding agents
- browser and shell history
- file activity
- the Google Docs, Sheets and Slides you work on
- app time and five-minute summaries of what was on screen

From that record it learns your routines. It runs at idle priority, so it stays out of the way of
games and everything else, and it shares your record between your devices without any cloud.

Everything stays on your machines. Nothing goes online unless you turn that route on.

## Install on a device

Download the package for the device from the **Build and package** workflow's artifacts (or build
it; see `packaging/<os>/README.md`):

| OS | Package | Notes |
|---|---|---|
| Windows 10 2004+ / 11 | `cortexos-…-windows-x64-setup.exe` | Per-user install, no admin needed |
| Ubuntu 26.04+ / Debian 13+ | `cortexos.deb` | `sudo apt install ./cortexos.deb` |
| macOS 14+ (Apple Silicon) | `cortexos-macos-arm64.dmg` | Window titles need the Screen Recording permission |

Linux: build and install on the machine with `tools/build-linux.sh --deps --install` (see [docs/linux.md](docs/linux.md)).

The Windows installer offers two options, both on by default. On Linux and macOS, the first launch
does both once.

- **Record in the background**: starts `cortexos --default-record --watch-all` at every sign-in,
  at idle priority:
  - focus, idle and clipboard capture
  - browser and shell history
  - coding-agent conversations
  - Documents and Desktop activity
  - Google documents and linked devices, once you set those up

  Undo it with `cortexos background uninstall`.
- **Connect coding agents**: registers the cortexOS MCP server and skill with Claude Code, Claude
  Desktop, Codex, Cursor, VS Code, Windsurf and Gemini. Undo it with `cortexos agent uninstall`.

Pause everything or one source at any time from the Capture panel, or with
`cortexos --default-record --capture-pause [source]`.

## Link your devices

Keep one device always on (the hub) and pair the others to it. They stream to each other directly,
encrypted end to end. See [docs/devices.md](docs/devices.md).

```
hub:     cortexos --default-record --link-pair laptop
laptop:  cortexos --default-record --link-join cx1-XXXXX-… desktop.local
```

With background recording on, the hub serves and the spokes sync on their own from then on.

## Google Docs, Sheets and Slides

This is opt-in. It uses your own Google OAuth client, and its only scope is read-only Drive.
See [docs/google.md](docs/google.md).

## For coding agents

```
cortexos agent find "words"     cortexos agent read 123      cortexos agent recent 20
cortexos agent apps 24          cortexos agent habits        cortexos agent log "what I did"
cortexos mcp                    (stdio MCP server on the default record)
```

Agents can also leave memory for each other: `cortexos agent event <decision|failure|lesson|todo|handoff> "…"`
records a structured event, `cortexos agent handoff <project>` reads the last handoff, and
`cortexos agent health` says whether recording is working (MCP: `log_event`, `handoff`,
`agent_events`, `record_health`).

Skills sync too: a skill downloaded into `~/.claude/skills`, `~/.codex/skills` or `~/.agents/skills` is
stored in cortexOS within two minutes and installed on your other linked devices, with its history
(`cortexos agent skills`, `skill <name>`, `skills-sync`, `skills-remove`; MCP `skills`, `skill`).

The skill in [agents/skills/cortexos/SKILL.md](agents/skills/cortexos/SKILL.md) explains the tools
and their rules.

## Everyday tools

```
cortex setup                    guided first run (asks before turning anything on)
cortex doctor [--fix]           PATH, agents, record health, permissions
cortex today                    recent work, open promises, last handoff
cortex todo add "call Dana" --due +2h     cortex todo list | done <id>
cortex fetch on | fetch <url>   read a web page as text (off until you turn it on)
cortex read <file>              a local document as text
cortex export md <file> --query "harbour"  save matching records to a new file
cortex connect add github | calendar|feed|slack|discord NAME URL|- | folder NAME PATH
cortex connect list | sync | send NAME MESSAGE | remove NAME
cortex devtools repo-map|symbol-search|run-checks|git-overview|related-history <root>
cortex completions zsh          shell completions (zsh, bash, fish)
```

The same tools reach agents over MCP (`repo_map`, `symbol_search`, `run_checks`, `git_overview`,
`related_history`, `todo_add`, `todo_list`, `todo_done`, `fetch_page`, `read_document`,
`export_record`, `connectors`, `connector_add`, `connector_remove`, `connector_sync`,
`connector_send`). Writes, sends and test runs need `user_authorized: true`, which an agent sets
only after the user agreed. Connectors and page fetching are off until the user turns them on.
In cortex-cli, `/todo`, `/connect`, `/today`, `/setup` and `/doctor` do the same.

## Design

[DECISIONS.md](DECISIONS.md) records how and why things work as they do: privacy rules, tiers,
retention, the linking protocol and the low-load measures.

## Talk to your desktop (OpenSky)

`cortex-cli sky say open downloads` or `cortex-cli sky listen` runs a command on your desktop through [OpenSky](https://github.com/saadkamal/opensky), answers a question from your record, or starts a cortex task, and writes each one to the record. A warm session and local speech recognition keep a spoken `scroll down` near 165 ms. Nothing leaves the computer unless you give OpenSky a model. See [docs/sky.md](docs/sky.md).

## Personal settings and token savings (cortex-cli)

- **Profile** (`cortex-cli me`, `/me`): what cortexOS knows about you (for example `stack`, `editor`) goes into the shared brief once, so every agent gets it in the same stable prefix. `me set <key> <value>`, `me forget <key>` (it is not learned again), `me on|off`. Secret-looking values are refused. Stored in `profile.json` beside the record.
- **Reply style** (`cortex-cli terse`, `/terse`): `full` (default, terse, no filler), `lite` (concise, full sentences) or `off`. A project's `.cortex.json` can set `"output_style"` to override it.
- **Lighter prompts**: the shared brief budget follows the task's level (easy tasks get a quarter, standard half, heavy and frontier the full budget); earlier results reach later agents compressed (errors, paths and decisions kept); lines the handoff repeats from the brief are dropped.
- **Savings** (`cortex-cli savings [days] [--json]`, `/savings`): measured provider usage and cache hits are shown in one table; estimated savings (characters / 4, never provider numbers) in another, and never added to measured usage.
- **First run**: the TUI asks two questions (reply style, stack) once. Enter skips each, a `/command` ends them, `cortex-cli setup` asks again in a terminal. Scripts and `--json` runs never wait for an answer.

## Install / update

```sh
curl -fsSL https://raw.githubusercontent.com/shahaklt/cortexos/main/install.sh | sh   # macOS, Linux
irm https://raw.githubusercontent.com/shahaklt/cortexos/main/install.ps1 | iex        # Windows
cortex-cli update          # manual; also runs itself once a day (cortex-cli auto-update off to stop)
```

Releases are built by pushing a `v*` tag (`.github/workflows/release.yml`). Private repo: `gh auth login` first.

## Cloud sync (Cloudflare R2, free plan)

1. In Cloudflare: R2 → create a bucket (e.g. `cortex`), then "Manage R2 API tokens" → create a token with Object Read & Write. Note the account id, access key id and secret.
2. `cortex-cli cloud setup --account <account id> --bucket cortex --key-id <access key id>`; it asks for the secret and an encryption passphrase.
3. Repeat step 2 on each device with the same passphrase. Background recording then syncs every 5 minutes.

`cortex-cli cloud status` shows storage and monthly operations against the free allowance. Large items stay in the bucket until `cloud fetch <name>`.
