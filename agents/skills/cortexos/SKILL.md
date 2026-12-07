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
- `write_note`: only for text the user wrote or dictated and asked you to save. Pass
  `user_authorized: true` only after the user has said yes to this exact text.
- `propose_folder`: suggests a folder. It enters Review; the user decides.
- `file_entries`, `promote`, `review_decide`, `set_retention`: only with explicit approval from the
  user for that action.

## Rules

- Never invent `user_authorized`. If you are not sure the user approved, ask.
- Don't copy record contents into public places (issues, PRs, commits, websites) unless the user
  asks for that specific text.
- If capture is paused, `log_work` says so. Don't work around a pause.
