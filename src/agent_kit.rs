//! Connects cortexOS to the coding agents installed for this user: registers the MCP server in
//! each agent's own configuration and installs a skill that tells the agent how to use it.
//!
//! Only per-user configuration is touched, never system-wide files, and nothing needs elevation.
//! Before a file is first changed, a copy is kept next to it (`*.cortexos-backup`). A file that
//! does not parse is reported and left alone. `uninstall` removes exactly what `install` added.

use serde_json::{Map, Value, json};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

const SERVER: &str = "cortexos";
const SKILL: &str = include_str!("../agents/skills/cortexos/SKILL.md");
const MARKER: &str = "<!-- installed by cortexos agent install -->";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Agent {
    ClaudeCode,
    ClaudeDesktop,
    Codex,
    Cursor,
    VsCode,
    Windsurf,
    Gemini,
}

impl Agent {
    pub const ALL: [Agent; 7] = [
        Agent::ClaudeCode,
        Agent::ClaudeDesktop,
        Agent::Codex,
        Agent::Cursor,
        Agent::VsCode,
        Agent::Windsurf,
        Agent::Gemini,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Agent::ClaudeCode => "claude-code",
            Agent::ClaudeDesktop => "claude-desktop",
            Agent::Codex => "codex",
            Agent::Cursor => "cursor",
            Agent::VsCode => "vscode",
            Agent::Windsurf => "windsurf",
            Agent::Gemini => "gemini",
        }
    }
}

/// Where each agent keeps its per-user settings, relative to a home and app-data root.
pub struct Paths {
    pub home: PathBuf,
    /// %APPDATA% on Windows, ~/Library/Application Support on macOS, ~/.config on Linux.
    pub app_data: PathBuf,
    /// Whether agents' own command lines may be used (only for the real user, never in tests).
    pub use_cli: bool,
}

impl Paths {
    pub fn current() -> io::Result<Self> {
        let home = env::var_os("USERPROFILE")
            .filter(|_| cfg!(windows))
            .or_else(|| env::var_os("HOME"))
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No home directory"))?;
        let app_data = if cfg!(windows) {
            env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData").join("Roaming"))
        } else if cfg!(target_os = "macos") {
            home.join("Library").join("Application Support")
        } else {
            env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"))
        };
        Ok(Paths { home, app_data, use_cli: true })
    }

    /// The directory whose presence means the agent is installed.
    pub(crate) fn detect(&self, agent: Agent) -> PathBuf {
        match agent {
            Agent::ClaudeCode => self.home.join(".claude"),
            Agent::ClaudeDesktop => self.app_data.join("Claude"),
            Agent::Codex => self.home.join(".codex"),
            Agent::Cursor => self.home.join(".cursor"),
            Agent::VsCode => self.app_data.join("Code").join("User"),
            Agent::Windsurf => self.home.join(".codeium").join("windsurf"),
            Agent::Gemini => self.home.join(".gemini"),
        }
    }

    pub(crate) fn config(&self, agent: Agent) -> PathBuf {
        match agent {
            Agent::ClaudeCode => self.home.join(".claude.json"),
            Agent::ClaudeDesktop => self.app_data.join("Claude").join("claude_desktop_config.json"),
            Agent::Codex => self.home.join(".codex").join("config.toml"),
            Agent::Cursor => self.home.join(".cursor").join("mcp.json"),
            Agent::VsCode => self.app_data.join("Code").join("User").join("mcp.json"),
            Agent::Windsurf => self.home.join(".codeium").join("windsurf").join("mcp_config.json"),
            Agent::Gemini => self.home.join(".gemini").join("settings.json"),
        }
    }

    /// Agents that read skills: Claude Code and Codex.
    fn skill_dir(&self, agent: Agent) -> Option<PathBuf> {
        match agent {
            Agent::ClaudeCode => Some(self.home.join(".claude").join("skills").join("cortexos")),
            Agent::Codex => Some(self.home.join(".codex").join("skills").join("cortexos")),
            _ => None,
        }
    }
}

/// How an agent launches the server.
pub struct Launch {
    pub command: PathBuf,
    pub args: Vec<String>,
}

impl Launch {
    pub fn current() -> io::Result<Self> {
        Ok(Launch {
            command: env::current_exe()?,
            args: vec!["--default-record".into(), "--mcp".into(), "lean".into()],
        })
    }

    fn json(&self) -> Value {
        json!({"command": self.command.to_string_lossy(), "args": self.args})
    }
}

#[derive(Debug, serde::Serialize)]
pub struct Outcome {
    pub agent: &'static str,
    pub status: String,
    pub path: Option<String>,
}

pub fn status(paths: &Paths) -> Vec<Outcome> {
    Agent::ALL
        .iter()
        .map(|&agent| {
            let config = paths.config(agent);
            let status = if !paths.detect(agent).exists() {
                "not installed".to_string()
            } else if registered(&config, agent) {
                "connected".to_string()
            } else {
                "not connected".to_string()
            };
            Outcome { agent: agent.key(), status, path: Some(config.display().to_string()) }
        })
        .collect()
}

pub fn install(paths: &Paths, launch: &Launch, only: &[Agent], dry_run: bool) -> Vec<Outcome> {
    run(paths, only, |agent| {
        if dry_run {
            return Ok("would connect".into());
        }
        if agent == Agent::ClaudeCode && paths.use_cli && claude_cli(&["mcp", "add-json", "--scope", "user", SERVER, &launch.json().to_string()]) {
            install_skill(paths, agent)?;
            return Ok("connected (claude mcp add-json)".into());
        }
        let config = paths.config(agent);
        backup_once(&config)?;
        if agent == Agent::Codex {
            write_codex(&config, Some(launch))?;
        } else {
            edit_json(&config, agent, Some(launch))?;
        }
        install_skill(paths, agent)?;
        Ok("connected".into())
    })
}

pub fn uninstall(paths: &Paths, only: &[Agent], dry_run: bool) -> Vec<Outcome> {
    run(paths, only, |agent| {
        if dry_run {
            return Ok("would disconnect".into());
        }
        if agent == Agent::ClaudeCode && paths.use_cli {
            claude_cli(&["mcp", "remove", "--scope", "user", SERVER]);
        }
        let config = paths.config(agent);
        if config.exists() {
            if agent == Agent::Codex {
                write_codex(&config, None)?;
            } else {
                edit_json(&config, agent, None)?;
            }
        }
        if let Some(dir) = paths.skill_dir(agent) {
            // Only a skill this tool wrote is removed.
            let file = dir.join("SKILL.md");
            if fs::read_to_string(&file).is_ok_and(|text| text.contains(MARKER)) {
                fs::remove_dir_all(&dir)?;
            }
        }
        Ok("disconnected".into())
    })
}

fn run(paths: &Paths, only: &[Agent], mut action: impl FnMut(Agent) -> io::Result<String>) -> Vec<Outcome> {
    Agent::ALL
        .iter()
        .filter(|agent| only.is_empty() || only.contains(agent))
        .map(|&agent| {
            let path = Some(paths.config(agent).display().to_string());
            let status = if !paths.detect(agent).exists() {
                "skipped: not installed".to_string()
            } else {
                action(agent).unwrap_or_else(|error| format!("failed: {error}"))
            };
            Outcome { agent: agent.key(), status, path }
        })
        .collect()
}

fn claude_cli(args: &[&str]) -> bool {
    let program = if cfg!(windows) { "claude.cmd" } else { "claude" };
    [program, "claude"].iter().any(|program| {
        Command::new(program)
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    })
}

pub(crate) fn backup_once(config: &Path) -> io::Result<()> {
    let backup = PathBuf::from(format!("{}.cortexos-backup", config.display()));
    if config.exists() && !backup.exists() {
        fs::copy(config, backup)?;
    }
    Ok(())
}

fn registered(config: &Path, agent: Agent) -> bool {
    let Ok(text) = fs::read_to_string(config) else { return false };
    if agent == Agent::Codex {
        return text.contains("[mcp_servers.cortexos]");
    }
    let Ok(value) = serde_json::from_str::<Value>(&text) else { return false };
    value[servers_key(agent)][SERVER].is_object()
}

pub(crate) fn servers_key(agent: Agent) -> &'static str {
    if agent == Agent::VsCode { "servers" } else { "mcpServers" }
}

/// Adds or removes the server in a JSON settings file, keeping every other setting as it was.
fn edit_json(config: &Path, agent: Agent, launch: Option<&Launch>) -> io::Result<()> {
    let text = match fs::read_to_string(config) {
        Ok(text) if !text.trim().is_empty() => text,
        Ok(_) => "{}".into(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => "{}".into(),
        Err(error) => return Err(error),
    };
    let mut root: Map<String, Value> = serde_json::from_str(&text).map_err(|error| {
        io::Error::new(io::ErrorKind::InvalidData, format!("left unchanged, not plain JSON ({error})"))
    })?;
    let key = servers_key(agent);
    let servers = root.entry(key).or_insert_with(|| Value::Object(Map::new()));
    let Some(servers) = servers.as_object_mut() else {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("left unchanged, {key} is not an object")));
    };
    match launch {
        Some(launch) => {
            let mut entry = launch.json();
            if agent == Agent::VsCode {
                entry["type"] = json!("stdio");
            }
            servers.insert(SERVER.into(), entry);
        }
        None => {
            servers.remove(SERVER);
        }
    }
    if let Some(parent) = config.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut out = serde_json::to_string_pretty(&Value::Object(root))?;
    out.push('\n');
    write_atomically(config, &out)
}

/// Codex reads TOML. The cortexOS table is replaced or removed as a block of lines, so comments
/// and formatting elsewhere in the file survive.
fn write_codex(config: &Path, launch: Option<&Launch>) -> io::Result<()> {
    let text = fs::read_to_string(config).unwrap_or_default();
    let mut kept = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let header = line.trim_start();
        if header.starts_with('[') {
            inside = header.starts_with("[mcp_servers.cortexos]") || header.starts_with("[mcp_servers.cortexos.");
        }
        if !inside {
            kept.push(line);
        }
    }
    while kept.last().is_some_and(|line| line.trim().is_empty()) {
        kept.pop();
    }
    let mut out = kept.join("\n");
    if let Some(launch) = launch {
        // TOML literal strings ('...') take Windows paths without escaping.
        let args: Vec<String> = launch.args.iter().map(|arg| format!("'{arg}'")).collect();
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&format!(
            "[mcp_servers.cortexos]\ncommand = '{}'\nargs = [{}]",
            launch.command.display(),
            args.join(", ")
        ));
    }
    out.push('\n');
    if let Some(parent) = config.parent() {
        fs::create_dir_all(parent)?;
    }
    write_atomically(config, &out)
}

fn install_skill(paths: &Paths, agent: Agent) -> io::Result<()> {
    let Some(dir) = paths.skill_dir(agent) else { return Ok(()) };
    fs::create_dir_all(&dir)?;
    let text = match SKILL.find("\n---\n") {
        // After the front matter, so the skill's header stays first.
        Some(end) => format!("{}\n---\n{MARKER}\n{}", &SKILL[..end], &SKILL[end + 5..]),
        None => format!("{MARKER}\n{SKILL}"),
    };
    write_atomically(&dir.join("SKILL.md"), &text)
}

pub(crate) fn write_atomically(path: &Path, text: &str) -> io::Result<()> {
    let temporary = PathBuf::from(format!("{}.cortexos-tmp", path.display()));
    // The replacement keeps the file's permissions (agent configs can hold credentials); a new
    // file is private. They are set before the content is written.
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary)?;
    if let Ok(existing) = fs::metadata(path) {
        file.set_permissions(existing.permissions())?;
    }
    io::Write::write_all(&mut file, text.as_bytes())?;
    drop(file);
    fs::rename(&temporary, path)
}

pub fn parse_agents(list: &str) -> Result<Vec<Agent>, String> {
    list.split(',')
        .filter(|key| !key.is_empty())
        .map(|key| {
            Agent::ALL
                .into_iter()
                .find(|agent| agent.key() == key)
                .ok_or_else(|| format!("Unknown agent {key}; expected one of claude-code, claude-desktop, codex, cursor, vscode, windsurf, gemini"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, Paths, Launch) {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths { home: root.path().join("home"), app_data: root.path().join("appdata"), use_cli: false };
        let launch = Launch { command: PathBuf::from(r"C:\Program Files\cortexos\cortexos.exe"), args: vec!["--default-record".into(), "--mcp".into(), "lean".into()] };
        (root, paths, launch)
    }

    #[test]
    fn connects_only_installed_agents_and_keeps_other_settings() {
        let (_root, paths, launch) = fixture();
        fs::create_dir_all(paths.home.join(".cursor")).unwrap();
        fs::write(paths.home.join(".cursor").join("mcp.json"), r#"{"mcpServers": {"other": {"command": "x"}}, "zeta": 1, "alpha": 2}"#).unwrap();
        fs::create_dir_all(paths.home.join(".codex")).unwrap();
        fs::write(paths.home.join(".codex").join("config.toml"), "# mine\nmodel = 'o4'\n\n[mcp_servers.other]\ncommand = 'x'\n").unwrap();

        let outcomes = install(&paths, &launch, &[Agent::Cursor, Agent::Codex, Agent::Gemini], false);
        let status: Vec<_> = outcomes.iter().map(|o| (o.agent, o.status.as_str())).collect();
        assert_eq!(status, [("codex", "connected"), ("cursor", "connected"), ("gemini", "skipped: not installed")]);

        let cursor: Value = serde_json::from_str(&fs::read_to_string(paths.home.join(".cursor").join("mcp.json")).unwrap()).unwrap();
        assert_eq!(cursor["mcpServers"]["other"]["command"], "x");
        assert_eq!(cursor["mcpServers"]["cortexos"]["args"], json!(["--default-record", "--mcp", "lean"]));
        assert_eq!(cursor["zeta"], 1);
        assert!(paths.home.join(".cursor").join("mcp.json.cortexos-backup").exists());

        let codex = fs::read_to_string(paths.home.join(".codex").join("config.toml")).unwrap();
        assert!(codex.starts_with("# mine\nmodel = 'o4'"));
        assert!(codex.contains("[mcp_servers.other]"));
        assert!(codex.contains(r"command = 'C:\Program Files\cortexos\cortexos.exe'"));
        assert!(paths.home.join(".codex").join("skills").join("cortexos").join("SKILL.md").exists());

        // Installing twice leaves one entry.
        install(&paths, &launch, &[Agent::Codex], false);
        let codex = fs::read_to_string(paths.home.join(".codex").join("config.toml")).unwrap();
        assert_eq!(codex.matches("[mcp_servers.cortexos]").count(), 1);

        uninstall(&paths, &[Agent::Cursor, Agent::Codex], false);
        let cursor: Value = serde_json::from_str(&fs::read_to_string(paths.home.join(".cursor").join("mcp.json")).unwrap()).unwrap();
        assert!(cursor["mcpServers"]["cortexos"].is_null());
        assert_eq!(cursor["mcpServers"]["other"]["command"], "x");
        let codex = fs::read_to_string(paths.home.join(".codex").join("config.toml")).unwrap();
        assert!(!codex.contains("cortexos"));
        assert!(codex.contains("[mcp_servers.other]"));
        assert!(!paths.home.join(".codex").join("skills").join("cortexos").exists());
    }

    #[test]
    fn vscode_uses_its_own_schema_and_bad_json_is_left_alone() {
        let (_root, paths, launch) = fixture();
        fs::create_dir_all(paths.app_data.join("Code").join("User")).unwrap();
        install(&paths, &launch, &[Agent::VsCode], false);
        let vscode: Value = serde_json::from_str(&fs::read_to_string(paths.app_data.join("Code").join("User").join("mcp.json")).unwrap()).unwrap();
        assert_eq!(vscode["servers"]["cortexos"]["type"], "stdio");

        fs::create_dir_all(paths.home.join(".gemini")).unwrap();
        fs::write(paths.home.join(".gemini").join("settings.json"), "{ // comment\n}").unwrap();
        let outcome = install(&paths, &launch, &[Agent::Gemini], false);
        assert!(outcome[0].status.starts_with("failed: left unchanged"));
        assert_eq!(fs::read_to_string(paths.home.join(".gemini").join("settings.json")).unwrap(), "{ // comment\n}");
    }

    #[test]
    fn a_user_written_skill_is_never_removed() {
        let (_root, paths, _launch) = fixture();
        fs::create_dir_all(paths.home.join(".claude").join("skills").join("cortexos")).unwrap();
        fs::write(paths.home.join(".claude").join("skills").join("cortexos").join("SKILL.md"), "my own").unwrap();
        uninstall(&paths, &[Agent::ClaudeCode], false);
        assert!(paths.home.join(".claude").join("skills").join("cortexos").join("SKILL.md").exists());
    }
}
