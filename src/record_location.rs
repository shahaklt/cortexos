//! Resolve and protect the application-managed Linux record directory.

use std::{
    env, fs, io,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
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
