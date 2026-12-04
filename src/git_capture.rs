use crate::source::{Health, Source, SourceResult};
use crate::{Attribution, Entry, Record, Tier};
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct GitSource {
    root: PathBuf,
    enabled: bool,
    captured: u64,
    last_capture: Option<i64>,
}

impl GitSource {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            enabled: false,
            captured: 0,
            last_capture: None,
        }
    }

    fn git(&self, args: &[&str]) -> SourceResult<String> {
        let result = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(args)
            .output()?;
        if !result.status.success() {
            return Err(format!(
                "git {} failed: {}",
                args[0],
                String::from_utf8_lossy(&result.stderr).trim()
            )
            .into());
        }
        Ok(String::from_utf8(result.stdout)?)
    }
}

impl Source for GitSource {
    fn probe(&self) -> SourceResult<bool> {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["rev-parse", "--git-dir"])
            .output()?;
        Ok(output.status.success())
    }

    fn enable(&mut self) -> SourceResult<()> {
        if !self.probe()? {
            return Err("The selected path is not a Git repository".into());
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
            return Err("Git source is paused".into());
        }
        if record.source_paused("git")? {
            return Ok(0);
        }
        let root = self.root.canonicalize()?;
        let branch = self
            .git(&["rev-parse", "--abbrev-ref", "HEAD"])
            .unwrap_or_default();
        let remote = self
            .git(&["config", "--get", "remote.origin.url"])
            .unwrap_or_default();
        let remote = remote.trim();
        let log = self.git(&["log", "--all", "-z", "--format=%H%x00%ct%x00%B"])?;
        let fields: Vec<_> = log.split_terminator('\0').collect();
        if fields.len() % 3 != 0 {
            return Err("Unexpected Git log record".into());
        }
        let mut commits = Vec::new();
        for fields in fields.chunks_exact(3) {
            let (oid, timestamp, message) = (fields[0], fields[1].parse::<i64>()?, fields[2]);
            commits.push((
                oid,
                timestamp,
                format!("commit {oid}\nbranch {}\n\n{message}", branch.trim()),
            ));
        }
        let entries: Vec<_> = commits
            .iter()
            .map(|(oid, timestamp, content)| Entry {
                source: "git",
                source_ref: oid,
                kind: "commit",
                default_tier: Tier::Activity,
                attribution: Attribution {
                    cwd: Some(&root),
                    git_remote: (!remote.is_empty()).then_some(remote),
                    ..Attribution::default()
                },
                occurred_at: *timestamp,
                content,
            })
            .collect();
        let count = record.import_git_commits(&entries)?;
        self.captured += count;
        if count > 0 {
            self.last_capture =
                Some(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64);
        }
        Ok(count)
    }

    fn live(&mut self, record: &Record) -> SourceResult<u64> {
        self.backfill(record)
    }

    fn health(&self) -> Health {
        Health {
            enabled: self.enabled,
            captured: self.captured,
            last_capture: self.last_capture,
            detail: Some(self.root.display().to_string()),
        }
    }
}
