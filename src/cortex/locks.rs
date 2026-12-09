//! File locks shared by every agent that talks to the same cortexOS record: cortex-cli's own
//! workers and any other agent that calls the `claim_files` MCP tool. A claim covers files or
//! folders (`src/auth/` blocks `src/auth/session.rs`), is atomic (all of it or none), and expires
//! after 30 minutes so a crashed agent cannot block anyone for long.
//! Limit: locks are advisory. They stop agents that ask, not editors that do not.

use crate::Record;
use rusqlite::{Result, params};

pub const TTL_SECS: i64 = 30 * 60;

fn overlaps(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim_start_matches("./").trim_end_matches('/'), b.trim_start_matches("./").trim_end_matches('/'));
    a == b || a.starts_with(&format!("{b}/")) || b.starts_with(&format!("{a}/"))
}

impl Record {
    /// Claims `files` for `holder` in `project`. Returns the conflicts (file, who holds it) and
    /// claims nothing when there are any.
    pub fn lock_claim(&self, project: &str, holder: &str, files: &[String], now: i64) -> Result<Vec<(String, String)>> {
        let mut writer = self.writer.lock().unwrap();
        let tx = writer.transaction()?;
        tx.execute("DELETE FROM cortex_locks WHERE at < ?1", [now - TTL_SECS])?;
        let held: Vec<(String, String)> = {
            let mut statement = tx.prepare("SELECT path, holder FROM cortex_locks WHERE project = ?1 AND holder <> ?2")?;
            statement.query_map(params![project, holder], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_>>()?
        };
        let conflicts: Vec<(String, String)> = files.iter().filter_map(|f| held.iter().find(|(p, _)| overlaps(f, p)).map(|(_, h)| (f.clone(), h.clone()))).collect();
        if conflicts.is_empty() {
            for file in files {
                tx.execute("INSERT OR REPLACE INTO cortex_locks(project, path, holder, at) VALUES (?1, ?2, ?3, ?4)", params![project, file, holder, now])?;
            }
        }
        tx.commit()?;
        Ok(conflicts)
    }

    pub fn lock_release(&self, holder: &str) -> Result<usize> {
        self.writer.lock().unwrap().execute("DELETE FROM cortex_locks WHERE holder = ?1", [holder])
    }

    /// Live locks as (path, holder, age in seconds).
    pub fn locks(&self, project: Option<&str>, now: i64) -> Result<Vec<(String, String, i64)>> {
        self.read(|db| {
            let mut statement = db.prepare("SELECT path, holder, at FROM cortex_locks WHERE at >= ?1 AND (?2 IS NULL OR project = ?2) ORDER BY at")?;
            statement.query_map(params![now - TTL_SECS, project], |r| Ok((r.get(0)?, r.get(1)?, now - r.get::<_, i64>(2)?)))?.collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_are_atomic_cover_folders_release_and_expire() {
        let dir = tempfile::tempdir().unwrap();
        let record = Record::open(&dir.path().join("r.db")).unwrap();
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(record.lock_claim("p", "a", &v(&["src/auth/"]), 100).unwrap().is_empty());
        let c = record.lock_claim("p", "b", &v(&["README.md", "src/auth/session.rs"]), 110).unwrap();
        assert_eq!(c, vec![("src/auth/session.rs".to_owned(), "a".to_owned())], "a folder claim covers its files");
        assert_eq!(record.locks(Some("p"), 110).unwrap().len(), 1, "a refused claim takes nothing, not even the free file");
        assert!(record.lock_claim("q", "b", &v(&["src/auth/session.rs"]), 110).unwrap().is_empty(), "other projects are separate");
        assert!(record.lock_claim("p", "a", &v(&["src/auth/x.rs"]), 120).unwrap().is_empty(), "holders can extend their own claims");
        record.lock_release("a").unwrap();
        assert!(record.lock_claim("p", "b", &v(&["src/auth/session.rs"]), 130).unwrap().is_empty());
        assert!(record.lock_claim("p", "c", &v(&["src/auth/session.rs"]), 130 + TTL_SECS + 1).unwrap().is_empty(), "stale locks expire");
    }
}
