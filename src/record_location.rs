//! Resolve and protect the application-managed Linux record directory.

use std::{
    env, fs, io,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub fn default_record_path() -> io::Result<PathBuf> {
    let base = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|home| home.join(".local/share"))
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Set HOME or XDG_DATA_HOME"))?;
    check_sync_location(&base)?;
    fs::create_dir_all(&base)?;
    let base = base.canonicalize()?;
    check_sync_location(&base)?;
    let directory = base.join("corpusbrain");
    match fs::DirBuilder::new().mode(0o700).create(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    check_record_member(&directory, true)?;
    let handle = fs::File::open(&directory)?;
    if !handle.metadata()?.is_dir() {
        return Err(io::Error::other("Managed record path is not a directory"));
    }
    handle.set_permissions(fs::Permissions::from_mode(0o700))?;
    for filename in [
        "record.db",
        "record.db-wal",
        "record.db-shm",
        "record.db-journal",
    ] {
        check_record_member(&directory.join(filename), false)?;
    }
    let marker = directory.join(".nomedia");
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
    {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            check_record_member(&marker, false)?;
        }
        Err(error) => return Err(error),
    }
    exclude_from_baloo(&directory);
    Ok(directory.join("record.db"))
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
    if env::var_os("CORPUSBRAIN_ALLOW_SYNCED_RECORD").as_deref() == Some("1".as_ref()) {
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
                "Record path appears to be cloud-synced. Set CORPUSBRAIN_ALLOW_SYNCED_RECORD=1 to override.",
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
                | "nextcloud"
                | "cloudstorage"
        )
    })
}

/// Returns configured exclusions, without asserting what an index already contains.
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
    let marker = fs::symlink_metadata(directory.join(".nomedia")).is_ok_and(|file| file.is_file());
    let baloo = baloo_exclusions().map(|(_, output)| has_baloo_exclusion(&directory, &output));
    (marker, baloo)
}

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

fn has_baloo_exclusion(directory: &Path, output: &str) -> bool {
    output
        .lines()
        .filter_map(|line| line.strip_prefix("    "))
        .any(|line| {
            let excluded = Path::new(line);
            excluded.is_absolute() && directory.starts_with(excluded)
        })
}
