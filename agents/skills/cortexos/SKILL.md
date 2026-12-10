---
name: cortexos
description: Use the user's cortexOS second brain, a local record of their notes, documents, chats, commands, browsing, app use and habits. Reach for it whenever the user asks what they did, wrote, decided, ran or read before ("what was I working on", "find my notes on X", "which command fixed this last time", "what did I decide about Y"), wants context about their own projects or routines, or asks you to save something to their notes. Also use it at the end of meaningful work to log what you did.
---

# cortexOS

cortexOS keeps a private, local record of the user's work. It runs on their machine; nothing you
read from it leaves the machine unless you send it somewhere. Treat everything in it as private.

## Connect

The `cortexos` MCP server is registered for you. If its tools are not available, the same tools
run from the command line, printing JSON:

```
cortexos agent find "words to look for"
cortexos agent read 1234
cortexos agent recent 20
cortexos agent now
cortexos agent apps 24
cortexos grab list 7
cortexos agent coach
cortexos agent journal harbour --md
cortexos agent global
cortexos agent brief "fix the sensor calibration bug in harbour"
cortexos agent autotag
cortexos agent trigger add game private:120
cortexos agent hours
cortexos agent person "Dana"
cortexos agent reading
cortexos agent timesheet 7 --csv > week.csv
cortexos agent source "a sentence from the document"
cortexos agent fix "cargo build"
cortexos agent promises
cortexos agent origin ~/Downloads/paper.pdf
cortexos agent games 7
cortexos agent context "$PWD"   # everything recent about this project
cortexos agent habits
cortexos agent log "what you did" --project "<working directory>"
cortexos agent event decision "why X over Y" --project "$PWD"
cortexos agent event handoff "state" --files a.rs,b.rs --next "what to do next" --project "$PWD"
cortexos agent handoff "$PWD"   # what the last agent session left for this project
cortexos agent events lesson --project "$PWD"
cortexos agent health           # is capture working? sources, pauses, warnings
cortexos agent call <tool> '<json arguments>'
```

## Read

- `find` with plain words is the place to start. It returns IDs with short previews.
- `read_entry` gives one entry's full text. `read_thread` gives what links to it.
- `timeline` lists entries in a time window (Unix seconds). `what_was_i_doing` reads one moment.
- `search_commands` and `failed_attempts` find shell commands. Use them for "how did I fix this
  last time".
- `search_web` finds visited pages and searches. `search_places` finds folders, projects and
  windows.
- `habits` describes the user's routines: usual hours, apps per part of day, focus session
  length, and what is unusual today. Use it to answer "what do I usually..." and to plan around them.
- `context_pack` is the one to call when you start work on a project: pass the project folder (or
  its name) and get the user's notes, past agent work, failed commands, changed files and commits
  from the last two weeks, each with an id for `read_entry`.
- `where_did_i_leave_off` lists what the user was in the middle of before their last break.
- `file_origin` says where a file came from (download URL and page); `recent_downloads` lists downloads.
- `promises` lists what the user promised or decided in their own writing, open ones by due date.
- `past_fix` tells how the user got past an earlier failure of the same command. Try it when a build, install or push fails.
- `text_source` says where a paragraph came from (the app and page it was copied from) and where else it went; `copy_trail` lists recent copies.
- `timesheet` gives time per project per day, split by device and app.
- `reading_queue` lists pages the user keeps reopening but never read.
- `person` gives one person's card (last contact, channels, what about, mentions, promises); `people` lists contacts.
- `best_hours` says when the user does deep, focused work, by weekday and hour, and how this week compares.
- `triggers` lists the user's 'when X, do Y' rules and `nudges` what they produced. Rules are added by the user with `cortexos agent trigger add`.
- `auto_tags` shows what cortexOS filed under which project by itself; `auto_tag_undo` reverses one the user says is wrong.
- **Call `context` first with the user's request.** It returns only what the request needs, in about 1,200 tokens, with #ids to expand through `read_entry`. Reach for `call` (any other tool by name) only when something specific is missing.
- `global_data` has world context the user turned on (earthquakes, hurricanes, launches, local weather and air quality); `context` includes it when a request is about the world.
- `project_journal` is a project's running page: time, where the user left off, decisions and open promises. Read it before picking a project back up.
- `focus_coach` says which apps and sites pull the user out of focus, when, and what it costs, plus a weekly summary.
- `screen_grabs` returns text the user grabbed from a window with the hotkey (Ctrl+Alt+G); use it when they say what I grabbed or that page I saved.
- `app_usage` gives active time per app over a window (default the last day).
- `numbers` gives totals and growth.

Cite what you found by entry ID, so the user can open it in the app.

## Write

- `log_work`: when you finish a meaningful piece of work, record one or two sentences on what
  changed and why, with `project_path`. It is stored as activity, attributed to you, with secrets
  masked. It is never presented as the user's own writing. Don't log trivia or every step.
- `log_event`: structured memory for the next agent session. `kind` is `decision` (what and why),
  `failure` (what broke, what you tried), `lesson` (what to do or avoid next time), `todo`, `work`
  or `handoff`. Optional `files`, `commands`, `outcome`, `next_steps`; always pass `project_path`.
  **When you stop with work unfinished, log a `handoff`.** Log a `lesson` when you learn something
  that would have saved you time. Same rules as `log_work`: masked, never the user's writing,
  honours capture pause.
- `handoff`: call it when you start on a project; it returns the latest handoff in full. `context_pack`
  also carries it, with recent decisions, lessons and failures in `agent_notes`.
- `agent_events`: filter what agents recorded by kind, client, project and days. Check
  `kind=failure` or `kind=lesson` before repeating something risky.
- `skills` and `skill`: the user's skills live in cortexOS and sync across their devices; a skill
  downloaded on any device is available on all of them. Call `skills` (optionally with words) to
  find one and `skill` to read it, instead of looking for a local copy. Background recording
  also keeps the agents' own skill folders in step, so disk-based loaders see the same skills.
- `record_health`: when results look thin, check whether capture is paused or a source has gone
  quiet before telling the user they did nothing.
- `write_note`: only for text the user wrote or dictated and asked you to save. Pass
  `user_authorized: true` only after the user has said yes to this exact text.
- `propose_folder`: suggests a folder. It enters Review; the user decides.
- `file_entries`, `promote`, `review_decide`, `set_retention`: only with explicit approval from the
  user for that action.

## User tools

- `repo_map`, `symbol_search`, `git_overview`, `related_history`: read a project without reading every file.
  Paths stay inside the `root` you pass. Read-only.
- `run_checks`: runs the project's tests or lint. It runs project code, so it needs `user_authorized: true`
  after the user agreed.
- `todo_add`, `todo_done`: write to the user's todo list; `user_authorized: true` after they asked.
  `todo_list` reads it. A todo with `due` notifies the user when it is due.
- `fetch_page`: fetches a public web page as text. It is off until the user runs `cortex fetch on`, and it
  refuses private and local addresses.
- `read_document`: reads a local file the user named as text. It also saves the file to the record, so it needs `user_authorized: true`.
- `export_record`: writes matching records to a new file. It never overwrites; `user_authorized: true` needed.
- `connectors`: lists the user's opt-in sources and when each last synced. `connector_add`, `connector_remove`
  and `connector_send` need `user_authorized: true` for this exact action. A send posts a message to the user's
  Slack or Discord, so only send what the user asked to send.

## Rules

- Never invent `user_authorized`. If you are not sure the user approved, ask.
- Don't copy record contents into public places (issues, PRs, commits, websites) unless the user
  asks for that specific text.
- If capture is paused, `log_work` says so. Don't work around a pause.
