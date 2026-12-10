//! Changes held for approval (approval mode `ask`). The agents' work was merged and tested on a
//! branch in its own worktree; nothing touched your checkout. You see the diff and then approve
//! all of it, approve single files, or reject it.

use super::conductor::git;
use super::models::Config;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Held {
    pub run: i64,
    pub task: String,
    pub repo: String,
    pub branch: String,
    pub dir: String,
    pub merged: Vec<String>,
}

fn dir() -> Option<PathBuf> {
    Config::path().ok().map(|p| p.with_file_name("held"))
}

pub fn save(held: &Held) {
    let Some(dir) = dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join(format!("{}.json", held.run)), serde_json::to_string_pretty(held).unwrap_or_default());
}

/// Held changes, newest first.
pub fn list() -> Vec<Held> {
    let mut all: Vec<Held> = dir().and_then(|d| std::fs::read_dir(d).ok()).map(|d| d.flatten().filter_map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()).collect()).unwrap_or_default();
    all.sort_by_key(|h| std::cmp::Reverse(h.run));
    all
}

pub fn find(run: Option<i64>) -> Option<Held> {
    let all = list();
    match run {
        Some(r) => all.into_iter().find(|h| h.run == r),
        None => all.into_iter().next(),
    }
}

fn forget(held: &Held) {
    if let Some(d) = dir() {
        let _ = std::fs::remove_file(d.join(format!("{}.json", held.run)));
    }
}

/// Files the branch changes relative to where the checkout branched from it, with their stat line.
pub fn files(held: &Held) -> Vec<String> {
    let repo = Path::new(&held.repo);
    // Files already taken one by one match the branch, so they are no longer "held".
    git(repo, &["diff", "--name-only", &format!("HEAD...{}", held.branch)]).1.lines().filter(|l| !l.is_empty()).filter(|f| !git(repo, &["diff", "--quiet", &held.branch, "--", f]).0).map(str::to_owned).collect()
}

pub fn stat(held: &Held) -> String {
    git(Path::new(&held.repo), &["diff", "--stat", &format!("HEAD...{}", held.branch)]).1
}

pub fn diff(held: &Held, file: Option<&str>) -> String {
    let range = format!("HEAD...{}", held.branch);
    match file {
        Some(f) => git(Path::new(&held.repo), &["diff", &range, "--", f]).1,
        None => git(Path::new(&held.repo), &["diff", &range]).1,
    }
}

fn clean_up(held: &Held) {
    let repo = Path::new(&held.repo);
    git(repo, &["worktree", "remove", "--force", &held.dir]);
    git(repo, &["branch", "-D", &held.branch]);
    forget(held);
}

/// Approves everything (`only` empty) or just the named files. Everything needs a clean checkout;
/// single files need only that those files have no uncommitted changes of yours.
pub fn approve(held: &Held, only: &[String]) -> Result<String, String> {
    let repo = Path::new(&held.repo);
    let changed = files(held);
    if only.is_empty() {
        if !git(repo, &["status", "--porcelain"]).1.is_empty() {
            return Err("Your checkout has uncommitted changes: commit or stash them first, or approve single files".into());
        }
        let (ok, out) = git(repo, &["merge", "--no-ff", "-m", &format!("cortex: {}", held.task.chars().take(60).collect::<String>()), &held.branch]);
        if !ok {
            git(repo, &["merge", "--abort"]);
            return Err(format!("Merge failed: {}", out.lines().next().unwrap_or_default()));
        }
        clean_up(held);
        return Ok(format!("merged {} file(s) into your checkout", changed.len()));
    }
    let dirty = git(repo, &["status", "--porcelain"]).1;
    for f in only {
        if !changed.contains(f) {
            return Err(format!("{f} is not one of the held changes ({})", changed.join(", ")));
        }
        if dirty.lines().any(|l| l.get(3..) == Some(f.as_str())) {
            return Err(format!("{f} has uncommitted changes of yours; commit or stash it first"));
        }
    }
    let mut args = vec!["checkout", held.branch.as_str(), "--"];
    args.extend(only.iter().map(String::as_str));
    let (ok, out) = git(repo, &args);
    if !ok {
        return Err(format!("Could not take those files: {}", out.lines().next().unwrap_or_default()));
    }
    let left: Vec<&String> = changed.iter().filter(|c| !only.contains(c)).collect();
    if left.is_empty() {
        clean_up(held);
        Ok("took the last held file; nothing left to review".into())
    } else {
        Ok(format!("took {} file(s) (staged); {} still held", only.len(), left.len()))
    }
}

pub fn reject(held: &Held) -> String {
    clean_up(held);
    format!("discarded the held changes of run {}", held.run)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_with_held() -> (tempfile::TempDir, Held) {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        assert!(git(&repo, &["init", "-q", "-b", "main"]).0);
        std::fs::write(repo.join("a.txt"), "a0\n").unwrap();
        std::fs::write(repo.join("b.txt"), "b0\n").unwrap();
        git(&repo, &["add", "."]);
        assert!(git(&repo, &["commit", "-qm", "base"]).0);
        let wt = dir.path().join("wt");
        assert!(git(&repo, &["worktree", "add", "-q", "-b", "cortex/9", &wt.display().to_string(), "HEAD"]).0);
        std::fs::write(wt.join("a.txt"), "a1\n").unwrap();
        std::fs::write(wt.join("b.txt"), "b1\n").unwrap();
        git(&wt, &["add", "-A"]);
        assert!(git(&wt, &["commit", "-qm", "work"]).0);
        let held = Held { run: 9, task: "change things".into(), repo: repo.display().to_string(), branch: "cortex/9".into(), dir: wt.display().to_string(), merged: vec!["main".into()] };
        (dir, held)
    }

    #[test]
    fn single_files_can_be_approved_and_the_rest_rejected() {
        let (_d, held) = repo_with_held();
        assert_eq!(files(&held), vec!["a.txt", "b.txt"]);
        assert!(stat(&held).contains("2 files changed"));
        assert!(diff(&held, Some("a.txt")).contains("+a1"));
        assert!(approve(&held, &["zzz".into()]).is_err(), "only held files");
        assert!(approve(&held, &["a.txt".into()]).unwrap().contains("1 still held"));
        let repo = Path::new(&held.repo);
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "a1\n");
        assert_eq!(std::fs::read_to_string(repo.join("b.txt")).unwrap(), "b0\n", "the other file is untouched");
        assert!(reject(&held).contains("discarded"));
        assert!(!Path::new(&held.dir).exists() && git(repo, &["branch", "--list", "cortex/9"]).1.is_empty());
    }

    #[test]
    fn approving_everything_needs_a_clean_checkout_then_merges() {
        let (_d, held) = repo_with_held();
        let repo = Path::new(&held.repo);
        std::fs::write(repo.join("scratch"), "x").unwrap();
        assert!(approve(&held, &[]).unwrap_err().contains("uncommitted"));
        std::fs::remove_file(repo.join("scratch")).unwrap();
        assert!(approve(&held, &[]).unwrap().contains("merged 2"));
        assert_eq!(std::fs::read_to_string(repo.join("b.txt")).unwrap(), "b1\n");
        assert!(!Path::new(&held.dir).exists());
    }
}
