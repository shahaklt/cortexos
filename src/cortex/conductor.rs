//! Isolated parallel agents and an auto-merge conductor. With isolation on, every editing agent
//! works in its own git worktree on its own branch, so agents cannot overwrite each other.
//! Afterwards the conductor merges the branches one at a time into an integration branch, runs
//! the tests after each merge, and drops a branch that conflicts or breaks them (that is the
//! bisect: the culprit is the branch just merged). The integration branch is then merged into
//! your checkout if it has no uncommitted changes; otherwise it is left for you.
//! Limit: needs a git repository with at least one commit.

use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Branch {
    pub id: String,
    pub branch: String,
    pub dir: PathBuf,
}

pub struct Integration {
    pub branch: String,
    pub dir: PathBuf,
    pub merged: Vec<String>,
    pub dropped: Vec<(String, String)>,
}

pub(crate) fn git(dir: &Path, args: &[&str]) -> (bool, String) {
    match Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=cortex", "-c", "user.email=cortex@local"]).args(args).output() {
        Ok(o) => (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)).trim().to_owned()),
        Err(e) => (false, e.to_string()),
    }
}

fn safe(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// A worktree for one agent, branched from the repository's current commit.
pub fn prepare(repo: &Path, base: &Path, run: i64, id: &str) -> Result<Branch, String> {
    let branch = format!("cortex/{run}-{}", safe(id));
    let dir = base.join(format!("{run}-{}", safe(id)));
    std::fs::create_dir_all(base).map_err(|e| e.to_string())?;
    let (ok, out) = git(repo, &["worktree", "add", "-q", "-b", &branch, &dir.display().to_string(), "HEAD"]);
    if ok { Ok(Branch { id: id.to_owned(), branch, dir }) } else { Err(out) }
}

/// Commits whatever the agent left in its worktree. Returns whether there was anything.
pub fn commit_all(dir: &Path, message: &str) -> bool {
    git(dir, &["add", "-A"]);
    !git(dir, &["status", "--porcelain"]).1.is_empty() && git(dir, &["commit", "-q", "-m", message]).0
}

/// Merges `branches` in order into `cortex/<run>`, running `check` (tests) after each merge.
pub fn integrate(repo: &Path, base: &Path, run: i64, branches: &[Branch], check: &mut dyn FnMut(&Path) -> (bool, String)) -> Result<Integration, String> {
    let branch = format!("cortex/{run}");
    let dir = base.join(format!("{run}-integration"));
    let (ok, out) = git(repo, &["worktree", "add", "-q", "-b", &branch, &dir.display().to_string(), "HEAD"]);
    if !ok {
        return Err(out);
    }
    let (mut merged, mut dropped) = (vec![], vec![]);
    for b in branches {
        let (ok, out) = git(&dir, &["merge", "--no-ff", "-m", &format!("cortex: {}", b.id), &b.branch]);
        if !ok {
            git(&dir, &["merge", "--abort"]);
            dropped.push((b.id.clone(), format!("conflicts with earlier work ({})", out.lines().next().unwrap_or_default())));
            continue;
        }
        let (passed, tail) = check(&dir);
        if passed {
            merged.push(b.id.clone());
        } else {
            git(&dir, &["reset", "-q", "--hard", "HEAD~1"]);
            dropped.push((b.id.clone(), format!("breaks the tests: {}", tail.trim().lines().last().unwrap_or_default())));
        }
    }
    Ok(Integration { branch, dir, merged, dropped })
}

/// Merges the integration branch into the repo's checked-out branch when that checkout is clean.
pub fn land(repo: &Path, integration: &Integration) -> Result<bool, String> {
    if !git(repo, &["status", "--porcelain"]).1.is_empty() || integration.merged.is_empty() {
        return Ok(false);
    }
    let (ok, out) = git(repo, &["merge", "--no-ff", "-m", &format!("cortex: {}", integration.branch), &integration.branch]);
    if !ok {
        git(repo, &["merge", "--abort"]);
        return Err(out);
    }
    git(repo, &["worktree", "remove", "--force", &integration.dir.display().to_string()]);
    git(repo, &["branch", "-d", &integration.branch]);
    Ok(true)
}

/// Removes an agent's worktree and branch (after it was merged).
pub fn cleanup(repo: &Path, b: &Branch) {
    git(repo, &["worktree", "remove", "--force", &b.dir.display().to_string()]);
    git(repo, &["branch", "-D", &b.branch]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branches_merge_in_order_and_conflicting_or_breaking_ones_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        assert!(git(&repo, &["init", "-q", "-b", "main"]).0);
        std::fs::write(repo.join("shared.txt"), "base\n").unwrap();
        git(&repo, &["add", "."]);
        assert!(git(&repo, &["commit", "-qm", "base"]).0);
        let base = dir.path().join("wt");
        let work = |id: &str, file: &str, text: &str| {
            let b = prepare(&repo, &base, 7, id).unwrap();
            std::fs::write(b.dir.join(file), text).unwrap();
            assert!(commit_all(&b.dir, id));
            b
        };
        let a = work("a", "a.txt", "a\n");
        let clash1 = work("c1", "shared.txt", "one\n");
        let clash2 = work("c2", "shared.txt", "two\n");
        let bad = work("bad", "bad.txt", "BREAK\n");
        let mut check = |d: &Path| (!d.join("bad.txt").exists(), "test_bad failed".to_owned());
        let result = integrate(&repo, &base, 7, &[a, clash1, clash2, bad], &mut check).unwrap();
        assert_eq!(result.merged, vec!["a", "c1"]);
        assert_eq!(result.dropped.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), vec!["c2", "bad"]);
        assert!(result.dropped[0].1.contains("conflicts") && result.dropped[1].1.contains("breaks the tests"));
        assert!(result.dir.join("a.txt").exists() && !result.dir.join("bad.txt").exists());
        assert!(land(&repo, &result).unwrap(), "a clean checkout receives the result");
        assert!(repo.join("a.txt").exists() && std::fs::read_to_string(repo.join("shared.txt")).unwrap() == "one\n");
        std::fs::write(repo.join("dirty"), "x").unwrap();
        let again = Integration { branch: "x".into(), dir: PathBuf::new(), merged: vec!["a".into()], dropped: vec![] };
        assert!(!land(&repo, &again).unwrap(), "a dirty checkout is never merged into");
    }
}
