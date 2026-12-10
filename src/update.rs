//! Self-update for `cortexos` and `cortex-cli` from GitHub Releases.
//!
//! Releases carry one raw binary per tool and target (`cortex-cli-aarch64-apple-darwin`) and a
//! `SHA256SUMS` file. An update downloads only the binaries that are installed next to the running
//! one, checks each against `SHA256SUMS`, checks it looks like an executable, and swaps it in with
//! one rename. Nothing else is kept: no old versions, no archives, no build cache, no toolchain.
//! The cost of an install is the binaries themselves, a few megabytes.
//!
//! Limits: `SHA256SUMS` comes from the same release as the binaries, so it catches damaged or
//! truncated downloads, not a compromised release. A private repository needs a login (`gh auth
//! login`, or `GH_TOKEN`).

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const REPO: &str = "shahaklt/cortexos";
const BINARIES: [&str; 2] = ["cortexos", "cortex-cli"];
/// Extra names that are copies of a release binary: `cortex` is `cortex-cli` under a shorter name.
const ALIASES: [(&str, &str); 1] = [("cortex", "cortex-cli")];
const MAX_DOWNLOAD: u64 = 200 * 1024 * 1024;
const CHECK_EVERY_SECS: i64 = 24 * 3600;

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    /// The API URL that serves the file.
    pub url: String,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub tag: String,
    pub assets: Vec<Asset>,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    UpToDate(String),
    Available(String),
    Updated { from: String, to: String, files: Vec<String> },
    Skipped(String),
}

impl Outcome {
    pub fn describe(&self) -> String {
        match self {
            Outcome::UpToDate(v) => format!("up to date ({v})"),
            Outcome::Available(v) => format!("version {v} is available: run /update (or `cortex-cli update`)"),
            Outcome::Updated { from, to, files } => format!("updated {from} → {to} ({}). Restart to use it.", files.join(", ")),
            Outcome::Skipped(why) => format!("not updated: {why}"),
        }
    }
}

pub trait Source {
    fn latest(&self) -> Result<Release, String>;
    fn download(&self, asset: &Asset) -> Result<Vec<u8>, String>;
}

pub struct GitHub {
    token: Option<String>,
}

impl GitHub {
    pub fn new() -> GitHub {
        let token = std::env::var("GH_TOKEN").ok().or_else(|| std::env::var("GITHUB_TOKEN").ok()).filter(|t| !t.is_empty()).or_else(|| {
            std::process::Command::new("gh").args(["auth", "token"]).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).filter(|t| !t.is_empty())
        });
        GitHub { token }
    }

    fn get(&self, url: &str, accept: &str) -> Result<ureq::Response, String> {
        let mut request = ureq::get(url).timeout(std::time::Duration::from_secs(60)).set("User-Agent", "cortex-update").set("Accept", accept);
        if let Some(token) = &self.token {
            request = request.set("Authorization", &format!("Bearer {token}"));
        }
        request.call().map_err(|error| match error {
            ureq::Error::Status(404, _) => "no release found (for a private repository, log in with `gh auth login`)".to_owned(),
            ureq::Error::Status(code, _) => format!("GitHub answered {code}"),
            other => other.to_string(),
        })
    }
}

impl Default for GitHub {
    fn default() -> GitHub {
        GitHub::new()
    }
}

impl Source for GitHub {
    fn latest(&self) -> Result<Release, String> {
        let body = self.get(&format!("https://api.github.com/repos/{REPO}/releases/latest"), "application/vnd.github+json")?.into_string().map_err(|e| e.to_string())?;
        let value: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        let assets = value["assets"].as_array().into_iter().flatten().filter_map(|a| Some(Asset { name: a["name"].as_str()?.to_owned(), url: a["url"].as_str()?.to_owned() })).collect();
        Ok(Release { tag: value["tag_name"].as_str().ok_or("release has no tag")?.to_owned(), assets })
    }

    fn download(&self, asset: &Asset) -> Result<Vec<u8>, String> {
        let mut data = Vec::new();
        self.get(&asset.url, "application/octet-stream")?.into_reader().take(MAX_DOWNLOAD + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
        if data.len() as u64 > MAX_DOWNLOAD {
            return Err(format!("{} is larger than {} MB", asset.name, MAX_DOWNLOAD / 1024 / 1024));
        }
        Ok(data)
    }
}

/// The release target this binary was built for, as it appears in asset names.
pub fn target() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin"),
        ("linux", "x86_64") => Some("x86_64-unknown-linux-gnu"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-gnu"),
        ("windows", "x86_64") => Some("x86_64-pc-windows-msvc"),
        _ => None,
    }
}

fn version_parts(version: &str) -> Option<(u64, u64, u64)> {
    let core = version.trim().trim_start_matches('v').split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    Some((parts.next()??, parts.next().flatten().unwrap_or(0), parts.next().flatten().unwrap_or(0)))
}

/// Whether `candidate` is a strictly newer release than `current`. Unreadable versions are never newer.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((version_parts(candidate), version_parts(current)), (Some(a), Some(b)) if a > b)
}

fn parse_sums(text: &str) -> std::collections::HashMap<String, String> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let (hash, name) = (parts.next()?, parts.next()?.trim_start_matches('*'));
            (hash.len() == 64).then(|| (name.to_owned(), hash.to_lowercase()))
        })
        .collect()
}

fn looks_executable(data: &[u8]) -> bool {
    data.starts_with(b"\x7fELF") || data.starts_with(b"MZ") || [[0xfe, 0xed, 0xfa, 0xce], [0xfe, 0xed, 0xfa, 0xcf], [0xce, 0xfa, 0xed, 0xfe], [0xcf, 0xfa, 0xed, 0xfe], [0xca, 0xfe, 0xba, 0xbe]].iter().any(|m| data.starts_with(m))
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".cortex-write-test-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

/// Swaps `data` in as `path` with one rename, so a running copy is never half-replaced.
fn replace(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().ok_or_else(|| std::io::Error::other("no folder"))?;
    let staged = dir.join(format!(".{}.new", path.file_name().unwrap_or_default().to_string_lossy()));
    std::fs::write(&staged, data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(windows)]
    {
        // A running .exe cannot be overwritten but can be renamed; the old file goes on the next start.
        let old = path.with_extension("old.exe");
        let _ = std::fs::remove_file(&old);
        if path.exists() {
            std::fs::rename(path, &old)?;
        }
    }
    std::fs::rename(&staged, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&staged);
    })
}

/// Removes what a previous Windows update left behind. Harmless everywhere.
pub fn cleanup() {
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        for name in BINARIES {
            let _ = std::fs::remove_file(dir.join(format!("{name}.old.exe")));
        }
        for (alias, _) in ALIASES {
            let _ = std::fs::remove_file(dir.join(format!("{alias}.old.exe")));
        }
    }
}

/// Checks for a newer release and, when `apply`, installs it over the binaries in `dir`.
pub fn update_with(source: &dyn Source, current: &str, dir: &Path, target: &str, apply: bool) -> Result<Outcome, String> {
    let release = source.latest()?;
    let newest = release.tag.trim_start_matches('v').to_owned();
    if !is_newer(&newest, current) {
        return Ok(Outcome::UpToDate(current.to_owned()));
    }
    if !apply {
        return Ok(Outcome::Available(newest));
    }
    let exe = if target.contains("windows") { ".exe" } else { "" };
    let present = |name: &str| dir.join(format!("{name}{exe}")).is_file();
    let mut installed: Vec<&str> = BINARIES.into_iter().filter(|b| present(b)).collect();
    // An alias on its own still needs the binary it copies.
    for (alias, source) in ALIASES {
        if present(alias) && !installed.contains(&source) { installed.push(source); }
    }
    if installed.is_empty() {
        return Ok(Outcome::Skipped("no cortexos binaries next to this one".into()));
    }
    if !writable(dir) {
        return Ok(Outcome::Skipped(format!("{} is not writable: this was installed system-wide, so update it with your package manager", dir.display())));
    }
    let find = |name: &str| release.assets.iter().find(|a| a.name == name).ok_or_else(|| format!("the release has no {name}"));
    let sums = parse_sums(&String::from_utf8_lossy(&source.download(find("SHA256SUMS")?)?));
    // Download and verify everything before replacing anything, so a bad file changes nothing.
    let mut ready: Vec<(PathBuf, Vec<u8>, &str)> = Vec::new();
    for binary in installed {
        let name = format!("{binary}-{target}{exe}");
        let data = source.download(find(&name)?)?;
        let expected = sums.get(&name).ok_or_else(|| format!("SHA256SUMS has no entry for {name}"))?;
        let actual: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
        if &actual != expected {
            return Err(format!("{name} does not match its checksum; nothing was changed"));
        }
        if !looks_executable(&data) {
            return Err(format!("{name} is not an executable; nothing was changed"));
        }
        for (alias, source) in ALIASES {
            if source == binary && present(alias) { ready.push((dir.join(format!("{alias}{exe}")), data.clone(), alias)); }
        }
        if present(binary) { ready.push((dir.join(format!("{binary}{exe}")), data, binary)); }
    }
    let mut files = Vec::new();
    for (path, data, binary) in ready {
        replace(&path, &data).map_err(|e| format!("could not replace {binary}: {e}"))?;
        files.push(binary.to_owned());
    }
    Ok(Outcome::Updated { from: current.to_owned(), to: newest, files })
}

/// Updates the binaries next to the running one from GitHub.
pub fn update(apply: bool) -> Result<Outcome, String> {
    let target = target().ok_or("no prebuilt release for this platform")?;
    let dir = std::env::current_exe().map_err(|e| e.to_string())?.canonicalize().map_err(|e| e.to_string())?.parent().map(Path::to_path_buf).ok_or("no folder")?;
    update_with(&GitHub::new(), env!("CARGO_PKG_VERSION"), &dir, target, apply)
}

fn stamp_path() -> Option<PathBuf> {
    crate::cortex::models::Config::path().ok().map(|p| p.with_file_name("cortex-update-check"))
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

/// The once-a-day background check. `mode` is `install`, `notify` or `off`. Returns something only
/// when there is news (an update was installed or one is available); offline, failures and "up to
/// date" are silent. The day's stamp is written first, so a failing network is not retried in a loop.
pub fn auto(mode: &str) -> Option<Result<Outcome, String>> {
    if mode == "off" {
        return None;
    }
    cleanup();
    let stamp = stamp_path()?;
    let last = std::fs::read_to_string(&stamp).ok().and_then(|t| t.trim().parse::<i64>().ok()).unwrap_or(0);
    if unix_now() - last < CHECK_EVERY_SECS {
        return None;
    }
    let _ = std::fs::write(&stamp, unix_now().to_string());
    match update(mode == "install") {
        Ok(outcome @ (Outcome::Updated { .. } | Outcome::Available(_))) => Some(Ok(outcome)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Mock {
        tag: &'static str,
        files: HashMap<String, Vec<u8>>,
    }
    impl Source for Mock {
        fn latest(&self) -> Result<Release, String> {
            Ok(Release { tag: self.tag.into(), assets: self.files.keys().map(|n| Asset { name: n.clone(), url: n.clone() }).collect() })
        }
        fn download(&self, asset: &Asset) -> Result<Vec<u8>, String> {
            self.files.get(&asset.url).cloned().ok_or_else(|| "missing".into())
        }
    }

    fn binary(tag: &str) -> Vec<u8> {
        let mut data = b"\x7fELF".to_vec();
        data.extend(tag.as_bytes());
        data
    }
    fn hex(data: &[u8]) -> String {
        Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
    }
    fn release(tag: &'static str, break_sum: bool) -> Mock {
        let target = "x86_64-unknown-linux-gnu";
        let mut files = HashMap::new();
        let mut sums = String::new();
        for name in BINARIES {
            let data = binary(&format!("{name}-{tag}"));
            let file = format!("{name}-{target}");
            sums.push_str(&format!("{}  {file}\n", if break_sum && name == "cortex-cli" { "0".repeat(64) } else { hex(&data) }));
            files.insert(file, data);
        }
        files.insert("SHA256SUMS".into(), sums.into_bytes());
        Mock { tag, files }
    }
    fn installed(version: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for name in BINARIES {
            std::fs::write(dir.path().join(name), binary(&format!("{name}-{version}"))).unwrap();
        }
        dir
    }
    const TARGET: &str = "x86_64-unknown-linux-gnu";

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("v0.10.0", "0.9.9") && is_newer("1.0.0", "0.99.99") && is_newer("v0.1.1", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1.0") && !is_newer("0.0.9", "0.1.0") && !is_newer("junk", "0.1.0") && !is_newer("0.2.0", "junk"));
        assert!(is_newer("0.2.0-rc1", "0.1.0"));
    }

    #[test]
    fn up_to_date_and_available_change_nothing() {
        let dir = installed("0.1.0");
        let mock = release("v0.1.0", false);
        assert_eq!(update_with(&mock, "0.1.0", dir.path(), TARGET, true).unwrap(), Outcome::UpToDate("0.1.0".into()));
        let newer = release("v0.2.0", false);
        assert_eq!(update_with(&newer, "0.1.0", dir.path(), TARGET, false).unwrap(), Outcome::Available("0.2.0".into()));
        assert_eq!(std::fs::read(dir.path().join("cortex-cli")).unwrap(), binary("cortex-cli-0.1.0"));
    }

    #[test]
    fn an_update_replaces_the_installed_binaries_and_leaves_nothing_behind() {
        let dir = installed("0.1.0");
        let outcome = update_with(&release("v0.2.0", false), "0.1.0", dir.path(), TARGET, true).unwrap();
        assert_eq!(outcome, Outcome::Updated { from: "0.1.0".into(), to: "0.2.0".into(), files: vec!["cortexos".into(), "cortex-cli".into()] });
        assert_eq!(std::fs::read(dir.path().join("cortex-cli")).unwrap(), binary("cortex-cli-v0.2.0"));
        let mut names: Vec<String> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, vec!["cortex-cli", "cortexos"], "no staged files, no backups");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.path().join("cortex-cli")).unwrap().permissions().mode() & 0o111, 0o111);
        }
    }

    #[test]
    fn the_cortex_copy_is_updated_with_cortex_cli_and_works_alone() {
        let dir = installed("0.1.0");
        std::fs::write(dir.path().join("cortex"), binary("cortex-cli-0.1.0")).unwrap();
        let outcome = update_with(&release("v0.2.0", false), "0.1.0", dir.path(), TARGET, true).unwrap();
        assert!(matches!(outcome, Outcome::Updated { ref files, .. } if files.contains(&"cortex".to_owned())), "{outcome:?}");
        assert_eq!(std::fs::read(dir.path().join("cortex")).unwrap(), binary("cortex-cli-v0.2.0"));
        assert_eq!(std::fs::read(dir.path().join("cortex")).unwrap(), std::fs::read(dir.path().join("cortex-cli")).unwrap());
        let alone = tempfile::tempdir().unwrap();
        std::fs::write(alone.path().join("cortex"), binary("old")).unwrap();
        update_with(&release("v0.2.0", false), "0.1.0", alone.path(), TARGET, true).unwrap();
        assert_eq!(std::fs::read(alone.path().join("cortex")).unwrap(), binary("cortex-cli-v0.2.0"));
        assert!(!alone.path().join("cortex-cli").exists(), "nothing else is installed");
    }

    #[test]
    fn only_installed_binaries_are_updated() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("cortex-cli"), binary("old")).unwrap();
        let outcome = update_with(&release("v0.2.0", false), "0.1.0", dir.path(), TARGET, true).unwrap();
        assert!(matches!(outcome, Outcome::Updated { ref files, .. } if files == &vec!["cortex-cli".to_owned()]), "{outcome:?}");
        assert!(!dir.path().join("cortexos").exists());
    }

    #[test]
    fn a_bad_checksum_or_a_non_executable_changes_nothing() {
        let dir = installed("0.1.0");
        let error = update_with(&release("v0.2.0", true), "0.1.0", dir.path(), TARGET, true).unwrap_err();
        assert!(error.contains("checksum") && error.contains("nothing was changed"), "{error}");
        assert_eq!(std::fs::read(dir.path().join("cortexos")).unwrap(), binary("cortexos-0.1.0"), "even the good binary stays put");

        let mut mock = release("v0.2.0", false);
        let junk = b"<html>not a binary</html>".to_vec();
        mock.files.insert("cortex-cli-x86_64-unknown-linux-gnu".into(), junk.clone());
        let mut sums = String::from_utf8(mock.files["SHA256SUMS"].clone()).unwrap();
        sums.push_str(&format!("{}  cortex-cli-x86_64-unknown-linux-gnu\n", hex(&junk)));
        mock.files.insert("SHA256SUMS".into(), sums.into_bytes());
        let error = update_with(&mock, "0.1.0", dir.path(), TARGET, true).unwrap_err();
        assert!(error.contains("not an executable") || error.contains("checksum"), "{error}");
    }

    #[test]
    fn a_read_only_install_is_skipped_with_advice() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = installed("0.1.0");
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
            let outcome = update_with(&release("v0.2.0", false), "0.1.0", dir.path(), TARGET, true).unwrap();
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
            // Running as root can write anywhere; otherwise the update is skipped.
            assert!(matches!(outcome, Outcome::Skipped(ref why) if why.contains("package manager")) || matches!(outcome, Outcome::Updated { .. }), "{outcome:?}");
        }
    }

    #[test]
    fn checksum_files_parse() {
        let sums = parse_sums(&format!("{}  a\n{} *b\nshort  c\n", "A".repeat(64), "b".repeat(64)));
        assert_eq!(sums.len(), 2);
        assert_eq!(sums["a"], "a".repeat(64));
        assert!(sums.contains_key("b"));
    }
}
