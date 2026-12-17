//! OpenSky bridge: spoken or typed commands become desktop actions, memory lookups or cortex tasks.
//!
//! [OpenSky](https://github.com/saadkamal/opensky) is a desktop agent (open apps, click, scroll,
//! type) with its own command line, `opensky-cli`. This module keeps one warm `opensky-cli`
//! session and one warm local Whisper server in a small background daemon, so a command costs a
//! socket round trip instead of a process start. It never talks to a model itself and sends
//! nothing off the machine: a provider is used only if the user sets one for OpenSky.
//!
//! - `route`: which of three places a request goes (desktop, memory, task), decided locally.
//! - `Session`: the long-lived `opensky-cli --json` child; one request in, events out until `done`.
//! - `serve` / `request`: the daemon and its Unix-socket protocol (one JSON line per message).
//! - `vad` / `wav` / `whisper`: end-of-speech detection, WAV framing and the Whisper client.
//! - `log_outcome`: every request is written to the record as an agent event from client `opensky`.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

pub const CLIENT: &str = "opensky";

// ---------------------------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct SkyConfig {
    /// An OpenSky checkout (the folder with `bin/opensky-cli.js`). Falls back to `$OPENSKY_DIR`,
    /// `opensky-cli` on PATH, then `~/opensky`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// `chatgpt` or `ollama` for requests that need a model. Unset: desktop commands only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// A whisper.cpp `ggml-*.bin` file. Falls back to `~/.cache/whisper/ggml-base.en.bin`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whisper_model: Option<String>,
    /// An avfoundation audio device (name or index). Unset: the system default input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic: Option<String>,
    /// What a request that is neither a desktop action nor a memory question becomes: `run`
    /// (a `cortex-cli run` task), `todo` (a reminder) or `off` (say so and do nothing).
    #[serde(default)]
    pub tasks: Option<String>,
    /// Act on a short safe command (`scroll down`) as soon as the pause starts, not when it ends.
    /// On unless set to `off`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast: Option<bool>,
}

impl SkyConfig {
    pub fn fast_on(&self) -> bool {
        self.fast.unwrap_or(true)
    }

    pub fn tasks_mode(&self) -> &str {
        self.tasks.as_deref().unwrap_or("run")
    }

    /// Sets one key; returns an error for an unknown key or value.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        let value = value.trim();
        let value = (!value.is_empty() && value != "-").then(|| value.to_owned());
        match key {
            "dir" => self.dir = value,
            "provider" => {
                if let Some(v) = &value
                    && !matches!(v.as_str(), "chatgpt" | "ollama")
                {
                    return Err("provider is chatgpt or ollama (or - to clear): cortex never handles API keys".into());
                }
                self.provider = value;
            }
            "model" => self.model = value,
            "whisper-model" => self.whisper_model = value,
            "mic" => self.mic = value,
            "fast" => {
                self.fast = match value.as_deref() {
                    None => None,
                    Some("on") => Some(true),
                    Some("off") => Some(false),
                    Some(_) => return Err("fast is on or off".into()),
                };
            }
            "tasks" => {
                if let Some(v) = &value
                    && !matches!(v.as_str(), "run" | "todo" | "off")
                {
                    return Err("tasks is run, todo or off".into());
                }
                self.tasks = value;
            }
            _ => return Err("keys: dir, provider, model, whisper-model, mic, tasks, fast".into()),
        }
        Ok(())
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// The first program called `name` on PATH.
pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(name)).find(|candidate| candidate.is_file())
}

/// The argv that runs `opensky-cli`, or why it cannot.
pub fn engine_command(config: &SkyConfig) -> Result<Vec<String>, String> {
    let setup = "get it with: git clone https://github.com/saadkamal/opensky ~/opensky && cd ~/opensky && npm ci --ignore-scripts   (then: cortex-cli sky set dir ~/opensky)";
    let mut folders: Vec<PathBuf> = Vec::new();
    folders.extend(config.dir.as_deref().map(PathBuf::from));
    folders.extend(std::env::var_os("OPENSKY_DIR").map(PathBuf::from));
    folders.extend(home().map(|h| h.join("opensky")));
    for dir in &folders {
        let script = dir.join("bin").join("opensky-cli.js");
        if script.is_file() {
            if !dir.join("node_modules").join("koffi").is_dir() {
                return Err(format!("{} has no node_modules: run `npm ci --ignore-scripts` there", dir.display()));
            }
            let node = which("node").ok_or("OpenSky needs Node.js 24 (node was not found on PATH)")?;
            // A version manager's per-shell link can disappear; the real binary stays.
            let node = std::fs::canonicalize(&node).unwrap_or(node);
            return Ok(vec![node.display().to_string(), script.display().to_string()]);
        }
    }
    if let Some(cli) = which("opensky-cli") {
        return Ok(vec![cli.display().to_string()]);
    }
    Err(format!("OpenSky is not installed: {setup}"))
}

/// The checkout folder of the engine, if it runs from one.
pub fn engine_dir(config: &SkyConfig) -> Option<PathBuf> {
    let argv = engine_command(config).ok()?;
    let script = PathBuf::from(argv.get(1)?);
    script.parent()?.parent().map(Path::to_path_buf)
}

/// The official macOS app, if installed.
pub fn app_path() -> Option<PathBuf> {
    let mut places = vec![PathBuf::from("/Applications/Opensky.app")];
    places.extend(home().map(|h| h.join("Applications").join("Opensky.app")));
    places.into_iter().find(|p| p.is_dir())
}

/// The whisper.cpp model to load, if one exists.
pub fn whisper_model(config: &SkyConfig) -> Option<PathBuf> {
    let configured = config.whisper_model.as_deref().map(PathBuf::from);
    let default = home().map(|h| h.join(".cache").join("whisper").join("ggml-base.en.bin"));
    configured.into_iter().chain(default).find(|p| p.is_file())
}

/// A copy of the environment OpenSky and Whisper may see: no API keys, tokens or cortex settings.
fn safe_environment(command: &mut Command) {
    command.env_clear();
    for key in ["HOME", "PATH", "TMPDIR", "USER", "LANG", "LC_ALL", "SHELL", "LOGNAME", "CODEX_HOME", "XDG_RUNTIME_DIR", "DISPLAY", "OPENSKY_OLLAMA_PORT"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Routing
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Route {
    /// OpenSky: run on the desktop (a built-in command, or the model OpenSky is set up with).
    Desktop,
    /// Answer from the cortex record, locally.
    Memory,
    /// A cortex task: `cortex-cli run`, or a reminder.
    Task,
}

impl Route {
    pub fn name(self) -> &'static str {
        match self {
            Route::Desktop => "desktop",
            Route::Memory => "memory",
            Route::Task => "task",
        }
    }
    pub fn parse(word: &str) -> Option<Route> {
        match word.to_lowercase().as_str() {
            "desktop" | "sky" | "opensky" => Some(Route::Desktop),
            "memory" | "recall" => Some(Route::Memory),
            "task" | "cortex" | "run" => Some(Route::Task),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Routed {
    pub route: Route,
    /// The request with any routing word removed.
    pub text: String,
    pub reason: &'static str,
}

/// "ask cortex ...", "cortex ...", "task ..." (and "desktop ...", "sky ...", "recall ...") force a route.
fn explicit(text: &str) -> Option<(Route, String)> {
    let text = text.trim().trim_start_matches([',', ' ']);
    for (prefix, route) in [
        ("ask cortex to ", Route::Task),
        ("ask cortex ", Route::Memory),
        ("hey cortex ", Route::Task),
        ("cortex ", Route::Task),
        ("task ", Route::Task),
        ("remember that ", Route::Task),
        ("recall ", Route::Memory),
        ("desktop ", Route::Desktop),
        ("sky ", Route::Desktop),
        ("opensky ", Route::Desktop),
    ] {
        if let Some(head) = text.get(..prefix.len())
            && head.eq_ignore_ascii_case(prefix)
        {
            let rest = text[prefix.len()..].trim_start_matches([',', ':', ' ']).trim();
            if !rest.is_empty() {
                return Some((route, rest.to_owned()));
            }
        }
    }
    None
}

const MEMORY_STARTS: [&str; 16] = [
    "what did i", "what was i", "what have i", "when did i", "where did i", "who did i", "which ",
    "find my", "search my", "show my", "look up my", "what do i know", "what do you know", "did i ",
    "how many times did i", "what happened",
];

const SCREEN_STARTS: [&str; 14] = [
    "click ", "double click ", "right click ", "point ", "highlight ", "drag ", "what does this", "what is on",
    "what's on", "what is this", "read this", "scroll to ", "select the ", "find the ",
];

/// Decides where a request goes. `local` says whether OpenSky itself can run it without a model
/// (ask OpenSky, not a copy of its grammar); `model` says whether OpenSky has a provider set.
pub fn route(text: &str, local: bool, model: bool) -> Routed {
    if let Some((route, text)) = explicit(text) {
        return Routed { route, text, reason: "you named it" };
    }
    let text = text.trim().to_owned();
    let lower = text.to_lowercase();
    if local {
        return Routed { route: Route::Desktop, text, reason: "built-in desktop command" };
    }
    if MEMORY_STARTS.iter().any(|start| lower.starts_with(start)) {
        return Routed { route: Route::Memory, text, reason: "a question about your record" };
    }
    if model && SCREEN_STARTS.iter().any(|start| lower.starts_with(start)) {
        return Routed { route: Route::Desktop, text, reason: "about the screen, OpenSky's model" };
    }
    Routed { route: Route::Task, text, reason: "not a desktop action" }
}

/// Commands that are safe to run the moment a pause starts: they only move the view, never carry
/// text, and a wrong or doubled one is undone by the opposite command. Exact phrases only.
pub fn instant(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    let phrase = lower.trim_matches(|c: char| !c.is_alphanumeric() && c != ' ');
    let phrase = phrase.strip_prefix("please ").unwrap_or(phrase);
    const SAFE: [&str; 19] = [
        "scroll down", "scroll up", "scroll to the top", "scroll to the bottom", "page down", "page up", "next tab", "previous tab",
        "go back", "go forward", "zoom in", "zoom out", "reset zoom", "switch apps", "new tab", "last tab", "a little more", "a bit more",
        "scroll down a bit",
    ];
    SAFE.contains(&phrase)
}

/// Words a speech model invents out of silence or noise. A request that is only these is dropped.
pub fn clean_transcript(raw: &str) -> String {
    let mut out = String::new();
    let mut depth = 0u32;
    for c in raw.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let text = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = text.to_lowercase();
    let bare = lower.trim_matches(|c: char| !c.is_alphanumeric());
    if bare.len() < 2 || matches!(bare, "thank you" | "thanks for watching" | "you" | "bye" | "the end" | "thanks") {
        return String::new();
    }
    text
}

// ---------------------------------------------------------------------------------------------
// OpenSky's events
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Status(String),
    Action(Vec<String>),
    Mark(String),
    Done(String),
    Error(String),
}

/// What an action step is, without any text it types (that can be a password).
fn step_name(step: &Value) -> String {
    let action = step["action"].as_str().unwrap_or("?");
    match action {
        "type" => format!("type({} chars)", step["text"].as_str().map_or(0, |t| t.chars().count())),
        "open" | "press" => format!("{action} {}", step["text"].as_str().unwrap_or("")),
        _ => action.to_owned(),
    }
}

/// Parses one `opensky-cli --json` line.
pub fn parse_event(line: &str) -> Option<Event> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
    match value["type"].as_str()? {
        "status" => Some(Event::Status(text("text"))),
        "action" => Some(Event::Action(value["steps"].as_array().map(|steps| steps.iter().map(step_name).collect()).unwrap_or_default())),
        "mark" => Some(Event::Mark(format!("{} {}", text("action"), text("text")).trim().to_owned())),
        "done" => Some(Event::Done(text("text"))),
        "error" => Some(Event::Error(text("message"))),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// The warm OpenSky session
// ---------------------------------------------------------------------------------------------

pub struct Session {
    child: Child,
    lines: Receiver<String>,
}

fn reader(stdout: impl Read + Send + 'static) -> Receiver<String> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(line) => {
                    if send.send(line).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    receive
}

impl Session {
    pub fn spawn(config: &SkyConfig) -> Result<Session, String> {
        let argv = engine_command(config)?;
        let mut command = Command::new(&argv[0]);
        command.args(&argv[1..]).arg("--json");
        if let Some(provider) = &config.provider {
            command.args(["--provider", provider]);
            if let Some(model) = &config.model {
                command.args(["--model", model]);
            }
        }
        safe_environment(&mut command);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("could not start OpenSky: {error}"))?;
        let lines = reader(child.stdout.take().ok_or("no stdout")?);
        Ok(Session { child, lines })
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Runs one request and calls `on_event` for each event until the final `done` or `error`.
    pub fn run(&mut self, text: &str, timeout: Duration, mut on_event: impl FnMut(&Event)) -> Result<Event, String> {
        while self.lines.try_recv().is_ok() {} // events of a request nobody waited for
        let one_line = text.replace(['\n', '\r'], " ");
        let stdin = self.child.stdin.as_mut().ok_or("OpenSky is not running")?;
        writeln!(stdin, "{}", one_line.trim()).and_then(|_| stdin.flush()).map_err(|e| format!("OpenSky stopped: {e}"))?;
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    let Some(event) = parse_event(&line) else { continue };
                    on_event(&event);
                    if matches!(event, Event::Done(_) | Event::Error(_)) {
                        return Ok(event);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.cancel();
                    return Err(format!("OpenSky did not finish in {} s", timeout.as_secs()));
                }
                Err(RecvTimeoutError::Disconnected) => return Err("OpenSky stopped".into()),
            }
        }
    }

    /// Ctrl+C for the request in progress (OpenSky stops sending input after the step it is on).
    pub fn cancel(&self) {
        interrupt(self.child.id());
    }

    pub fn close(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(unix)]
fn interrupt(pid: u32) {
    unsafe { libc::kill(pid as i32, libc::SIGINT) };
}
#[cfg(not(unix))]
fn interrupt(_pid: u32) {}

/// Asks OpenSky's own grammar whether a request is a built-in command (no model, no screenshot).
pub struct Probe {
    child: Child,
    lines: Receiver<String>,
}

impl Probe {
    pub fn spawn(config: &SkyConfig) -> Result<Probe, String> {
        let dir = engine_dir(config).ok_or("the OpenSky command grammar needs a source checkout (cortex-cli sky set dir <path>)")?;
        let dir = serde_json::to_string(&dir.display().to_string()).map_err(|e| e.to_string())?;
        // `local` is OpenSky's own parser. The follow-ups need the previous scroll, so they are listed.
        let script = format!(
            "const d={dir};const {{local,spoken}}=require(d+'/app/commands');const {{languageCode}}=require(d+'/app/languages');\
             const lang=languageCode();require('readline').createInterface({{input:process.stdin}}).on('line',l=>{{\
             let ok=false;try{{ok=!!local(l,lang)||/^(?:a little more|a bit more|scroll a little more)$/.test(spoken(l))}}catch(e){{}}\
             process.stdout.write(ok?'1\\n':'0\\n')}})"
        );
        let node = which("node").ok_or("node was not found on PATH")?;
        let node = std::fs::canonicalize(&node).unwrap_or(node);
        let mut command = Command::new(node);
        command.args(["-e", &script]);
        safe_environment(&mut command);
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
        let lines = reader(child.stdout.take().ok_or("no stdout")?);
        Ok(Probe { child, lines })
    }

    pub fn is_local(&mut self, text: &str) -> Result<bool, String> {
        let one_line = text.replace(['\n', '\r'], " ");
        let stdin = self.child.stdin.as_mut().ok_or("probe stopped")?;
        writeln!(stdin, "{one_line}").and_then(|_| stdin.flush()).map_err(|e| e.to_string())?;
        match self.lines.recv_timeout(Duration::from_secs(3)) {
            Ok(answer) => Ok(answer.trim() == "1"),
            Err(_) => Err("the OpenSky grammar probe did not answer".into()),
        }
    }

    pub fn close(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------------------------------------------------------------------------------------------
// Whisper
// ---------------------------------------------------------------------------------------------

/// 16 kHz mono signed 16-bit PCM as a WAV file.
pub fn wav(pcm: &[i16]) -> Vec<u8> {
    let data = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + pcm.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&16_000u32.to_le_bytes());
    out.extend_from_slice(&32_000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for sample in pcm {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

fn multipart(boundary: &str, wav: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(wav.len() + 400);
    let field = |body: &mut Vec<u8>, name: &str, value: &str| {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
    };
    field(&mut body, "response_format", "json");
    field(&mut body, "temperature", "0.0");
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
    body.extend_from_slice(wav);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

/// Sends a clip to a local whisper.cpp server and returns the cleaned transcript.
pub fn transcribe(port: u16, pcm: &[i16]) -> Result<String, String> {
    let boundary = "cortexskyboundary7MA4YWxkTrZu0gW";
    let body = multipart(boundary, &wav(pcm));
    let response = ureq::post(&format!("http://127.0.0.1:{port}/inference"))
        .timeout(Duration::from_secs(20))
        .set("Content-Type", &format!("multipart/form-data; boundary={boundary}"))
        .send_bytes(&body)
        .map_err(|e| format!("speech recognition failed: {e}"))?;
    let value: Value = serde_json::from_reader(response.into_reader()).map_err(|e| format!("speech recognition gave no JSON: {e}"))?;
    Ok(clean_transcript(value["text"].as_str().unwrap_or_default()))
}

pub struct WhisperServer {
    child: Child,
    pub port: u16,
}

impl WhisperServer {
    pub fn spawn(config: &SkyConfig) -> Result<WhisperServer, String> {
        let program = which("whisper-server").ok_or("whisper-server not found (brew install whisper-cpp)")?;
        let model = whisper_model(config).ok_or("no Whisper model: put ggml-base.en.bin in ~/.cache/whisper or run: cortex-cli sky set whisper-model <file>")?;
        let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
        let mut command = Command::new(program);
        command.args(["-m", &model.display().to_string(), "--host", "127.0.0.1", "--port", &port.to_string(), "-t", "4", "-sns"]);
        safe_environment(&mut command);
        let child = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
        let mut server = WhisperServer { child, port };
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(10) {
            if std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(100)).is_ok() {
                // One silent clip loads the GPU kernels, so the first real command is not slow.
                let _ = transcribe(port, &vec![0i16; 8000]);
                return Ok(server);
            }
            if matches!(server.child.try_wait(), Ok(Some(_))) {
                return Err("whisper-server exited at start".into());
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        server.close();
        Err("whisper-server did not start in 10 s".into())
    }
    pub fn pid(&self) -> u32 {
        self.child.id()
    }
    pub fn close(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------------------------------------------------------------------------------------------
// Hearing: blocks, end of speech
// ---------------------------------------------------------------------------------------------

/// Samples in one 20 ms block at 16 kHz (the block size OpenSky uses too).
pub const BLOCK: usize = 320;
/// Quiet blocks after speech before transcription may start early (120 ms).
pub const EARLY_QUIET: usize = 6;
/// Quiet blocks that end a command (260 ms).
pub const END_QUIET: usize = 13;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hear {
    /// Nothing worth acting on yet.
    Waiting,
    /// Speech is going on.
    Speaking,
    /// The pause is long enough to start transcribing; keep listening in case speech resumes.
    Early,
    /// The command is over.
    End,
    /// No speech began in time, or the clip is too long.
    Timeout,
}

pub struct Vad {
    voiced_run: usize,
    quiet_run: usize,
    pub speaking: bool,
    /// Index of the first block of the speech (counting from the first block fed).
    pub start: Option<usize>,
    blocks: usize,
    wait_blocks: usize,
    max_blocks: usize,
    /// Blocks since speech began that were voiced; used to ignore clicks.
    voiced_total: usize,
    early_sent: bool,
}

/// Block level (RMS of 16-bit samples) above which a block counts as speech. A MacBook microphone
/// puts speech at 1,500 to 6,000 and a quiet room under 200.
pub const THRESHOLD: f32 = 450.0;

pub fn rms(block: &[i16]) -> f32 {
    if block.is_empty() {
        return 0.0;
    }
    (block.iter().map(|&s| (s as f32) * (s as f32)).sum::<f32>() / block.len() as f32).sqrt()
}

impl Vad {
    pub fn new(wait_ms: usize, max_ms: usize) -> Vad {
        Vad { voiced_run: 0, quiet_run: 0, speaking: false, start: None, blocks: 0, wait_blocks: wait_ms / 20, max_blocks: max_ms / 20, voiced_total: 0, early_sent: false }
    }

    /// Feeds one 20 ms block.
    pub fn push(&mut self, block: &[i16]) -> Hear {
        self.blocks += 1;
        let level = rms(block);
        let voiced = level > THRESHOLD;
        if voiced {
            self.voiced_run += 1;
            self.quiet_run = 0;
            if !self.speaking && self.voiced_run >= 3 {
                self.speaking = true;
                self.start = Some(self.blocks - 3);
            }
            if self.speaking {
                self.voiced_total += 1;
                // Speech went on after a pause: a later pause gets its own Early.
                self.early_sent = false;
            }
        } else {
            self.voiced_run = 0;
            if self.speaking {
                self.quiet_run += 1;
            }
        }
        if self.speaking && self.blocks >= self.max_blocks {
            return Hear::End;
        }
        if !self.speaking {
            return if self.blocks >= self.wait_blocks { Hear::Timeout } else { Hear::Waiting };
        }
        if self.quiet_run >= END_QUIET {
            // A click or a cough is not a command.
            return if self.voiced_total >= 8 { Hear::End } else { Hear::Timeout };
        }
        if self.quiet_run >= EARLY_QUIET && !self.early_sent {
            self.early_sent = true;
            return Hear::Early;
        }
        Hear::Speaking
    }
}

// ---------------------------------------------------------------------------------------------
// The daemon
// ---------------------------------------------------------------------------------------------

#[cfg(unix)]
pub fn runtime_dir() -> Result<PathBuf, String> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let uid = unsafe { libc::getuid() };
    let dir = std::env::temp_dir().join(format!("cortex-sky-{uid}"));
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) => {
            if !meta.is_dir() || meta.uid() != uid {
                return Err(format!("{} is not your own folder; remove it and try again", dir.display()));
            }
            if meta.permissions().mode() & 0o077 != 0 {
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
            }
        }
        Err(_) => {
            std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
        }
    }
    Ok(dir)
}

#[cfg(unix)]
pub fn socket_path() -> Result<PathBuf, String> {
    Ok(runtime_dir()?.join("sky.sock"))
}

#[cfg(unix)]
mod daemon {
    use super::*;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    struct State {
        config: SkyConfig,
        session: Mutex<Option<Session>>,
        probe: Mutex<Option<Probe>>,
        whisper: Mutex<Option<WhisperServer>>,
        started: Instant,
        requests: AtomicU64,
        busy_pid: Mutex<Option<u32>>,
        voice_starting: Mutex<bool>,
    }

    fn reply(stream: &mut UnixStream, value: &Value) -> bool {
        writeln!(stream, "{value}").and_then(|_| stream.flush()).is_ok()
    }

    fn handle(state: &Arc<State>, mut stream: UnixStream) {
        let mut line = String::new();
        if BufReader::new(&stream).read_line(&mut line).is_err() {
            return;
        }
        let Ok(request): Result<Value, _> = serde_json::from_str(line.trim()) else {
            reply(&mut stream, &json!({"type": "error", "message": "bad request"}));
            return;
        };
        let text = request["text"].as_str().unwrap_or_default().to_owned();
        match request["op"].as_str().unwrap_or_default() {
            "ping" => {
                let whisper = state.whisper.lock().unwrap().as_ref().map(|w| w.port);
                let engine = engine_command(&state.config).map(|a| a.join(" ")).unwrap_or_default();
                reply(&mut stream, &json!({"ok": true, "pid": std::process::id(), "uptime_s": state.started.elapsed().as_secs(),
                    "requests": state.requests.load(Ordering::Relaxed), "whisper_port": whisper, "engine": engine,
                    "provider": state.config.provider, "grammar": state.probe.lock().unwrap().is_some(),
                    "voice_starting": *state.voice_starting.lock().unwrap()}));
            }
            "local" => {
                let mut probe = state.probe.lock().unwrap();
                let answer = probe.as_mut().map(|p| p.is_local(&text));
                match answer {
                    Some(Ok(local)) => reply(&mut stream, &json!({"local": local})),
                    Some(Err(error)) => reply(&mut stream, &json!({"error": error})),
                    None => reply(&mut stream, &json!({"error": "no OpenSky grammar (needs a source checkout)"})),
                };
            }
            "cancel" => {
                if let Some(pid) = *state.busy_pid.lock().unwrap() {
                    interrupt(pid);
                }
                reply(&mut stream, &json!({"ok": true}));
            }
            "say" => {
                state.requests.fetch_add(1, Ordering::Relaxed);
                let mut guard = state.session.lock().unwrap();
                if !guard.as_mut().is_some_and(Session::alive) {
                    match Session::spawn(&state.config) {
                        Ok(session) => *guard = Some(session),
                        Err(error) => {
                            reply(&mut stream, &json!({"type": "error", "message": error}));
                            return;
                        }
                    }
                }
                let session = guard.as_mut().unwrap();
                *state.busy_pid.lock().unwrap() = Some(session.pid());
                let started = Instant::now();
                let mut open = true;
                let timeout = Duration::from_secs(if state.config.provider.is_some() { 180 } else { 30 });
                let result = session.run(&text, timeout, |event| {
                    let value = match event {
                        Event::Status(t) => json!({"type": "status", "text": t}),
                        Event::Action(steps) => json!({"type": "action", "steps": steps}),
                        Event::Mark(t) => json!({"type": "mark", "text": t}),
                        Event::Done(_) | Event::Error(_) => return,
                    };
                    open = open && reply(&mut stream, &value);
                });
                *state.busy_pid.lock().unwrap() = None;
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                let last = match result {
                    Ok(Event::Done(t)) => json!({"type": "done", "text": t, "ms": ms}),
                    Ok(Event::Error(t)) => json!({"type": "error", "message": t, "ms": ms}),
                    Ok(_) => json!({"type": "error", "message": "unexpected end", "ms": ms}),
                    Err(error) => json!({"type": "error", "message": error, "ms": ms}),
                };
                reply(&mut stream, &last);
            }
            "voice" => {
                // Start the local speech server in the background; `ping` reports its port when ready.
                let state = state.clone();
                std::thread::spawn(move || start_voice(&state));
                reply(&mut stream, &json!({"ok": true}));
            }
            "stop" => {
                reply(&mut stream, &json!({"ok": true}));
                shutdown(state);
            }
            _ => {
                reply(&mut stream, &json!({"type": "error", "message": "unknown op"}));
            }
        }
    }

    fn start_voice(state: &Arc<State>) {
        let mut starting = state.voice_starting.lock().unwrap();
        if *starting || state.whisper.lock().unwrap().is_some() {
            return;
        }
        *starting = true;
        drop(starting);
        if let Ok(server) = WhisperServer::spawn(&state.config) {
            *state.whisper.lock().unwrap() = Some(server);
        }
        *state.voice_starting.lock().unwrap() = false;
    }

    fn shutdown(state: &Arc<State>) -> ! {
        if let Some(mut session) = state.session.lock().unwrap().take() {
            session.close();
        }
        if let Some(mut probe) = state.probe.lock().unwrap().take() {
            probe.close();
        }
        if let Some(mut whisper) = state.whisper.lock().unwrap().take() {
            whisper.close();
        }
        if let Ok(path) = socket_path() {
            let _ = std::fs::remove_file(path);
        }
        std::process::exit(0);
    }

    /// Runs the daemon in this process until `stop` or SIGTERM/SIGINT.
    pub fn serve(config: SkyConfig, voice: bool) -> Result<(), String> {
        let path = socket_path()?;
        if UnixStream::connect(&path).is_ok() {
            return Err("already running".into());
        }
        let _ = std::fs::remove_file(&path);
        // Signals are taken by one thread so children are always cleaned up.
        let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
        unsafe {
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGTERM);
            libc::sigaddset(&mut set, libc::SIGINT);
            libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        }
        let listener = UnixListener::bind(&path).map_err(|e| format!("cannot listen on {}: {e}", path.display()))?;
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        let session = Session::spawn(&config)?;
        let probe = Probe::spawn(&config).ok();
        let state = Arc::new(State {
            config,
            session: Mutex::new(Some(session)),
            probe: Mutex::new(probe),
            whisper: Mutex::new(None),
            started: Instant::now(),
            requests: AtomicU64::new(0),
            busy_pid: Mutex::new(None),
            voice_starting: Mutex::new(false),
        });
        if voice {
            let state = state.clone();
            std::thread::spawn(move || start_voice(&state));
        }
        let watcher = state.clone();
        std::thread::spawn(move || {
            let mut signal = 0;
            unsafe { libc::sigwait(&set, &mut signal) };
            shutdown(&watcher);
        });
        for stream in listener.incoming().flatten() {
            let state = state.clone();
            std::thread::spawn(move || handle(&state, stream));
        }
        Ok(())
    }

    /// One request to the daemon; `on_line` sees each reply line. `Err` if nothing is listening.
    pub fn request(request: &Value, mut on_line: impl FnMut(&Value)) -> Result<(), String> {
        let mut stream = UnixStream::connect(socket_path()?).map_err(|_| "OpenSky is not started: run `cortex-cli sky start`".to_owned())?;
        writeln!(stream, "{request}").map_err(|e| e.to_string())?;
        for line in BufReader::new(stream).lines() {
            let line = line.map_err(|e| e.to_string())?;
            if let Ok(value) = serde_json::from_str::<Value>(&line) {
                on_line(&value);
            }
        }
        Ok(())
    }

    pub fn ping() -> Option<Value> {
        let mut answer = None;
        request(&json!({"op": "ping"}), |v| answer = Some(v.clone())).ok()?;
        answer
    }
}

#[cfg(unix)]
pub use daemon::{ping, request, serve};

// ---------------------------------------------------------------------------------------------
// Results and the record
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
pub struct Outcome {
    pub route: Route,
    /// `typed` or `voice`.
    pub source: &'static str,
    pub text: String,
    pub ok: bool,
    pub message: String,
    pub actions: Vec<String>,
    pub ms: f64,
}

/// The request as it is written in the record: text typed into the desktop is never stored.
fn shown_request(text: &str) -> String {
    let trimmed = text.trim();
    let lower = trimmed.to_lowercase();
    if let Some(rest) = lower.strip_prefix("type ") {
        return format!("type ({} chars)", rest.trim().chars().count());
    }
    trimmed.chars().take(300).collect()
}

pub fn summary(outcome: &Outcome) -> String {
    let verdict = if outcome.ok { "ok" } else { "failed" };
    let message: String = outcome.message.chars().take(300).collect();
    format!("{} {}: \"{}\" → {} {} ({:.0} ms)", outcome.source, outcome.route.name(), shown_request(&outcome.text), verdict, message, outcome.ms).replace("  ", " ")
}

/// Writes one request and its result to the record as an agent event from `opensky`.
pub fn log_outcome(record: &crate::Record, outcome: &Outcome, now: i64) -> Result<Option<i64>, String> {
    let text = summary(outcome);
    let actions: Vec<&str> = outcome.actions.iter().map(String::as_str).collect();
    let event = crate::agent_memory::Event {
        kind: if outcome.ok { "work" } else { "failure" },
        summary: &text,
        outcome: Some(if outcome.ok { "success" } else { "failure" }),
        files: vec![],
        commands: actions,
        next_steps: None,
        project_path: None,
    };
    record.log_agent_event(CLIENT, &event, now)
}

/// Recent `opensky` events, oldest first: (entry id, time, one-line text).
pub fn recent(record: &crate::Record, limit: u32) -> Vec<(i64, i64, String)> {
    let mut filter = crate::agent_memory::EventFilter::default();
    filter.client = Some(CLIENT);
    filter.limit = limit;
    let mut rows: Vec<(i64, i64, String)> = record
        .agent_events(&filter, true)
        .unwrap_or_default()
        .iter()
        .map(|event| {
            let line = event["text"].as_str().unwrap_or_default().lines().next().unwrap_or_default();
            // The stored text starts with its kind ("work: ...").
            let line = line.split_once(": ").filter(|(kind, _)| crate::agent_memory::KINDS.contains(kind)).map_or(line, |(_, rest)| rest);
            (event["id"].as_i64().unwrap_or_default(), event["at"].as_i64().unwrap_or_default(), line.to_owned())
        })
        .collect();
    rows.sort_by_key(|row| (row.1, row.0));
    rows
}

/// Answers a question from the record: the best matches as one line each. Nothing leaves the Mac.
pub fn memory_answer(record: &crate::Record, question: &str) -> Result<Vec<String>, String> {
    let mut words: Vec<&str> = question
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 2 && !STOP.contains(&w.to_lowercase().as_str()))
        .collect();
    if words.is_empty() {
        return Err("nothing to look up in that".into());
    }
    // Every word must match, so a spoken question is tried whole, then with its longest words.
    words.dedup();
    let mut longest = words.clone();
    longest.sort_by_key(|w| std::cmp::Reverse(w.len()));
    let attempts = [words.clone(), longest.iter().take(2).copied().collect(), longest.iter().take(1).copied().collect()];
    for attempt in attempts {
        let found = crate::mcp::call_tool(record, CLIENT, "find", &json!({"text": attempt.join(" "), "limit": 5}))?;
        let lines: Vec<String> = found["results"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .map(|row| format!("#{} [{}] {}", row["id"], row["source"].as_str().unwrap_or(""), row["preview"].as_str().unwrap_or("").chars().take(160).collect::<String>()))
                    .collect()
            })
            .unwrap_or_default();
        if !lines.is_empty() {
            return Ok(lines);
        }
    }
    Ok(vec![])
}

const STOP: [&str; 24] = [
    "what", "did", "was", "have", "when", "where", "who", "which", "the", "and", "for", "find", "show", "search", "look", "about", "that", "with", "was", "were", "how", "many", "times", "you",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(amplitude: f32, blocks: usize) -> Vec<i16> {
        (0..blocks * BLOCK).map(|i| (amplitude * (i as f32 * 0.3).sin()) as i16).collect()
    }

    fn feed(vad: &mut Vad, pcm: &[i16]) -> Vec<Hear> {
        pcm.chunks(BLOCK).map(|b| vad.push(b)).collect()
    }

    #[test]
    fn explicit_words_pick_the_route_and_are_removed() {
        assert_eq!(explicit("cortex review the parser"), Some((Route::Task, "review the parser".into())));
        assert_eq!(explicit("Ask cortex what did I read today"), Some((Route::Memory, "what did I read today".into())));
        assert_eq!(explicit("ask cortex to fix the build"), Some((Route::Task, "fix the build".into())));
        assert_eq!(explicit("sky scroll down"), Some((Route::Desktop, "scroll down".into())));
        assert_eq!(explicit("cortex"), None, "a routing word alone is not a request");
        assert_eq!(explicit("cortexes are cool"), None);
    }

    #[test]
    fn routes_follow_what_opensky_can_do_locally() {
        assert_eq!(route("scroll down", true, false).route, Route::Desktop);
        assert_eq!(route("what did I work on yesterday", false, false).route, Route::Memory);
        assert_eq!(route("refactor the parser module", false, false).route, Route::Task);
        // a screen request is only the desktop's when OpenSky has a model to read the screen with
        assert_eq!(route("click the save button", false, false).route, Route::Task);
        assert_eq!(route("click the save button", false, true).route, Route::Desktop);
        assert_eq!(route("task scroll down", true, false).route, Route::Task, "naming the route wins");
    }

    #[test]
    fn only_exact_view_commands_run_at_the_start_of_a_pause() {
        assert!(instant("Scroll down."));
        assert!(instant("please go back"));
        assert!(instant("  Zoom in!"));
        assert!(!instant("scroll down 3000"), "an amount may follow the pause");
        assert!(!instant("type scroll down"));
        assert!(!instant("open downloads"));
        assert!(!instant("click"));
        assert!(!instant(""));
    }

    #[test]
    fn transcripts_drop_noise_and_invented_words() {
        assert_eq!(clean_transcript(" Scroll down.\n"), "Scroll down.");
        assert_eq!(clean_transcript("[BLANK_AUDIO]"), "");
        assert_eq!(clean_transcript("(music) Open Downloads (door closes)"), "Open Downloads");
        assert_eq!(clean_transcript("Thank you."), "");
        assert_eq!(clean_transcript(" . "), "");
    }

    #[test]
    fn opensky_events_parse_and_hide_typed_text() {
        assert_eq!(parse_event(r#"{"type":"done","text":"Done"}"#), Some(Event::Done("Done".into())));
        assert_eq!(parse_event(r#"{"type":"error","message":"nope"}"#), Some(Event::Error("nope".into())));
        assert_eq!(parse_event(r#"{"type":"status","text":"Looking…"}"#), Some(Event::Status("Looking…".into())));
        assert_eq!(
            parse_event(r#"{"type":"action","steps":[{"action":"open","text":"downloads"},{"action":"type","text":"hunter2"},{"action":"scroll","dy":200}]}"#),
            Some(Event::Action(vec!["open downloads".into(), "type(7 chars)".into(), "scroll".into()]))
        );
        assert_eq!(parse_event("not json"), None);
        assert_eq!(parse_event(r#"{"type":"surprise"}"#), None);
    }

    #[test]
    fn a_request_is_logged_without_typed_text() {
        let outcome = Outcome { route: Route::Desktop, source: "voice", text: "type my password is hunter2".into(), ok: true, message: "Done".into(), actions: vec!["type(22 chars)".into()], ms: 41.6 };
        let text = summary(&outcome);
        assert!(!text.contains("hunter2"), "{text}");
        assert!(text.starts_with("voice desktop: \"type (22 chars)\" → ok Done (42 ms)"), "{text}");
    }

    #[test]
    fn request_and_result_reach_the_record_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let record = crate::Record::open(&dir.path().join("record.db")).unwrap();
        let good = Outcome { route: Route::Desktop, source: "typed", text: "open downloads".into(), ok: true, message: "Done".into(), actions: vec!["open downloads".into()], ms: 30.0 };
        let bad = Outcome { route: Route::Desktop, source: "voice", text: "click save".into(), ok: false, message: "No provider configured".into(), actions: vec![], ms: 5.0 };
        assert!(log_outcome(&record, &good, 1_000).unwrap().is_some());
        assert!(log_outcome(&record, &bad, 1_001).unwrap().is_some());
        let rows = recent(&record, 10);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].2.contains("open downloads"), "{rows:?}");
        assert!(rows[1].2.contains("failed"), "{rows:?}");
        // a client other than opensky is not mixed in
        record.log_agent_event("claude-code", &crate::agent_memory::Event { kind: "work", summary: "other", outcome: None, files: vec![], commands: vec![], next_steps: None, project_path: None }, 1_002).unwrap();
        assert_eq!(recent(&record, 10).len(), 2);
    }

    #[test]
    fn paused_capture_logs_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let record = crate::Record::open(&dir.path().join("record.db")).unwrap();
        record.set_source_paused("agent", true).unwrap();
        let outcome = Outcome { route: Route::Task, source: "typed", text: "x y".into(), ok: true, message: String::new(), actions: vec![], ms: 1.0 };
        assert_eq!(log_outcome(&record, &outcome, 1).unwrap(), None);
    }

    #[test]
    fn memory_questions_search_the_record() {
        let dir = tempfile::tempdir().unwrap();
        let record = crate::Record::open(&dir.path().join("record.db")).unwrap();
        record.write_user_note("Rocket engine fuel pump design notes", "test").unwrap();
        let found = memory_answer(&record, "what did I write about the rocket fuel pump").unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("Rocket engine"), "{found:?}");
        assert!(memory_answer(&record, "what did I").is_err(), "only filler words");
    }

    #[test]
    fn wav_has_a_valid_header_and_the_samples() {
        let bytes = wav(&[1, -1, 256]);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 36 + 6);
        assert_eq!(&bytes[8..16], b"WAVEfmt ");
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 16_000);
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(bytes.len(), 44 + 6);
        assert_eq!(i16::from_le_bytes(bytes[48..50].try_into().unwrap()), 256);
    }

    #[test]
    fn multipart_wraps_the_clip_between_boundaries() {
        let body = multipart("B", b"CLIP");
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("name=\"file\"; filename=\"speech.wav\""));
        assert!(text.contains("\r\n\r\nCLIP\r\n--B--\r\n"));
    }

    #[test]
    fn end_of_speech_comes_after_thirteen_quiet_blocks_with_an_early_signal_at_six() {
        let mut vad = Vad::new(5_000, 15_000);
        let mut pcm = sine(0.0, 10); // a quiet room
        pcm.extend(sine(4_000.0, 20)); // 400 ms of speech
        pcm.extend(sine(0.0, 20)); // the pause
        let heard = feed(&mut vad, &pcm);
        let early = heard.iter().position(|h| *h == Hear::Early).unwrap();
        let end = heard.iter().position(|h| *h == Hear::End).unwrap();
        assert_eq!(early, 30 + EARLY_QUIET - 1);
        assert_eq!(end, 30 + END_QUIET - 1);
    }

    #[test]
    fn speech_that_resumes_gets_a_new_early_signal_after_the_next_pause() {
        let mut vad = Vad::new(5_000, 15_000);
        let mut pcm = sine(4_000.0, 20);
        pcm.extend(sine(0.0, 8)); // a breath: early fires
        pcm.extend(sine(4_000.0, 10)); // the speaker goes on
        pcm.extend(sine(0.0, 20));
        let heard = feed(&mut vad, &pcm);
        assert!(heard.contains(&Hear::Early));
        let end = heard.iter().position(|h| *h == Hear::End).unwrap();
        assert!(end > 20 + 8 + 10, "the command did not end during the breath: {end}");
        let early: Vec<usize> = heard.iter().enumerate().filter(|(_, h)| **h == Hear::Early).map(|(i, _)| i).collect();
        assert_eq!(early.len(), 2, "each pause gets its own early signal");
        assert_eq!(early[1], end - (END_QUIET - EARLY_QUIET), "the last early clip is the whole command");
    }

    #[test]
    fn silence_times_out_and_a_click_is_not_a_command() {
        let mut vad = Vad::new(1_000, 15_000);
        assert!(feed(&mut vad, &sine(0.0, 60)).contains(&Hear::Timeout));
        let mut vad = Vad::new(5_000, 15_000);
        let mut pcm = sine(5_000.0, 3);
        pcm.extend(sine(0.0, 20));
        assert!(feed(&mut vad, &pcm).contains(&Hear::Timeout), "60 ms of noise is dropped");
    }

    #[test]
    fn a_steady_hum_below_the_threshold_is_not_speech() {
        let mut vad = Vad::new(5_000, 15_000);
        let heard = feed(&mut vad, &sine(400.0, 100));
        assert!(!heard.contains(&Hear::Speaking) && !vad.speaking);
    }

    #[test]
    fn config_keys_are_checked() {
        let mut config = SkyConfig::default();
        config.set("provider", "chatgpt").unwrap();
        assert!(config.set("provider", "openrouter").is_err(), "no API-key providers");
        assert!(config.set("tasks", "sometimes").is_err());
        config.set("tasks", "todo").unwrap();
        assert_eq!(config.tasks_mode(), "todo");
        assert!(config.fast_on());
        config.set("fast", "off").unwrap();
        assert!(!config.fast_on());
        assert!(config.set("fast", "maybe").is_err());
        config.set("provider", "-").unwrap();
        assert_eq!(config.provider, None);
        assert!(config.set("colour", "red").is_err());
    }

    /// A stand-in for `opensky-cli --json`: one request per line, events, then `done`.
    #[cfg(unix)]
    fn fake_engine(dir: &Path) -> SkyConfig {
        let root = dir.join("opensky");
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/koffi")).unwrap();
        std::fs::write(
            root.join("bin/opensky-cli.js"),
            "require('readline').createInterface({input:process.stdin}).on('line',l=>{\
             if(l==='boom'){console.log(JSON.stringify({type:'error',message:'No provider configured'}));return}\
             console.log(JSON.stringify({type:'action',steps:[{action:'label',text:l}]}));\
             console.log(JSON.stringify({type:'done',text:'Done'}))})",
        )
        .unwrap();
        SkyConfig { dir: Some(root.display().to_string()), ..Default::default() }
    }

    #[test]
    #[cfg(unix)]
    fn one_warm_session_answers_many_requests_in_order() {
        if which("node").is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut session = Session::spawn(&fake_engine(dir.path())).unwrap();
        for word in ["one", "two", "three"] {
            let mut seen = Vec::new();
            let last = session.run(word, Duration::from_secs(10), |e| seen.push(e.clone())).unwrap();
            assert_eq!(last, Event::Done("Done".into()));
            assert_eq!(seen[0], Event::Action(vec!["label".into()]));
        }
        assert_eq!(session.run("boom", Duration::from_secs(10), |_| {}).unwrap(), Event::Error("No provider configured".into()));
        assert!(session.alive());
        session.close();
        assert!(!session.alive());
    }

    #[test]
    #[cfg(unix)]
    fn a_request_that_never_finishes_times_out() {
        if which("node").is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let config = fake_engine(dir.path());
        std::fs::write(dir.path().join("opensky/bin/opensky-cli.js"), "setInterval(()=>{},1000)").unwrap();
        let mut session = Session::spawn(&config).unwrap();
        let error = session.run("hang", Duration::from_millis(300), |_| {}).unwrap_err();
        assert!(error.contains("did not finish"), "{error}");
        session.close();
    }

    #[test]
    fn engine_discovery_explains_what_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let none = SkyConfig { dir: Some(dir.path().display().to_string()), ..Default::default() };
        // an empty folder is skipped; with nothing else installed the message says how to get OpenSky
        if let Err(error) = engine_command(&none) {
            assert!(error.contains("opensky") || error.contains("OpenSky"), "{error}");
        }
        std::fs::create_dir_all(dir.path().join("bin")).unwrap();
        std::fs::write(dir.path().join("bin/opensky-cli.js"), "").unwrap();
        let error = engine_command(&none).unwrap_err();
        assert!(error.contains("npm ci"), "{error}");
    }
}
