use crate::shell_history::{self, Command, TextHistory};
use crate::source::{Health, Source, SourceResult};
use crate::{Attribution, Entry, Record, Tier};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy)]
pub enum HistoryFormat {
    Text(TextHistory),
    Atuin,
}

pub struct ShellHistory {
    path: PathBuf,
    format: HistoryFormat,
    enabled: bool,
    captured: u64,
    last_capture: Option<i64>,
}

impl ShellHistory {
    pub fn new(path: PathBuf, format: HistoryFormat) -> Self {
        Self {
            path,
            format,
            enabled: false,
            captured: 0,
            last_capture: None,
        }
    }

    fn read(&self) -> SourceResult<Vec<Command>> {
        match self.format {
            HistoryFormat::Text(format) => Ok(shell_history::parse_text(
                format,
                &std::fs::read_to_string(&self.path)?,
            )),
            HistoryFormat::Atuin => Ok(shell_history::read_atuin(&self.path)?),
        }
    }
}

impl Source for ShellHistory {
    fn probe(&self) -> SourceResult<bool> {
        Ok(self.path.try_exists()? && self.path.is_file())
    }

    fn enable(&mut self) -> SourceResult<()> {
        if !self.probe()? {
            return Err("Shell history path is not a file".into());
        }
        self.enabled = true;
        Ok(())
    }

    fn pause(&mut self) -> SourceResult<()> {
        self.enabled = false;
        Ok(())
    }

    fn backfill(&mut self, record: &Record) -> SourceResult<u64> {
        if !self.enabled {
            return Err("Shell history source is paused".into());
        }
        if record.source_paused("shell-history")? {
            return Ok(0);
        }
        let commands = self.read()?;
        let path = self.path.canonicalize()?;
        let refs: Vec<_> = commands
            .iter()
            .enumerate()
            .map(|(index, _)| format!("{}#{index}", path.display()))
            .collect();
        let screened: Vec<_> = commands
            .iter()
            .map(|command| crate::secret_screen::mask(&command.text))
            .collect();
        let entries: Vec<_> = commands
            .iter()
            .zip(&refs)
            .zip(&screened)
            .map(|((command, source_ref), content)| Entry {
                source: "shell-history",
                source_ref,
                kind: classify(&command.text),
                default_tier: Tier::Activity,
                attribution: Attribution {
                    cwd: command.cwd.as_deref().map(Path::new),
                    ..Attribution::default()
                },
                occurred_at: command.occurred_at.unwrap_or(0),
                content,
            })
            .collect();
        let metadata = commands
            .iter()
            .map(|command| {
                (
                    command.exit_code,
                    command.duration_ns,
                    command.cwd.as_deref(),
                    None,
                )
            })
            .collect::<Vec<_>>();
        let count = record.import_shell_history(&entries, &metadata)?;
        self.captured += count;
        if count > 0 {
            self.last_capture =
                Some(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64);
        }
        Ok(count)
    }

    fn live(&mut self, _: &Record) -> SourceResult<u64> {
        Err("Live shell hooks are not connected to history backfill".into())
    }

    fn health(&self) -> Health {
        Health {
            enabled: self.enabled,
            captured: self.captured,
            last_capture: self.last_capture,
            detail: Some("Explicit history backfill".into()),
        }
    }
}

fn classify(command: &str) -> &'static str {
    let mut words = command.split_whitespace();
    match (words.next(), words.next()) {
        (Some("cargo" | "npm" | "pnpm" | "go"), Some("test")) => "test",
        (Some("make" | "ninja" | "cmake"), _) | (Some("cargo" | "go"), Some("build")) => "build",
        (Some("apt" | "pip" | "npm" | "cargo"), Some("install")) => "install",
        (Some("kubectl"), Some("apply" | "rollout")) => "deploy",
        (Some("rg" | "grep" | "find" | "fd"), _) => "search",
        (Some("cat" | "less" | "head" | "tail"), _) => "read",
        (Some("vim" | "nvim" | "nano" | "emacs"), _) => "edit",
        _ => "command",
    }
}

pub fn capture_command(
    record: &Record,
    text: &str,
    cwd: &str,
    exit_code: i32,
    started: &str,
    ended: &str,
) -> SourceResult<()> {
    let start = unix_nanos(started).ok_or("Invalid start timestamp")?;
    let end = unix_nanos(ended).ok_or("Invalid end timestamp")?;
    if text.is_empty() {
        return Ok(());
    }
    let source_ref = format!(
        "{}:{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    );
    let session = std::env::var("CORPUSBRAIN_SESSION_ID").ok();
    let content = crate::secret_screen::mask(text);
    record.import_shell_history(
        &[Entry {
            source: "shell-live",
            source_ref: &source_ref,
            kind: classify(text),
            default_tier: Tier::Activity,
            attribution: Attribution {
                cwd: Some(Path::new(cwd)),
                ..Attribution::default()
            },
            occurred_at: start / 1_000_000_000,
            content: &content,
        }],
        &[(
            Some(exit_code),
            end.checked_sub(start).filter(|value| *value >= 0),
            Some(cwd),
            session.as_deref(),
        )],
    )?;
    Ok(())
}

fn unix_nanos(timestamp: &str) -> Option<i64> {
    let (seconds, fraction) = timestamp.split_once('.').unwrap_or((timestamp, ""));
    if !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let fraction = &fraction[..fraction.len().min(9)];
    let fractional_nanos = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<i64>().ok()? * 10_i64.pow(9 - fraction.len() as u32)
    };
    seconds
        .parse::<i64>()
        .ok()?
        .checked_mul(1_000_000_000)?
        .checked_add(fractional_nanos)
}
