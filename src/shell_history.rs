use rusqlite::{Connection, OpenFlags};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextHistory {
    Bash,
    Zsh,
    Fish,
    PowerShell,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Command {
    pub text: String,
    pub occurred_at: Option<i64>,
    pub duration_ns: Option<i64>,
    pub exit_code: Option<i32>,
    pub cwd: Option<String>,
}

impl Command {
    fn new(text: &str, occurred_at: Option<i64>, duration_ns: Option<i64>) -> Self {
        Self {
            text: text.to_owned(),
            occurred_at,
            duration_ns,
            exit_code: None,
            cwd: None,
        }
    }
}

pub fn parse_text(format: TextHistory, history: &str) -> Vec<Command> {
    match format {
        TextHistory::Bash => parse_bash(history),
        TextHistory::Zsh => parse_zsh(history),
        TextHistory::Fish => parse_fish(history),
        TextHistory::PowerShell => parse_powershell(history),
    }
}

/// Parses PowerShell PSReadLine `ConsoleHost_history.txt` entries.
/// PSReadLine encodes embedded newlines with a trailing backtick escape.
fn parse_powershell(history: &str) -> Vec<Command> {
    let mut commands = Vec::new();
    let mut current: Option<String> = None;
    for raw_line in history.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let (piece, continued) = match line.strip_suffix('`') {
            Some(prefix) => (prefix, true),
            None => (line, false),
        };
        if let Some(buf) = current.as_mut() {
            buf.push('\n');
            buf.push_str(piece);
        } else if !piece.is_empty() || continued {
            current = Some(piece.to_owned());
        }
        if !continued {
            if let Some(text) = current.take() {
                if !text.is_empty() {
                    commands.push(Command::new(&text, None, None));
                }
            }
        }
    }
    if let Some(text) = current {
        if !text.is_empty() {
            commands.push(Command::new(&text, None, None));
        }
    }
    commands
}

fn parse_bash(history: &str) -> Vec<Command> {
    let mut commands = Vec::new();
    let mut timestamp = None;
    for line in history.lines() {
        if let Some(seconds) = line
            .strip_prefix('#')
            .and_then(|value| value.parse::<i64>().ok())
        {
            timestamp = Some(seconds);
        } else if let Some(seconds) = timestamp.take() {
            commands.push(Command::new(line, Some(seconds), None));
        } else if let Some(last) = commands
            .last_mut()
            .filter(|last| last.occurred_at.is_some())
        {
            last.text.push('\n');
            last.text.push_str(line);
        } else if !line.is_empty() {
            commands.push(Command::new(line, None, None));
        }
    }
    commands
}

fn parse_zsh(history: &str) -> Vec<Command> {
    let mut commands = Vec::new();
    let mut continued = false;
    for line in history.lines() {
        let (text, next_continued) = match line.strip_suffix('\\') {
            Some(text) => (text, true),
            None => (line, false),
        };
        if continued {
            let last: &mut Command = commands.last_mut().expect("continuation has a command");
            last.text.push('\n');
            last.text.push_str(text);
        } else if !text.is_empty() {
            let metadata = text.strip_prefix(": ").and_then(|line| {
                let (header, command) = line.split_once(';')?;
                let (seconds, duration) = header.split_once(':')?;
                Some((
                    seconds.parse::<i64>().ok()?,
                    duration.parse::<i64>().ok()?.checked_mul(1_000_000_000)?,
                    command,
                ))
            });
            let command = match metadata {
                Some((seconds, duration, command)) => {
                    Command::new(command, Some(seconds), Some(duration))
                }
                None => Command::new(text, None, None),
            };
            commands.push(command);
        }
        continued = next_continued && !commands.is_empty();
    }
    commands
}

fn parse_fish(history: &str) -> Vec<Command> {
    let mut commands = Vec::new();
    let mut current = None;
    for line in history.lines() {
        if let Some(text) = line.strip_prefix("- cmd: ") {
            if let Some(command) = current.take() {
                commands.push(command);
            }
            let mut unescaped = String::with_capacity(text.len());
            let mut chars = text.chars();
            while let Some(character) = chars.next() {
                if character == '\\' {
                    match chars.next() {
                        Some('n') => unescaped.push('\n'),
                        Some('\\') => unescaped.push('\\'),
                        Some(other) => {
                            unescaped.push('\\');
                            unescaped.push(other);
                        }
                        None => unescaped.push('\\'),
                    }
                } else {
                    unescaped.push(character);
                }
            }
            current = Some(Command::new(&unescaped, None, None));
        } else if let Some((command, when)) = current.as_mut().zip(line.strip_prefix("  when: ")) {
            command.occurred_at = when.parse().ok();
        }
    }
    commands.extend(current);
    commands
}

pub fn read_atuin(path: &Path) -> rusqlite::Result<Vec<Command>> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut statement = connection.prepare(
        "SELECT command, timestamp, duration, exit, cwd FROM history
         WHERE deleted_at IS NULL ORDER BY timestamp, id",
    )?;
    statement
        .query_map([], |row| {
            let timestamp: i64 = row.get(1)?;
            let duration: i64 = row.get(2)?;
            Ok(Command {
                text: row.get(0)?,
                occurred_at: Some(timestamp.div_euclid(1_000_000_000)),
                duration_ns: (duration >= 0).then_some(duration),
                exit_code: row.get(3)?,
                cwd: row.get(4)?,
            })
        })?
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_multiline_bash_records() {
        let commands = parse_text(
            TextHistory::Bash,
            "pwd\n#100\nfor x in a; do\n  echo \"$x\"\ndone\n#101\nls\n",
        );
        assert_eq!(
            commands,
            [
                Command::new("pwd", None, None),
                Command::new("for x in a; do\n  echo \"$x\"\ndone", Some(100), None),
                Command::new("ls", Some(101), None),
            ]
        );
    }

    #[test]
    fn parses_zsh_metadata_and_continuations() {
        let commands = parse_text(TextHistory::Zsh, ": 100:2;printf foo\\\nbar\nls\n");
        assert_eq!(
            commands,
            [
                Command::new("printf foo\nbar", Some(100), Some(2_000_000_000)),
                Command::new("ls", None, None),
            ]
        );
    }

    #[test]
    fn unescapes_fish_commands_and_ignores_path_metadata() {
        let commands = parse_text(
            TextHistory::Fish,
            "- cmd: echo a\\nb\\\\c\n  when: 100\n  paths:\n    - abc\n",
        );
        assert_eq!(commands, [Command::new("echo a\nb\\c", Some(100), None)]);
    }

    #[test]
    fn parses_powershell_psreadline_continuations() {
        let commands = parse_text(
            TextHistory::PowerShell,
            "Get-ChildItem`\r\n  | Where-Object { $_.Length -gt 0 }\r\ncargo test\r\n",
        );
        assert_eq!(
            commands,
            [
                Command::new("Get-ChildItem\n  | Where-Object { $_.Length -gt 0 }", None, None),
                Command::new("cargo test", None, None),
            ]
        );
    }
}
