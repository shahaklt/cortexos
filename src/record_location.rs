//! Resolve and protect the application-managed record directory across Linux, macOS, and Windows.

use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::process::{Command, Stdio};

pub fn default_record_path() -> io::Result<PathBuf> {
    let base = platform_data_root()?;
    check_sync_location(&base)?;
    fs::create_dir_all(&base)?;
    let base = strip_verbatim(base.canonicalize()?);
    check_sync_location(&base)?;
    let directory = base.join("cortexos");
    adopt_previous_directory(&base, &directory)?;

    #[cfg(unix)]
    {
        match fs::DirBuilder::new().mode(0o700).create(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    #[cfg(not(unix))]
    {
        match fs::create_dir(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }

    check_record_member(&directory, true)?;
    let handle = open_directory(&directory)?;
    if !handle.metadata()?.is_dir() {
        return Err(io::Error::other("Managed record path is not a directory"));
    }
    #[cfg(unix)]
    handle.set_permissions(fs::Permissions::from_mode(0o700))?;

    for filename in [
        "record.db",
        "record.db-wal",
        "record.db-shm",
        "record.db-journal",
    ] {
        check_record_member(&directory.join(filename), false)?;
    }

    apply_os_indexer_exclusions(&directory)?;
    Ok(directory.join("record.db"))
}

/// The app was called corpusbrain before it was cortexOS. A record managed under the old name is
/// moved into the new directory, once. If the move fails (another process holds the record), this
/// fails too, so no empty record is created in its place and the next start tries again.
fn adopt_previous_directory(base: &Path, directory: &Path) -> io::Result<()> {
    let previous = base.join("corpusbrain");
    if directory.exists() || !previous.join("record.db").is_file() {
        return Ok(());
    }
    fs::rename(&previous, directory).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "Could not move the record from {} to {}: {error}. Close every corpusbrain or cortexOS window and try again.",
                previous.display(),
                directory.display()
            ),
        )
    })
}

/// `canonicalize` on Windows returns `\\?\C:\...`; Qt, SQLite URIs and shell tools expect the
/// plain drive form, so drop the verbatim prefix for ordinary drive paths (UNC paths keep it).
fn strip_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(text) = path.to_str() {
            if let Some(rest) = text.strip_prefix(r"\\?\") {
                if rest.as_bytes().get(1) == Some(&b':') {
                    return PathBuf::from(rest);
                }
            }
        }
    }
    path
}

/// Open a directory handle. Windows refuses `File::open` on a directory unless the handle is
/// requested with backup semantics, so without this the managed record could never be opened.
fn open_directory(directory: &Path) -> io::Result<fs::File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(directory)
    }
    #[cfg(not(windows))]
    {
        fs::File::open(directory)
    }
}

/// The vault mount point from `~/.config/cortexos/data-home`, if set. The volume holds a
/// `.cortexos-vault` marker, so a locked (unmounted) vault is refused instead of used.
#[cfg(target_os = "macos")]
fn configured_vault() -> io::Result<Option<PathBuf>> {
    let Some(home) = env::var_os("HOME").map(PathBuf::from) else { return Ok(None) };
    vault_for_home(&home)
}

#[cfg(target_os = "macos")]
fn vault_for_home(home: &Path) -> io::Result<Option<PathBuf>> {
    let Ok(text) = fs::read_to_string(home.join(".config/cortexos/data-home")) else { return Ok(None) };
    let vault = PathBuf::from(text.trim());
    if !vault.is_absolute() {
        return Ok(None);
    }
    if !vault.join(".cortexos-vault").is_file() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("The cortexOS vault at {} is locked. Run: cortex-vault unlock", vault.display())));
    }
    Ok(Some(vault))
}

fn platform_data_root() -> io::Result<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        if let Some(override_dir) = env::var_os("CORTEXOS_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
        {
            return Ok(override_dir);
        }
        // An encrypted vault, when one is configured: ~/.config/cortexos/data-home names its mount
        // point. Fail closed while it is locked, so nothing is ever written outside it.
        if let Some(vault) = configured_vault()? {
            return Ok(vault);
        }
        return env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .map(|home| home.join("Library/Application Support"))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Set HOME"));
    }
    #[cfg(target_os = "windows")]
    {
        return env::var_os("LOCALAPPDATA")
            .or_else(|| env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("AppData\\Local").into_os_string()))
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Set LOCALAPPDATA"));
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| {
                env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|path| path.is_absolute())
                    .map(|home| home.join(".local/share"))
            })
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Set HOME or XDG_DATA_HOME"))
    }
}

fn apply_os_indexer_exclusions(directory: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        touch_marker(&directory.join(".nomedia"))?;
        exclude_from_baloo(directory);
    }
    #[cfg(target_os = "macos")]
    {
        // Spotlight skips directories containing `.metadata_never_index`.
        touch_marker(&directory.join(".metadata_never_index"))?;
    }
    #[cfg(target_os = "windows")]
    {
        // Mark the directory not content-indexed for Windows Search without requiring elevation.
        let _ = Command::new("attrib")
            .args(["+I"])
            .arg(directory)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn touch_marker(marker: &Path) -> io::Result<()> {
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(marker)
    {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            check_record_member(marker, false)
        }
        Err(error) => Err(error),
    }
}

fn check_record_member(path: &Path, directory: bool) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if (directory && metadata.is_dir()) || (!directory && metadata.is_file()) => {
            Ok(())
        }
        Err(error) if !directory && error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Unexpected file type at {}", path.display()),
        )),
    }
}

pub fn check_sync_location(path: &Path) -> io::Result<()> {
    if env::var_os("CORTEXOS_ALLOW_SYNCED_RECORD").as_deref() == Some("1".as_ref()) {
        return Ok(());
    }
    // Check lexical and resolved ancestors, including when the database has not been created.
    let path = std::path::absolute(path)?;
    for candidate in path.ancestors() {
        if known_sync_component(candidate)
            || candidate
                .canonicalize()
                .is_ok_and(|p| known_sync_component(&p))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Record path appears to be cloud-synced. Set CORTEXOS_ALLOW_SYNCED_RECORD=1 to override.",
            ));
        }
    }
    Ok(())
}

fn known_sync_component(path: &Path) -> bool {
    path.components().any(|component| {
        matches!(
            component
                .as_os_str()
                .to_str()
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "dropbox"
                | "onedrive"
                | "google drive"
                | "google-drive"
                | "icloud drive"
                | "mobile documents"
                | "nextcloud"
                | "cloudstorage"
        )
    })
}

/// Returns configured OS indexer exclusions without asserting what an index already contains.
/// On Linux: (gnome_marker, baloo_excluded).
/// On macOS: (spotlight_marker, None).
/// On Windows: (windows_not_indexed, None).
pub fn index_exclusions(database: &Path) -> (bool, Option<bool>) {
    let Ok(database) = std::path::absolute(database) else {
        return (false, None);
    };
    let Some(directory) = database
        .parent()
        .and_then(|parent| parent.canonicalize().ok())
    else {
        return (false, None);
    };

    #[cfg(target_os = "linux")]
    {
        let marker =
            fs::symlink_metadata(directory.join(".nomedia")).is_ok_and(|file| file.is_file());
        let baloo = baloo_exclusions().map(|(_, output)| has_baloo_exclusion(&directory, &output));
        (marker, baloo)
    }
    #[cfg(target_os = "macos")]
    {
        let marker = fs::symlink_metadata(directory.join(".metadata_never_index"))
            .is_ok_and(|file| file.is_file());
        (marker, None)
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_NOT_CONTENT_INDEXED: u32 = 0x2000;
        let excluded = fs::metadata(&directory)
            .is_ok_and(|meta| (meta.file_attributes() & FILE_ATTRIBUTE_NOT_CONTENT_INDEXED) != 0);
        (excluded, None)
    }
}

#[cfg(target_os = "linux")]
fn exclude_from_baloo(directory: &Path) {
    if let Some((program, output)) = baloo_exclusions() {
        if !has_baloo_exclusion(directory, &output) {
            // Baloo validates the path and updates its own configuration.
            let _ = Command::new(program)
                .args(["config", "add", "excludeFolders"])
                .arg(directory)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

#[cfg(target_os = "linux")]
fn baloo_exclusions() -> Option<(&'static str, String)> {
    ["balooctl6", "balooctl"].into_iter().find_map(|program| {
        let output = Command::new(program)
            .args(["config", "list", "excludeFolders"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        Some((program, String::from_utf8(output.stdout).ok()?))
    })
}

#[cfg(target_os = "linux")]
fn has_baloo_exclusion(directory: &Path, output: &str) -> bool {
    output
        .lines()
        .filter_map(|line| line.strip_prefix("    "))
        .any(|line| {
            let excluded = Path::new(line);
            excluded.is_absolute() && directory.starts_with(excluded)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn a_configured_vault_is_used_only_while_mounted() {
        let home = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        // No pointer file: the normal location applies.
        assert_eq!(vault_for_home(home.path()).unwrap(), None);
        fs::create_dir_all(home.path().join(".config/cortexos")).unwrap();
        fs::write(home.path().join(".config/cortexos/data-home"), format!("{}\n", vault.path().display())).unwrap();
        // Pointer set but the marker is missing (volume not mounted): refuse rather than fall back.
        let error = vault_for_home(home.path()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        // Mounted: the vault is the data home.
        fs::write(vault.path().join(".cortexos-vault"), b"").unwrap();
        assert_eq!(vault_for_home(home.path()).unwrap(), Some(vault.path().to_path_buf()));
    }

    #[test]
    fn detects_known_cloud_sync_roots_across_platforms() {
        assert!(known_sync_component(Path::new("/Users/alex/Library/Mobile Documents/com~apple~CloudDocs/record.db")));
        assert!(known_sync_component(Path::new("/Users/alex/Library/CloudStorage/Dropbox/record.db")));
        assert!(known_sync_component(Path::new("/home/alex/OneDrive/cortexos/record.db")));
        assert!(!known_sync_component(Path::new("/Users/alex/Library/Application Support/cortexos/record.db")));
    }

    #[test]
    fn adopts_a_record_from_the_previous_name_once() {
        let base = tempfile::tempdir().unwrap();
        let previous = base.path().join("corpusbrain");
        fs::create_dir(&previous).unwrap();
        fs::write(previous.join("record.db"), b"record").unwrap();
        let directory = base.path().join("cortexos");

        adopt_previous_directory(base.path(), &directory).unwrap();
        assert_eq!(fs::read(directory.join("record.db")).unwrap(), b"record");
        assert!(!previous.exists());

        // A record already under the new name is never replaced.
        fs::create_dir(&previous).unwrap();
        fs::write(previous.join("record.db"), b"older").unwrap();
        adopt_previous_directory(base.path(), &directory).unwrap();
        assert_eq!(fs::read(directory.join("record.db")).unwrap(), b"record");
        assert!(previous.exists());
    }
}
