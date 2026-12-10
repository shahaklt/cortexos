//! First run and everyday checks: `cortex setup`, `cortex doctor [--fix]`, `cortex today` and
//! shell completions.
//!
//! Nothing turns on unless a person answers yes in a terminal. When input or output is not a
//! terminal (piped, scripted, CI) every command only reports: it never reads input, never
//! waits, and never changes a config or starts a background process.
//!
//! Text is written to the output as it is produced. The returned String is a closing line for
//! the caller to print (empty when there is nothing more to say).

use crate::agent_kit::{self, Agent, Launch, Paths};
use crate::platform::{self, PlatformReport};
use crate::{Record, background, habits};
use std::env;
use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

/// The `cortex` commands, for shell completions. Descriptions avoid quotes and colons.
pub const COMMANDS: &[(&str, &str)] = &[
    ("setup", "guided first run: background recording, agents, logins, backup"),
    ("doctor", "check PATH, agents, record health and permissions"),
    ("today", "one screen: recent work, open promises, last handoff"),
    ("completions", "print shell completions for zsh, bash or fish"),
    ("connect", "GitHub, calendar, feeds, folders, Slack, Discord or MCP servers, opt-in"),
    ("todo", "todos and reminders that notify when due"),
    ("fetch", "read a web page as text, off unless turned on"),
    ("read", "read a local document as text"),
    ("export", "save matching records as md, json or csv"),
    ("devtools", "repo map, symbol search, project checks, git overview"),
    ("tui", "open the coding-agent terminal UI"),
    ("run", "run one task and print the result"),
    ("route", "show how a prompt would be scored and routed"),
    ("models", "your models, their levels and rates"),
    ("mode", "eco, balanced or max routing"),
    ("budget", "a daily spend cap, or off"),
    ("bias", "make prompts score harder or easier"),
    ("usage", "what every agent used and what routing saved"),
    ("update", "install the newest release"),
    ("auto-update", "what the daily update check does"),
    ("night", "continue unfinished projects while you sleep"),
    ("pilot", "work through a backlog on its own"),
    ("backup", "encrypted copy of your files to an external drive"),
    ("mcp", "serve the cortex tools over MCP"),
    ("phone", "register the MCP server with Claude Code"),
    ("power", "let agents run commands and use the web without asking"),
    ("persist", "tries per task before giving up"),
    ("resume", "continue the last cancelled or crashed run"),
    ("forecast", "spend pace and when the daily budget runs out"),
    ("branches", "spend per git branch"),
    ("local", "local models through Ollama"),
    ("cloud", "encrypted cloud sync of the record"),
    ("config", "where the config lives"),
    ("version", "print the version"),
    ("help", "show the command list"),
];

const USAGE: &str = "cortex setup                 guided first run (asks before turning anything on)
cortex doctor [--fix]        check PATH, agents, record and permissions; --fix repairs after asking
cortex today                 one screen: recent work, open promises, last handoff
cortex completions zsh|bash|fish
                             print shell completions";

/// Which opt-in changes the flow may make. The real one starts background recording; tests
/// use a fake so nothing outside a temp HOME is touched.
pub trait Enable {
    fn turn_on_background(&mut self) -> Result<String, String>;
}

pub struct LiveEnable;

impl Enable for LiveEnable {
    fn turn_on_background(&mut self) -> Result<String, String> {
        let exe = env::current_exe().map_err(|e| e.to_string())?;
        background::install(&exe).map_err(|e| e.to_string())
    }
}

/// What the checks look at outside the record: agent config locations, PATH, the launcher,
/// background state and OS permissions.
pub struct Env {
    pub paths: Paths,
    pub launch: Launch,
    pub path: OsString,
    pub background_on: bool,
    /// None skips the permission checks (tests).
    pub platform: Option<PlatformReport>,
}

impl Env {
    pub fn current() -> io::Result<Self> {
        let record = crate::record_location::default_record_path()?;
        Ok(Self {
            paths: Paths::current()?,
            launch: Launch::current()?,
            path: env::var_os("PATH").unwrap_or_default(),
            background_on: background::installed(),
            platform: Some(platform::platform_report(&record)),
        })
    }
}

pub struct Session<'a> {
    pub env: &'a Env,
    pub enable: &'a mut dyn Enable,
    /// Prompts are shown and answers read only when this is true.
    pub interactive: bool,
    pub input: &'a mut dyn BufRead,
    pub output: &'a mut dyn Write,
    pub now: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Good,
    /// Optional; shown with its next command but not counted as a problem.
    Note,
    Problem,
}

#[derive(Clone, Debug)]
pub struct Check {
    pub level: Level,
    pub name: String,
    pub detail: String,
    pub next: Option<String>,
    /// An agent that `--fix` can connect.
    pub fix: Option<Agent>,
}

impl Check {
    fn new(level: Level, name: impl Into<String>, detail: impl Into<String>, next: Option<String>) -> Self {
        Self { level, name: name.into(), detail: detail.into(), next, fix: None }
    }
}

/// Entry point for the `cortex` binary. Writes to stdout as it goes and returns the closing line.
pub fn cli(record: &Record, args: &[String]) -> Result<String, String> {
    let env = Env::current().map_err(|e| e.to_string())?;
    let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut input = stdin.lock();
    let mut output = stdout.lock();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs() as i64;
    let mut enable = LiveEnable;
    let mut session = Session { env: &env, enable: &mut enable, interactive, input: &mut input, output: &mut output, now };
    run(record, args, &mut session)
}

/// Runs one onboarding command. `args` starts with the command name (`setup`, `doctor`, ...).
pub fn run(record: &Record, args: &[String], s: &mut Session<'_>) -> Result<String, String> {
    match args.first().map(String::as_str) {
        None | Some("help" | "--help" | "-h") => {
            say(s, USAGE)?;
            Ok(String::new())
        }
        Some("setup") => setup(record, s),
        Some("doctor") => {
            let mut fix = false;
            for flag in &args[1..] {
                match flag.as_str() {
                    "--fix" => fix = true,
                    other => return Err(format!("doctor takes only --fix, not {other}")),
                }
            }
            doctor(record, s, fix)
        }
        Some("today") => today(record, s),
        Some("completions") => {
            let script = completions(args.get(1).map(String::as_str).unwrap_or_default())?;
            say(s, &script)?;
            Ok(String::new())
        }
        Some(other) => Err(format!("unknown command {other}; try cortex help")),
    }
}

/// What `run` would print, with no terminal: for the TUI. Never prompts and never changes config.
pub fn capture(record: &Record, args: &[String]) -> Result<String, String> {
    let env = Env::current().map_err(|e| e.to_string())?;
    let mut enable = LiveEnable;
    let mut input = io::empty();
    let mut out: Vec<u8> = Vec::new();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs() as i64;
    let mut session = Session { env: &env, enable: &mut enable, interactive: false, input: &mut input, output: &mut out, now };
    let closing = run(record, args, &mut session)?;
    let mut text = String::from_utf8_lossy(&out).trim_end().to_owned();
    if !closing.is_empty() {
        text.push('\n');
        text.push_str(&closing);
    }
    Ok(text)
}

/// The completion script for `zsh`, `bash` or `fish`.
pub fn completions(shell: &str) -> Result<String, String> {
    let names: Vec<&str> = COMMANDS.iter().map(|(name, _)| *name).collect();
    match shell {
        "zsh" => {
            let items: String = COMMANDS.iter().map(|(name, desc)| format!("        '{name}:{desc}'\n")).collect();
            Ok(ZSH.replace("{ITEMS}", &items))
        }
        "bash" => Ok(BASH.replace("{NAMES}", &names.join(" "))),
        "fish" => {
            let items: String = COMMANDS
                .iter()
                .map(|(name, desc)| format!("complete -c cortex -n '__fish_use_subcommand' -a '{name}' -d '{desc}'\n"))
                .collect();
            Ok(format!("complete -c cortex -f\n{items}{FISH_TAIL}"))
        }
        other => Err(format!("completions needs zsh, bash or fish (got {other:?})")),
    }
}

const ZSH: &str = "#compdef cortex
_cortex() {
    local -a commands
    commands=(
{ITEMS}    )
    if (( CURRENT == 2 )); then
        _describe -t commands 'cortex command' commands
    elif [[ $words[2] == completions ]]; then
        _values 'shell' zsh bash fish
    elif [[ $words[2] == doctor ]]; then
        _values 'option' '--fix[repair what can be fixed, after asking]'
    fi
}
if [[ $funcstack[1] == _cortex ]]; then _cortex \"$@\"; else compdef _cortex cortex; fi
";

const BASH: &str = r#"_cortex() {
    local cur="${COMP_WORDS[COMP_CWORD]}"
    if [ "$COMP_CWORD" -eq 1 ]; then
        COMPREPLY=( $(compgen -W "{NAMES}" -- "$cur") )
    elif [ "${COMP_WORDS[1]}" = completions ]; then
        COMPREPLY=( $(compgen -W "zsh bash fish" -- "$cur") )
    elif [ "${COMP_WORDS[1]}" = doctor ]; then
        COMPREPLY=( $(compgen -W "--fix" -- "$cur") )
    fi
}
complete -F _cortex cortex
"#;

const FISH_TAIL: &str = "complete -c cortex -n '__fish_seen_subcommand_from completions' -a 'zsh bash fish'
complete -c cortex -n '__fish_seen_subcommand_from doctor' -l fix -d 'repair what can be fixed, after asking'
";

/// The doctor checks, in the order they are printed.
pub fn checks(record: &Record, env: &Env, now: i64) -> Vec<Check> {
    let mut out = vec![Check::new(Level::Good, "binary", format!("cortex {}", env!("CARGO_PKG_VERSION")), None)];

    let dir = env.launch.command.parent().map(Path::to_path_buf).unwrap_or_default();
    if env::split_paths(&env.path).any(|p| p == dir) {
        out.push(Check::new(Level::Good, "PATH", format!("{} is on PATH", dir.display()), None));
    } else {
        out.push(Check::new(
            Level::Problem,
            "PATH",
            format!("{} is not on PATH", dir.display()),
            Some(format!("export PATH=\"{}:$PATH\"   (add to your shell profile)", dir.display())),
        ));
    }

    let mut connected_or_installed = 0;
    for outcome in agent_kit::status(&env.paths) {
        let Some(agent) = agent_kit::parse_agents(outcome.agent).ok().and_then(|list| list.first().copied()) else { continue };
        match outcome.status.as_str() {
            "connected" => {
                connected_or_installed += 1;
                out.push(Check::new(Level::Good, format!("agent {}", outcome.agent), "connected", None));
            }
            "not connected" => {
                connected_or_installed += 1;
                let mut check = Check::new(
                    Level::Problem,
                    format!("agent {}", outcome.agent),
                    "installed but not connected to cortexOS",
                    Some(format!("cortexos agent install --only {}", outcome.agent)),
                );
                check.fix = Some(agent);
                out.push(check);
            }
            _ => {}
        }
    }
    if connected_or_installed == 0 {
        out.push(Check::new(
            Level::Note,
            "agent",
            "no coding agent found",
            Some("install one (Claude Code, Codex, Gemini, Cursor, VS Code or Windsurf), then run cortexos agent install".into()),
        ));
    }

    for (cli, next) in [
        ("claude", "install it, then run `claude` once and sign in"),
        ("codex", "install it, then run `codex` once and sign in"),
        ("gemini", "install it, then run `gemini` once and sign in"),
        ("ollama", "install Ollama, then run `ollama pull <model>`"),
    ] {
        if on_path(&env.path, cli) {
            out.push(Check::new(Level::Good, format!("cli {cli}"), "found on PATH", None));
        } else {
            out.push(Check::new(Level::Note, format!("cli {cli}"), "not installed (optional)", Some(next.into())));
        }
    }

    if env.background_on {
        out.push(Check::new(Level::Good, "background", "recording at sign-in", None));
    } else {
        out.push(Check::new(Level::Note, "background", "off; nothing is recorded in the background", Some("cortexos background install".into())));
    }

    match record.health(now) {
        Ok(health) => {
            let warnings: Vec<String> = health["warnings"].as_array().into_iter().flatten().filter_map(|w| w.as_str().map(str::to_owned)).collect();
            if warnings.is_empty() {
                out.push(Check::new(Level::Good, "record", "healthy", None));
            } else {
                out.push(Check::new(Level::Problem, "record", warnings.join(" · "), Some("cortexos agent health".into())));
            }
        }
        Err(error) => out.push(Check::new(Level::Problem, "record", error.to_string(), Some("cortexos agent health".into()))),
    }

    if let Some(report) = &env.platform {
        for permission in &report.permissions {
            let next = permission.settings_uri.filter(|uri| uri.starts_with("x-apple.")).map(|uri| format!("open \"{uri}\""));
            let name = format!("permission {}", permission.label);
            out.push(match permission.state {
                "granted" => Check::new(Level::Good, name, permission.detail.clone(), None),
                "required" => Check::new(Level::Problem, name, permission.detail.clone(), next),
                _ => Check::new(Level::Note, name, permission.detail.clone(), next),
            });
        }
    }
    out
}

fn doctor(record: &Record, s: &mut Session<'_>, fix: bool) -> Result<String, String> {
    let checks = checks(record, s.env, s.now);
    let mut problems = 0;
    for check in &checks {
        let mark = match check.level {
            Level::Good => "✓",
            Level::Note => "·",
            Level::Problem => "!",
        };
        say(s, &format!("{mark} {:<22} {}", check.name, check.detail))?;
        if let (true, Some(next)) = (check.level != Level::Good, &check.next) {
            say(s, &format!("    next: {next}"))?;
        }
        if check.level == Level::Problem {
            problems += 1;
        }
    }

    let mut fixed = 0;
    if fix {
        for check in checks.iter().filter(|c| c.level == Level::Problem) {
            let Some(agent) = check.fix else { continue };
            if !s.interactive {
                say(s, &format!("not changed (no terminal): {}", check.next.as_deref().unwrap_or_default()))?;
                continue;
            }
            if ask(s, &format!("Connect {} to cortexOS now? It adds a cortexOS entry to that agent's settings.", agent.key()))? {
                for outcome in agent_kit::install(&s.env.paths, &s.env.launch, &[agent], false) {
                    say(s, &format!("  {}: {}", outcome.agent, outcome.status))?;
                }
                fixed += 1;
            }
        }
    }

    Ok(match (problems, fixed) {
        (0, _) => "all clear".to_owned(),
        (n, 0) => format!("{n} problem(s); run the next commands above, or cortex doctor --fix"),
        (n, f) => format!("{n} problem(s) found, {f} fixed"),
    })
}

fn setup(record: &Record, s: &mut Session<'_>) -> Result<String, String> {
    say(s, "cortex setup · re-runnable · nothing turns on unless you answer yes")?;
    if !s.interactive {
        say(s, "No terminal here, so nothing is asked or changed. Run `cortex setup` in a terminal to choose.")?;
    }

    say(s, "")?;
    say(s, "1. Background recording")?;
    say(s, "   Records while you work, on this computer only: which apps and windows you use, idle time,")?;
    say(s, "   clipboard, browser and shell history, file changes in Documents and Desktop, and coding-agent")?;
    say(s, "   conversations. It starts at each sign-in. Nothing leaves this computer unless you turn on")?;
    say(s, "   backup or cloud sync (step 4).")?;
    if s.env.background_on {
        say(s, "   status: on")?;
    } else {
        say(s, "   status: off")?;
        if s.interactive {
            if ask(s, "   Turn on background recording?")? {
                let message = s.enable.turn_on_background()?;
                say(s, &format!("   {message}"))?;
            }
        } else {
            say(s, "   to turn on later: cortexos background install")?;
        }
    }

    say(s, "")?;
    say(s, "2. Coding agents")?;
    say(s, "   Connecting adds a cortexOS entry to the agent's own settings (and a skill where it reads skills).")?;
    let outcomes = agent_kit::status(&s.env.paths);
    if outcomes.iter().all(|o| o.status == "not installed") {
        say(s, "   no coding agent found; install one, then run cortexos agent install")?;
    }
    for outcome in outcomes {
        match outcome.status.as_str() {
            "connected" => say(s, &format!("   {}: connected", outcome.agent))?,
            "not connected" => {
                say(s, &format!("   {}: installed, not connected", outcome.agent))?;
                if s.interactive && ask(s, &format!("   Connect {}?", outcome.agent))? {
                    let agent = agent_kit::parse_agents(outcome.agent)?;
                    for result in agent_kit::install(&s.env.paths, &s.env.launch, &agent, false) {
                        say(s, &format!("   {}: {}", result.agent, result.status))?;
                    }
                } else if !s.interactive {
                    say(s, &format!("   to connect later: cortexos agent install --only {}", outcome.agent))?;
                }
            }
            _ => {}
        }
    }

    say(s, "")?;
    say(s, "3. Model logins")?;
    say(s, "   Models run through your own logins, never API keys. Sign in once per agent CLI:")?;
    for (cli, how) in [("claude", "run `claude` and sign in"), ("codex", "run `codex` and sign in"), ("gemini", "run `gemini` and sign in"), ("ollama", "run `ollama pull <model>`")] {
        let state = if on_path(&s.env.path, cli) { how } else { "not installed" };
        say(s, &format!("   {cli}: {state}"))?;
    }

    say(s, "")?;
    say(s, "4. Backup and cloud (both off until you set them up; neither runs by itself)")?;
    let backup = record.backup_status(s.now).map_err(|e| e.to_string())?.configured;
    say(s, &format!("   Backup: encrypted copy of your files to a folder you choose. status: {}", if backup { "on" } else { "off" }))?;
    say(s, "   set up: cortex backup setup <folder>   (asks for a passphrase; it cannot be recovered)")?;
    let cloud = record.cloud_configured();
    say(s, &format!("   Cloud: encrypted sync of the record to a bucket you own. status: {}", if cloud { "on" } else { "off" }))?;
    say(s, "   set up: cortex cloud setup --account <R2 account id> --bucket <name> --key-id <access key id>")?;

    Ok("setup done · re-run cortex setup any time · cortex doctor checks the rest".to_owned())
}

fn today(record: &Record, s: &mut Session<'_>) -> Result<String, String> {
    let offset = habits::local_utc_offset_minutes() * 60;
    let local = s.now + offset;
    let day_start = s.now - local.rem_euclid(86_400);
    let clock = |at: i64| {
        let seconds = at.rem_euclid(86_400);
        format!("{:02}:{:02}", seconds / 3600, seconds % 3600 / 60)
    };
    say(s, &format!("cortex today · {} local", clock(local)))?;

    say(s, "")?;
    say(s, "Recent work")?;
    let day = record.day_summary(day_start, s.now + 1).map_err(|e| e.to_string())?;
    let items = day["items"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        say(s, "  nothing recorded yet today")?;
    }
    for item in items.iter().take(6) {
        say(s, &format!("  {:<9} {}", item["kind"].as_str().unwrap_or_default(), clip(item["label"].as_str().unwrap_or_default(), 70)))?;
    }
    if items.len() > 6 {
        say(s, &format!("  +{} more", items.len() - 6))?;
    }

    if let Some(card) = record.resume(s.now, 30 * 60).map_err(|e| e.to_string())? {
        let since = card["break_start"].as_i64().unwrap_or(s.now);
        let minutes = card["away_seconds"].as_i64().unwrap_or_default() / 60;
        say(s, "")?;
        say(s, &format!("Where you left off · away {minutes} min from {}", clock(since + offset)))?;
        for item in card["items"].as_array().into_iter().flatten().take(3) {
            say(s, &format!("  {:<9} {}", item["kind"].as_str().unwrap_or_default(), clip(item["label"].as_str().unwrap_or_default(), 70)))?;
        }
    }

    say(s, "")?;
    say(s, "Open promises")?;
    let promises = record.commitments("open", "promise", s.now, 5).map_err(|e| e.to_string())?;
    if promises.is_empty() {
        say(s, "  none")?;
    }
    for promise in promises {
        let overdue = if promise.overdue { " (overdue)" } else { "" };
        say(s, &format!("  {}{overdue}", clip(&promise.text, 90)))?;
    }

    say(s, "")?;
    say(s, "Last handoff")?;
    match record.latest_handoff(None).map_err(|e| e.to_string())? {
        Some(handoff) => say(s, &format!("  {}", clip(handoff["text"].as_str().unwrap_or_default().lines().next().unwrap_or_default(), 160)))?,
        None => say(s, "  none yet")?,
    }
    Ok(String::new())
}

fn on_path(path: &OsStr, program: &str) -> bool {
    env::split_paths(path).any(|dir| dir.join(program).is_file())
}

/// Collapses whitespace and shortens to `limit` characters, marking the cut with "...".
fn clip(text: &str, limit: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= limit {
        flat
    } else {
        let head: String = flat.chars().take(limit.saturating_sub(3)).collect();
        format!("{head}...")
    }
}

fn say(s: &mut Session<'_>, text: &str) -> Result<(), String> {
    writeln!(s.output, "{text}").map_err(|e| e.to_string())
}

/// A yes/no question. Never asks and never reads when there is no terminal, and a closed input
/// counts as no.
fn ask(s: &mut Session<'_>, question: &str) -> Result<bool, String> {
    if !s.interactive {
        return Ok(false);
    }
    write!(s.output, "{question} [y/N] ").and_then(|()| s.output.flush()).map_err(|e| e.to_string())?;
    let mut line = String::new();
    s.input.read_line(&mut line).map_err(|e| e.to_string())?;
    Ok(matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const NOW: i64 = 1_796_600_000;

    #[derive(Default)]
    struct FakeEnable {
        turned_on: u32,
    }

    impl Enable for FakeEnable {
        fn turn_on_background(&mut self) -> Result<String, String> {
            self.turned_on += 1;
            Ok("background recording on".into())
        }
    }

    /// A temp HOME with (optionally) Claude Code installed but not connected.
    struct Fixture {
        _dir: tempfile::TempDir,
        record: Record,
        env: Env,
    }

    impl Fixture {
        fn new(claude_installed: bool) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path().join("home");
            if claude_installed {
                fs::create_dir_all(home.join(".claude")).unwrap();
            } else {
                fs::create_dir_all(&home).unwrap();
            }
            let record = Record::open(&dir.path().join("record.db")).unwrap();
            let env = Env {
                paths: Paths { home: home.clone(), app_data: dir.path().join("app"), use_cli: false },
                launch: Launch { command: PathBuf::from("/opt/cortex/bin/cortex"), args: vec!["--mcp".into()] },
                path: OsString::from("/nonexistent-bin"),
                background_on: false,
                platform: None,
            };
            Self { _dir: dir, record, env }
        }

        fn claude_config(&self) -> PathBuf {
            self.env.paths.home.join(".claude.json")
        }

        fn run(&self, args: &[&str], interactive: bool, answers: &str, enable: &mut FakeEnable) -> (Result<String, String>, String) {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            let mut input = answers.as_bytes();
            let mut output = Vec::new();
            let result = {
                let mut session = Session { env: &self.env, enable, interactive, input: &mut input, output: &mut output, now: NOW };
                run(&self.record, &args, &mut session)
            };
            (result, String::from_utf8(output).unwrap())
        }
    }

    #[test]
    fn setup_without_terminal_asks_nothing_and_changes_nothing() {
        let fixture = Fixture::new(true);
        let mut enable = FakeEnable::default();
        let (result, out) = fixture.run(&["setup"], false, "y\ny\n", &mut enable);
        assert!(result.is_ok());
        assert_eq!(enable.turned_on, 0);
        assert!(!fixture.claude_config().exists());
        assert!(out.contains("No terminal"));
        assert!(out.contains("status: off"));
        assert!(out.contains("to connect later: cortexos agent install --only claude-code"));
    }

    #[test]
    fn setup_with_yes_turns_on_background_and_connects_agent() {
        let fixture = Fixture::new(true);
        let mut enable = FakeEnable::default();
        let (result, out) = fixture.run(&["setup"], true, "y\ny\n", &mut enable);
        assert!(result.is_ok());
        assert_eq!(enable.turned_on, 1);
        let config = fs::read_to_string(fixture.claude_config()).unwrap();
        assert!(config.contains("cortexos"), "{config}");
        assert!(out.contains("Turn on background recording?"));
    }

    #[test]
    fn setup_with_no_changes_nothing() {
        let fixture = Fixture::new(true);
        let mut enable = FakeEnable::default();
        let (result, _) = fixture.run(&["setup"], true, "n\nn\n", &mut enable);
        assert!(result.is_ok());
        assert_eq!(enable.turned_on, 0);
        assert!(!fixture.claude_config().exists());
    }

    #[test]
    fn doctor_fix_without_terminal_only_reports_the_command() {
        let fixture = Fixture::new(true);
        let mut enable = FakeEnable::default();
        let (result, out) = fixture.run(&["doctor", "--fix"], false, "y\n", &mut enable);
        assert!(result.is_ok());
        assert!(out.contains("cortexos agent install --only claude-code"), "{out}");
        assert!(out.contains("not on PATH"));
        assert!(out.contains("not changed (no terminal)"));
        assert!(!fixture.claude_config().exists());
    }

    #[test]
    fn doctor_fix_with_yes_connects_the_agent() {
        let fixture = Fixture::new(true);
        let mut enable = FakeEnable::default();
        let (result, _) = fixture.run(&["doctor", "--fix"], true, "y\n", &mut enable);
        assert!(result.unwrap().contains("1 fixed"));
        assert!(fixture.claude_config().exists());
    }

    #[test]
    fn doctor_reports_missing_agent_without_fix() {
        let fixture = Fixture::new(false);
        let mut enable = FakeEnable::default();
        let (result, out) = fixture.run(&["doctor"], true, "", &mut enable);
        assert!(result.unwrap().contains("problem"));
        assert!(out.contains("no coding agent found"));
        assert!(!fixture.claude_config().exists());
    }

    #[test]
    fn today_on_empty_record_shows_every_section() {
        let fixture = Fixture::new(false);
        let mut enable = FakeEnable::default();
        let (result, out) = fixture.run(&["today"], false, "", &mut enable);
        assert!(result.is_ok());
        for heading in ["Recent work", "Open promises", "Last handoff"] {
            assert!(out.contains(heading), "{out}");
        }
        assert!(out.contains("nothing recorded yet today"));
        assert!(out.contains("none yet"));
    }

    #[test]
    fn completions_name_every_command_for_each_shell() {
        for shell in ["zsh", "bash", "fish"] {
            let script = completions(shell).unwrap();
            for (name, _) in COMMANDS {
                assert!(script.contains(name), "{shell} misses {name}");
            }
        }
        assert!(completions("powershell").is_err());
    }

    #[test]
    fn bad_arguments_are_errors() {
        let fixture = Fixture::new(false);
        let mut enable = FakeEnable::default();
        assert!(fixture.run(&["doctor", "--yes"], false, "", &mut enable).0.is_err());
        assert!(fixture.run(&["nope"], false, "", &mut enable).0.is_err());
    }

    #[test]
    fn clip_shortens_and_collapses_whitespace() {
        assert_eq!(clip("a  b\n c", 10), "a b c");
        assert_eq!(clip("abcdefghij", 6), "abc...");
    }
}
