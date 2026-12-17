//! `cortex sky`: say or speak a command; it becomes a desktop action (OpenSky), a memory lookup
//! or a cortex task. See `cortexos::cortex::sky` for how the pieces work.

use cortexos::cortex::models::Config;
use cortexos::cortex::sky::{self, Hear, Outcome, Route, SkyConfig, Vad};
use serde_json::{Value, json};
use std::error::Error;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const HELP: &str = "cortex sky: talk to your desktop (OpenSky) and to cortex, fast

  cortex sky start [--no-voice] [--app]  keep OpenSky and local speech recognition warm (--app opens the OpenSky app too)
  cortex sky stop [--app]                stop them
  cortex sky status                      what is installed and running
  cortex sky say <command> [--route desktop|memory|task] [--dry-run] [--json]
                                         run one command: `scroll down`, `open downloads`, `what did I work on yesterday`
  cortex sky listen [--once] [--dry-run] [--json] [--quiet] [--file clip.wav]
                                         hear one command from the microphone and run it; bind this to a hotkey
  cortex sky log [N] [--follow]          what OpenSky did, from the record
  cortex sky bench [N] [--cmd TEXT] [--file clip.wav]
                                         time cold start against the warm daemon (and speech recognition with --file)
  cortex sky set <dir|provider|model|whisper-model|mic|tasks> <value|->

A request goes to the desktop when OpenSky has a built-in command for it (no model, nothing leaves
this computer), to your record when it asks about your past (`what did I ...`, `find my ...`), and
otherwise becomes a cortex task. Start a request with `cortex`, `task`, `recall` or `sky` to choose.";

struct Flags {
    json: bool,
    dry: bool,
    quiet: bool,
    follow: bool,
    no_voice: bool,
    app: bool,
    once: bool,
    route: Option<Route>,
    file: Option<String>,
    cmd: Option<String>,
    words: Vec<String>,
}

fn flags(args: &[String]) -> Result<Flags, Box<dyn Error>> {
    let mut f = Flags { json: false, dry: false, quiet: false, follow: false, no_voice: false, app: false, once: false, route: None, file: None, cmd: None, words: vec![] };
    let mut i = 0;
    while i < args.len() {
        let value = |i: &mut usize| -> Result<String, Box<dyn Error>> {
            *i += 1;
            args.get(*i).cloned().ok_or_else(|| format!("{} needs a value", args[*i - 1]).into())
        };
        match args[i].as_str() {
            "--json" => f.json = true,
            "--dry-run" => f.dry = true,
            "--quiet" => f.quiet = true,
            "--follow" | "-f" => f.follow = true,
            "--no-voice" => f.no_voice = true,
            "--app" => f.app = true,
            "--once" => f.once = true,
            "--route" => {
                let word = value(&mut i)?;
                f.route = Some(Route::parse(&word).ok_or("--route is desktop, memory or task")?);
            }
            "--file" => f.file = Some(value(&mut i)?),
            "--cmd" => f.cmd = Some(value(&mut i)?),
            other => f.words.push(other.to_owned()),
        }
        i += 1;
    }
    Ok(f)
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

fn clock(at: i64) -> String {
    let local = at + cortexos::habits::local_utc_offset_minutes() as i64 * 60;
    let day = local.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", day / 3600, day % 3600 / 60, day % 60)
}

// ---------------------------------------------------------------------------------------------
// The daemon
// ---------------------------------------------------------------------------------------------

fn spawn_daemon(voice: bool) -> Result<(), Box<dyn Error>> {
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe()?;
    let mut command = Command::new(exe);
    command.args(["sky", "serve"]);
    if !voice {
        command.arg("--no-voice");
    }
    // A new session: no controlling terminal, so OpenSky cannot pop an approval prompt into a
    // terminal you are not watching (a model's click or typing is then refused), and Ctrl+C in the
    // terminal that started it does not reach it.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    Ok(())
}

/// The daemon's `ping`, starting it first if it is not running.
fn ensure_daemon(voice: bool) -> Result<Value, Box<dyn Error>> {
    if let Some(ping) = sky::ping() {
        return Ok(ping);
    }
    sky::engine_command(&Config::load()?.sky)?;
    spawn_daemon(voice)?;
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(8) {
        std::thread::sleep(Duration::from_millis(20));
        if let Some(ping) = sky::ping() {
            return Ok(ping);
        }
    }
    Err("OpenSky did not start in 8 s".into())
}

fn app_running() -> bool {
    Command::new("pgrep").args(["-x", "Opensky"]).stdout(Stdio::null()).status().is_ok_and(|s| s.success())
}

fn start(f: &Flags) -> Result<(), Box<dyn Error>> {
    let t = Instant::now();
    let ping = ensure_daemon(!f.no_voice)?;
    if !f.no_voice {
        let _ = sky::request(&json!({"op": "voice"}), |_| {});
    }
    println!("OpenSky session ready in {:.0} ms (pid {})", ms(t), ping["pid"]);
    if f.app {
        match sky::app_path() {
            Some(path) => {
                Command::new("open").arg(&path).status()?;
                println!("opened {} (its own bar: Ctrl+Space)", path.display());
            }
            None => println!("the OpenSky app is not installed: https://github.com/saadkamal/opensky/releases/latest"),
        }
    }
    Ok(())
}

fn stop(f: &Flags) -> Result<(), Box<dyn Error>> {
    match sky::request(&json!({"op": "stop"}), |_| {}) {
        Ok(()) => println!("stopped"),
        Err(_) => println!("was not running"),
    }
    if f.app
        && let Some(path) = sky::app_path()
    {
        let _ = Command::new(path.join("Contents/MacOS/Opensky")).arg("--stop").status();
    }
    Ok(())
}

fn status(config: &Config) -> Result<(), Box<dyn Error>> {
    let sky_config = &config.sky;
    match sky::engine_command(sky_config) {
        Ok(argv) => println!("engine     {}", argv.join(" ")),
        Err(error) => println!("engine     missing: {error}"),
    }
    match sky::ping() {
        Some(p) => {
            println!("session    running (pid {}, up {} s, {} requests, grammar {})", p["pid"], p["uptime_s"], p["requests"], if p["grammar"].as_bool() == Some(true) { "yes" } else { "no" });
            match p["whisper_port"].as_u64() {
                Some(port) => println!("speech     ready on 127.0.0.1:{port}"),
                None if p["voice_starting"].as_bool() == Some(true) => println!("speech     starting"),
                None => println!("speech     not started (cortex sky start)"),
            }
        }
        None => {
            println!("session    stopped (cortex sky start)");
            println!(
                "speech     {}",
                match (sky::which("whisper-server"), sky::whisper_model(sky_config)) {
                    (Some(_), Some(model)) => format!("can start with {}", model.display()),
                    (None, _) => "whisper-server missing: brew install whisper-cpp".into(),
                    (_, None) => "no model: put ggml-base.en.bin in ~/.cache/whisper".into(),
                }
            );
        }
    }
    match sky::app_path() {
        Some(path) => println!("app        {} ({})", path.display(), if app_running() { "open" } else { "closed" }),
        None => println!("app        not installed (only needed for OpenSky's own voice bar)"),
    }
    println!("model      {}", sky_config.provider.as_deref().map_or("none: built-in desktop commands only, nothing leaves this computer".to_owned(), |p| format!("{p} {} (screenshots go to it for requests that need one)", sky_config.model.as_deref().unwrap_or(""))));
    println!("tasks      {} (what a request that is not a desktop action or a question becomes)", sky_config.tasks_mode());
    println!("mic        {}", sky_config.mic.as_deref().unwrap_or("system default"));
    println!("needs      Accessibility (to act), Screen Recording and Microphone for the app that runs cortex: System Settings > Privacy & Security");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// One request
// ---------------------------------------------------------------------------------------------

struct Run<'a> {
    config: &'a Config,
    source: &'static str,
    flags: &'a Flags,
}

fn say_line(f: &Flags, label: &str, text: &str) {
    if !f.json {
        println!("{label:<8} {text}");
    }
}

/// Sends `text` to OpenSky and waits for it. Returns (ok, message, actions).
fn desktop(run: &Run, text: &str) -> Result<(bool, String, Vec<String>), Box<dyn Error>> {
    ensure_daemon(false)?;
    let mut actions: Vec<String> = Vec::new();
    let mut last = (false, "OpenSky gave no answer".to_owned());
    let f = run.flags;
    sky::request(&json!({"op": "say", "text": text}), |v| match v["type"].as_str() {
        Some("action") => {
            let steps: Vec<String> = v["steps"].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default();
            say_line(f, "act", &steps.join(", "));
            actions.extend(steps);
        }
        Some("status") => say_line(f, "status", v["text"].as_str().unwrap_or("")),
        Some("mark") => say_line(f, "mark", v["text"].as_str().unwrap_or("")),
        Some("done") => last = (true, v["text"].as_str().unwrap_or("Done").to_owned()),
        Some("error") => last = (false, explain(v["message"].as_str().unwrap_or("failed"))),
        _ => {}
    })?;
    Ok((last.0, last.1, actions))
}

/// OpenSky's own wording, with what to do about the one error people meet first.
fn explain(message: &str) -> String {
    if message.starts_with("No provider configured") {
        "that needs a model to read the screen, and none is set (cortex sky set provider chatgpt|ollama; screenshots then go to it)".into()
    } else {
        message.to_owned()
    }
}

fn memory(run: &Run, text: &str) -> Result<(bool, String, Vec<String>), Box<dyn Error>> {
    let record = cortexos::Record::open(&cortexos::record_location::default_record_path()?)?;
    let lines = sky::memory_answer(&record, text)?;
    for line in &lines {
        say_line(run.flags, "found", line);
    }
    if lines.is_empty() {
        say_line(run.flags, "found", "nothing in your record matches");
    }
    Ok((!lines.is_empty(), format!("{} matches", lines.len()), vec![]))
}

fn task(run: &Run, text: &str) -> Result<(bool, String, Vec<String>), Box<dyn Error>> {
    let mode = run.config.sky.tasks_mode();
    if mode == "off" {
        return Ok((false, "tasks are off (cortex sky set tasks run)".into(), vec![]));
    }
    let exe = std::env::current_exe()?;
    let mut command = Command::new(exe);
    match mode {
        "todo" => command.args(["todo", "add", text]),
        _ => command.args(["run", text]),
    };
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.spawn()?;
    let what = if mode == "todo" { "added a reminder" } else { "started a cortex task (see: cortex agents)" };
    say_line(run.flags, "task", what);
    Ok((true, what.into(), vec![]))
}

/// Routes and runs one request, then writes it to the record. `since` is when the clock started
/// (for speech: the end of the last spoken word).
fn dispatch(run: &Run, text: &str, since: Instant) -> Result<Option<Outcome>, Box<dyn Error>> {
    let t_route = Instant::now();
    let provider = run.config.sky.provider.is_some();
    let routed = match run.flags.route {
        Some(route) => sky::Routed { route, text: text.to_owned(), reason: "--route" },
        None => {
            // Ask OpenSky's own grammar, so the routing never drifts from what OpenSky can do.
            ensure_daemon(false)?;
            let mut local = None;
            sky::request(&json!({"op": "local", "text": text}), |v| local = v["local"].as_bool())?;
            sky::route(text, local.unwrap_or(false), provider)
        }
    };
    let route_ms = ms(t_route);
    // A mis-heard word or a cough must not start an agent: unnamed speech needs a few words to be a task.
    let too_short = run.source == "voice" && routed.route == Route::Task && routed.reason == "not a desktop action" && routed.text.split_whitespace().count() < 3;
    say_line(run.flags, "heard", &routed.text);
    say_line(run.flags, "route", &format!("{} ({})", routed.route.name(), routed.reason));
    if too_short && !run.flags.dry {
        println!("not a command: too short to be a task (start with \"cortex\" to force it)");
        return Ok(None);
    }
    if run.flags.dry {
        if run.flags.json {
            println!("{}", json!({"route": routed.route.name(), "reason": routed.reason, "text": routed.text, "route_ms": route_ms}));
        }
        return Ok(None);
    }
    let t_act = Instant::now();
    let result = match routed.route {
        Route::Desktop => desktop(run, &routed.text),
        Route::Memory => memory(run, &routed.text),
        Route::Task => task(run, &routed.text),
    };
    let (ok, message, actions) = match result {
        Ok(r) => r,
        Err(error) => (false, error.to_string(), vec![]),
    };
    let act_ms = ms(t_act);
    let outcome = Outcome { route: routed.route, source: run.source, text: routed.text.clone(), ok, message, actions, ms: ms(since) };
    match cortexos::Record::open(&cortexos::record_location::default_record_path()?).map_err(|e| e.to_string()).and_then(|record| sky::log_outcome(&record, &outcome, now())) {
        Ok(_) => {}
        Err(error) => eprintln!("cortex: could not write to the record: {error}"),
    }
    if run.flags.json {
        let mut v = serde_json::to_value(&outcome)?;
        v["reason"] = json!(routed.reason);
        v["route_ms"] = json!(route_ms);
        v["act_ms"] = json!(act_ms);
        println!("{v}");
    } else {
        let verdict = if outcome.ok { "done" } else { "failed" };
        println!("{verdict:<8} {} ({:.0} ms; route {:.0}, act {:.0})", outcome.message, outcome.ms, route_ms, act_ms);
    }
    if !outcome.ok && routed.route == Route::Desktop {
        std::process::exit(1);
    }
    Ok(Some(outcome))
}

// ---------------------------------------------------------------------------------------------
// Hearing
// ---------------------------------------------------------------------------------------------

fn capture(config: &SkyConfig, file: Option<&str>) -> Result<std::process::Child, Box<dyn Error>> {
    let ffmpeg = sky::which("ffmpeg").ok_or("ffmpeg is needed to hear the microphone: brew install ffmpeg")?;
    let mut command = Command::new(ffmpeg);
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    match file {
        Some(path) => command.args(["-re", "-i", path]),
        None => command.args(["-f", "avfoundation", "-i", &format!(":{}", config.mic.as_deref().unwrap_or("default"))]),
    };
    command.args(["-ac", "1", "-ar", "16000", "-f", "s16le", "-"]);
    Ok(command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?)
}

fn whisper_port(timeout: Duration) -> Result<u16, Box<dyn Error>> {
    let _ = sky::request(&json!({"op": "voice"}), |_| {});
    let started = Instant::now();
    while started.elapsed() < timeout {
        if let Some(port) = sky::ping().and_then(|p| p["whisper_port"].as_u64()) {
            return Ok(port as u16);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("speech recognition did not start: needs whisper-server (brew install whisper-cpp) and a model in ~/.cache/whisper; see: cortex sky status".into())
}

fn listen(config: &Config, f: &Flags) -> Result<(), Box<dyn Error>> {
    ensure_daemon(true)?;
    let port = whisper_port(Duration::from_secs(10))?;
    let mut child = capture(&config.sky, f.file.as_deref())?;
    let mut stdout = child.stdout.take().ok_or("no audio stream")?;
    let mut vad = Vad::new(8_000, 15_000);
    let mut pcm: Vec<i16> = Vec::new();
    let mut buffer = [0u8; sky::BLOCK * 2];
    // The transcript of the speech so far, made at the start of a pause, and the block it was made at.
    let mut early: Option<(usize, String)> = None;
    let mut instant: Option<(String, Instant)> = None;
    let mut first = true;
    let mut blocks = 0usize;
    let mut result: Option<(Hear, Instant)> = None;
    let mut quiet_tail = 0;
    loop {
        let read = read_block(&mut stdout, &mut buffer);
        let block: Vec<i16> = if read {
            buffer.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
        } else if f.file.is_some() && quiet_tail < sky::END_QUIET + 2 {
            // The clip ended while still speaking: add the silence a live microphone would give.
            quiet_tail += 1;
            std::thread::sleep(Duration::from_millis(20));
            vec![0; sky::BLOCK]
        } else {
            break;
        };
        if first && read {
            first = false;
            if !f.quiet && f.file.is_none() {
                let _ = Command::new("afplay").arg("/System/Library/Sounds/Pop.aiff").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
            }
            if !f.json {
                eprintln!("listening…");
            }
        }
        pcm.extend_from_slice(&block);
        blocks += 1;
        match vad.push(&block) {
            Hear::Early => {
                // About 30 ms with a warm server: done long before the pause is over.
                let pause_began = Instant::now();
                let from = vad.start.unwrap_or(0).saturating_sub(10) * sky::BLOCK;
                let text = sky::transcribe(port, &pcm[from.min(pcm.len())..])?;
                if config.sky.fast_on() && sky::instant(&text) {
                    instant = Some((text.clone(), pause_began));
                    break;
                }
                early = Some((blocks, text));
            }
            Hear::End | Hear::Timeout => {
                result = Some((if vad.speaking { Hear::End } else { Hear::Timeout }, Instant::now()));
                break;
            }
            _ => {}
        }
    }
    let _ = child.kill();
    let mut error_text = String::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_string(&mut error_text);
    }
    let _ = child.wait();
    if let Some((text, at)) = instant {
        // The last spoken word was EARLY_QUIET blocks ago.
        let since = at.checked_sub(Duration::from_millis(sky::EARLY_QUIET as u64 * 20)).unwrap_or(at);
        say_line(f, "hear", "instant (a safe view command, acted on at the start of the pause)");
        dispatch(&Run { config, source: "voice", flags: f }, &text, since)?;
        return Ok(());
    }
    let Some((hear, t_end)) = result else {
        if first {
            let hint = if error_text.trim().is_empty() { String::new() } else { format!(": {}", error_text.trim().lines().last().unwrap_or("")) };
            return Err(format!("could not open the microphone{hint}. Allow Microphone for your terminal in System Settings > Privacy & Security").into());
        }
        return Err("the audio stream ended before a command".into());
    };
    if hear == Hear::Timeout {
        println!("heard nothing");
        return Ok(());
    }
    // The last spoken word was END_QUIET blocks ago.
    let since = t_end.checked_sub(Duration::from_millis(sky::END_QUIET as u64 * 20)).unwrap_or(t_end);
    let t_hear = Instant::now();
    let transcript = match early {
        Some((at, text)) if blocks - at <= sky::END_QUIET - sky::EARLY_QUIET => text,
        _ => {
            let from = vad.start.unwrap_or(0).saturating_sub(10) * sky::BLOCK;
            sky::transcribe(port, &pcm[from.min(pcm.len())..])?
        }
    };
    let hear_ms = ms(t_hear);
    if transcript.is_empty() {
        println!("heard speech but no words");
        return Ok(());
    }
    if f.json {
        eprintln!("hear {:.0} ms after the pause ({} ms of pause)", hear_ms, sky::END_QUIET * 20);
    } else {
        say_line(f, "hear", &format!("{hear_ms:.0} ms after the pause"));
    }
    let run = Run { config, source: "voice", flags: f };
    dispatch(&run, &transcript, since)?;
    Ok(())
}

/// Reads exactly one block; false at the end of the stream.
fn read_block(stream: &mut impl Read, buffer: &mut [u8]) -> bool {
    let mut filled = 0;
    while filled < buffer.len() {
        match stream.read(&mut buffer[filled..]) {
            Ok(0) | Err(_) => return false,
            Ok(n) => filled += n,
        }
    }
    true
}

// ---------------------------------------------------------------------------------------------
// log, bench, set
// ---------------------------------------------------------------------------------------------

fn log(f: &Flags) -> Result<(), Box<dyn Error>> {
    let record = cortexos::Record::open(&cortexos::record_location::default_record_path()?)?;
    let count: u32 = f.words.first().and_then(|n| n.parse().ok()).unwrap_or(20);
    let mut seen = 0i64;
    let mut empty = true;
    loop {
        for (id, at, text) in sky::recent(&record, count) {
            if id > seen {
                seen = id;
                empty = false;
                println!("{}  {text}", clock(at));
            }
        }
        if !f.follow {
            if empty {
                println!("nothing yet: try `cortex sky say \"label hello\"`");
            }
            return Ok(());
        }
        std::io::stdout().flush()?;
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn stats(label: &str, mut times: Vec<f64>) {
    if times.is_empty() {
        return;
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |p: f64| times[((times.len() - 1) as f64 * p).round() as usize];
    println!("{label:<28} median {:>6.1} ms   p95 {:>6.1}   min {:>6.1}   max {:>6.1}   (n={})", at(0.5), at(0.95), times[0], times[times.len() - 1], times.len());
}

fn bench(config: &Config, f: &Flags) -> Result<(), Box<dyn Error>> {
    let n: usize = f.words.first().and_then(|n| n.parse().ok()).unwrap_or(20).clamp(1, 200);
    let command_text = f.cmd.clone().unwrap_or_else(|| "label cortex bench".into());
    let argv = sky::engine_command(&config.sky)?;
    // Cold: a new opensky-cli process for each command, as without the daemon.
    let mut cold = Vec::new();
    for _ in 0..n.min(10) {
        let t = Instant::now();
        let status = Command::new(&argv[0]).args(&argv[1..]).args(["--json", &command_text]).stdout(Stdio::null()).stderr(Stdio::null()).status()?;
        // OpenSky pauses when you touch the keyboard or mouse during a command; that run is skipped.
        if status.success() {
            cold.push(ms(t));
        }
    }
    // Warm: one request over the socket to the running session.
    ensure_daemon(false)?;
    let mut warm = Vec::new();
    let mut wire = Vec::new();
    for _ in 0..n {
        let t = Instant::now();
        let mut ok = false;
        sky::request(&json!({"op": "say", "text": command_text}), |v| {
            if v["type"] == "done" {
                ok = true;
                wire.push(v["ms"].as_f64().unwrap_or_default());
            }
        })?;
        if ok {
            warm.push(ms(t));
        }
    }
    // Routing question alone.
    let mut route = Vec::new();
    for _ in 0..n {
        let t = Instant::now();
        sky::request(&json!({"op": "local", "text": command_text}), |_| {})?;
        route.push(ms(t));
    }
    if warm.is_empty() {
        return Err(format!("`{command_text}` failed every time in OpenSky (it pauses while you type or move the mouse); try again or use --cmd").into());
    }
    println!("command: {command_text}");
    stats("cold (new process each)", cold);
    stats("warm (cortex sky say)", warm);
    stats("  of which in OpenSky", wire);
    stats("routing question", route);
    if let Some(file) = &f.file {
        let port = whisper_port(Duration::from_secs(10))?;
        let output = Command::new(sky::which("ffmpeg").ok_or("ffmpeg needed")?).args(["-hide_banner", "-loglevel", "error", "-i", file, "-ac", "1", "-ar", "16000", "-f", "s16le", "-"]).output()?;
        let pcm: Vec<i16> = output.stdout.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let mut hear = Vec::new();
        let mut text = String::new();
        for _ in 0..n {
            let t = Instant::now();
            text = sky::transcribe(port, &pcm)?;
            hear.push(ms(t));
        }
        stats(&format!("speech to text ({:.1} s clip)", pcm.len() as f64 / 16_000.0), hear);
        println!("  heard: {text}");
    }
    Ok(())
}

pub fn run(args: &[String], config: &mut Config) -> Result<(), Box<dyn Error>> {
    let f = flags(args.get(1..).unwrap_or(&[]))?;
    match args.first().map(String::as_str) {
        None | Some("help") => println!("{HELP}"),
        Some("serve") => {
            // The background session itself; started by `start`, `say` and `listen`.
            sky::serve(config.sky.clone(), !f.no_voice)?;
        }
        Some("start") => start(&f)?,
        Some("stop") => stop(&f)?,
        Some("status") => status(config)?,
        Some("say") => {
            let text = f.words.join(" ");
            if text.trim().is_empty() {
                return Err("say what? e.g. cortex sky say \"open downloads\"".into());
            }
            dispatch(&Run { config, source: "typed", flags: &f }, &text, Instant::now())?;
        }
        Some("listen") => listen(config, &f)?,
        Some("log") => log(&f)?,
        Some("bench") => bench(config, &f)?,
        Some("set") => {
            let key = f.words.first().ok_or("cortex sky set <key> <value>")?;
            let value = f.words.get(1..).unwrap_or(&[]).join(" ");
            config.sky.set(key, &value)?;
            config.save()?;
            println!("{key} = {}", if value.is_empty() { "-" } else { &value });
        }
        Some(other) => return Err(format!("unknown: sky {other}\n\n{HELP}").into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn flags_are_taken_out_and_the_rest_is_the_request() {
        let f = flags(&args(&["open", "my", "downloads", "--json", "--route", "desktop", "--dry-run"])).unwrap();
        assert_eq!(f.words.join(" "), "open my downloads");
        assert!(f.json && f.dry && !f.quiet);
        assert_eq!(f.route, Some(Route::Desktop));
        assert!(flags(&args(&["--route", "sideways"])).is_err());
        assert!(flags(&args(&["--file"])).is_err(), "a flag with no value is an error");
    }

    #[test]
    fn the_missing_model_error_says_what_to_do() {
        assert!(explain("No provider configured. Set OPENROUTER_API_KEY").contains("cortex sky set provider"));
        assert_eq!(explain("Paused · You took control"), "Paused · You took control");
    }

    #[test]
    fn clock_is_a_time_of_day() {
        let text = clock(1_000_000);
        assert_eq!(text.len(), 8);
        assert_eq!(text.matches(':').count(), 2);
    }
}
