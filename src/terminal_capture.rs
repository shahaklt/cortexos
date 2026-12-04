use crate::source::SourceResult;
use crate::{Attribution, Entry, Record, Tier};
use std::path::Path;
use std::process::{Command, ExitStatus};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn run(database: &Path) -> SourceResult<ExitStatus> {
    let record = Record::open(database)?;
    let database = database.canonicalize()?;
    let transcript = tempfile::NamedTempFile::new()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let session = format!("{}:{}", std::process::id(), now.as_nanos());
    let cwd = std::env::current_dir()?;
    let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/bash".into());
    let status = Command::new("script")
        .args(["--quiet", "--return", "--log-out"])
        .arg(transcript.path())
        .args(["--command", "exec \"$CORPUSBRAIN_SESSION_SHELL\" -i"])
        .env("CORPUSBRAIN_SESSION_SHELL", shell)
        .env("SHELL", "/bin/sh")
        .env("CORPUSBRAIN_SESSION_ID", &session)
        .env("CORPUSBRAIN_DB", database)
        .status()?;
    use std::io::Read;
    let mut buffer = Vec::new();
    transcript.reopen()?.take(2048).read_to_end(&mut buffer)?;
    let decoded = String::from_utf8_lossy(&buffer);
    let content = crate::secret_screen::mask(&decoded);
    record.import(&[Entry {
        source: "terminal-session",
        source_ref: &session,
        kind: "terminal-session",
        default_tier: Tier::Activity,
        attribution: Attribution {
            cwd: Some(&cwd),
            ..Attribution::default()
        },
        occurred_at: now.as_secs() as i64,
        content: &content,
    }])?;
    Ok(status)
}
