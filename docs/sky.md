# Sky: speak or type a command

`cortex sky` connects cortexOS to [OpenSky](https://github.com/saadkamal/opensky), a desktop agent that opens apps, scrolls, clicks and types. A command, typed or spoken, goes to one of three places and every one is written to the record.

| It is... | It goes to | Example |
| --- | --- | --- |
| a built-in OpenSky command | the desktop, no model, nothing leaves this computer | `scroll down`, `open downloads`, `next tab`, `label Hello` |
| a question about your past | your record, searched locally | `what did I write about the fuel pump`, `find my notes on pricing` |
| anything else | a cortex task (`cortex run`), or a reminder | `refactor the parser module`, `cortex fix the failing test` |

Start a request with `cortex`, `task`, `recall` or `sky` to pick the place yourself. The check for "built-in" is OpenSky's own command parser, so the two never disagree about what it can do.

## Set up

```
git clone https://github.com/saadkamal/opensky ~/opensky && cd ~/opensky && npm ci --ignore-scripts
cortex sky set dir ~/opensky          # only if it is not ~/opensky
brew install whisper-cpp ffmpeg       # for voice; a model in ~/.cache/whisper/ggml-base.en.bin
cortex sky start
cortex sky say open downloads
```

Needs Node.js 24. `cortex sky status` shows what is missing. macOS asks once for Accessibility (to act), Microphone (to listen) and Screen Recording (only if you give OpenSky a model); allow them for the terminal app you run cortex from.

## Commands

```
cortex sky start [--no-voice] [--app]   keep OpenSky and speech recognition warm
cortex sky stop [--app]
cortex sky say <command> [--route desktop|memory|task] [--dry-run] [--json]
cortex sky listen [--dry-run] [--json] [--quiet] [--file clip.wav]
cortex sky log [N] [--follow]            what OpenSky did, from the record
cortex sky bench [N] [--cmd TEXT] [--file clip.wav]
cortex sky set dir|provider|model|whisper-model|mic|tasks|fast <value|->
```

`sky say` starts the session by itself the first time (about 0.7 s); after that a command is a round trip to a running process.

## Voice

`cortex sky listen` opens the microphone, waits for you to speak, and stops when you pause. It plays a short tone when it is ready. Bind it to a key, for example with Raycast, Hammerspoon, skhd or a macOS Shortcut that runs `~/.local/bin/cortex sky listen --quiet`. Nothing listens until you run it, and it stops after one command.

Speech is recognised on this computer by a `whisper-server` that `sky start` keeps loaded, so a short command takes about 30 ms to transcribe instead of 250 ms for a cold `whisper-cli`. Transcription starts 120 ms into the pause, while you may still be going on, the way OpenSky's own app does it. A short list of view commands (`scroll down`, `page up`, `next tab`, `zoom in`, ...) acts right then, without waiting for the rest of the 260 ms pause; if you would rather it never did, `cortex sky set fast off`. A request that is neither a desktop command nor a question needs at least three words to become a task, so a cough or a misheard word cannot start an agent.

OpenSky's own app (`cortex sky start --app`, then Ctrl+Space) has its own voice bar with ChatGPT sign-in, Gemini Live or Ollama. It keeps no log and has no API, so only what goes through `cortex sky` reaches the record. The two do not share a microphone session.

## The record

Each request is stored as an agent event from client `opensky`: how it was given (`typed` or `voice`), where it went, what it did and how long it took. Typed text is never stored, only its length (`type (12 chars)`). Event capture follows your pause setting for agent sources. `cortex sky log -f` follows it live.

## Models and privacy

By default OpenSky runs built-in commands only and nothing leaves this computer. A request that needs to see the screen fails with a message that says so. To allow one, `cortex sky set provider chatgpt` (your Codex sign-in) or `ollama` (local); then screenshots go to that provider, as OpenSky documents. Cortex never handles API keys and starts OpenSky with a clean environment. A model's click or typing needs a prompt on a real terminal, which a background session does not have, so those are refused and nothing is sent.

The session talks over a Unix socket in a private per-user folder (mode 0700), and the speech server listens on 127.0.0.1 only. OpenSky's data stays in OpenSky's own folders.

## Speed

On an M5 Pro, measured with `cortex sky bench`:

- A command to the warm session: `label` 0.2 ms, `scroll` 2 ms, `open downloads` 62 ms. A new `opensky-cli` process for each command costs 90 to 390 ms.
- Speech: about 30 ms to transcribe `scroll down`, 52 ms for a 4 s sentence.
- Spoken `scroll down`, last word to scroll event: about 165 ms for the safe view commands, about 265 ms for other built-in commands (the 260 ms pause is most of that).

OpenSky waits 55 ms after a scroll or key and 220 ms after opening something, so a screenshot after a model's action sees the result. For a built-in command there is no screenshot, so OpenSky's `cortex-local-settle` branch (BuilderJeff/opensky) skips those waits after the last step; `scroll` goes from 57 ms to 2 ms and `open` from 290 ms to 62 ms. Without that branch everything still works, 55 and 220 ms slower.

## Not covered

- Microphone start-up (the first audio after you trigger `listen`) is not measured here; it depends on the device.
- OpenSky's model features cannot call cortex tools: its ChatGPT route tells the model to use only the desktop tool. The memory route above answers those questions before OpenSky is involved.
- Numbered controls and saved workflows need OpenSky's own app.
