//! Shared cross-platform capability and permission diagnostics for Linux, macOS, and Windows.

use serde::Serialize;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PermissionCheck {
    pub id: &'static str,
    pub label: &'static str,
    pub state: &'static str, // "granted" | "required" | "optional" | "unavailable"
    pub detail: String,
    pub settings_uri: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlatformReport {
    pub os: &'static str,
    pub arch: &'static str,
    pub file_watcher_backend: &'static str,
    pub ambient_backend: &'static str,
    pub screenshot_backend: &'static str,
    pub encryption_backend: &'static str,
    pub indexer_exclusion: &'static str,
    pub requires_elevation: bool,
    pub permissions: Vec<PermissionCheck>,
}

pub fn platform_report(record_path: &Path) -> PlatformReport {
    #[cfg(target_os = "linux")]
    {
        linux_report(record_path)
    }
    #[cfg(target_os = "macos")]
    {
        macos_report(record_path)
    }
    #[cfg(target_os = "windows")]
    {
        windows_report(record_path)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = record_path;
        PlatformReport {
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            file_watcher_backend: "notify",
            ambient_backend: "unsupported",
            screenshot_backend: "unsupported",
            encryption_backend: "unknown",
            indexer_exclusion: "unknown",
            requires_elevation: false,
            permissions: Vec::new(),
        }
    }
}

#[cfg(target_os = "linux")]
fn linux_report(record_path: &Path) -> PlatformReport {
    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
    let is_wayland = session.eq_ignore_ascii_case("wayland")
        || std::env::var_os("WAYLAND_DISPLAY").is_some();
    let (gnome_marker, baloo) = crate::record_location::index_exclusions(record_path);
    PlatformReport {
        os: "linux",
        arch: std::env::consts::ARCH,
        file_watcher_backend: "inotify",
        ambient_backend: if is_wayland {
            "wayland-wlr-or-compositor-adapter"
        } else {
            "x11"
        },
        screenshot_backend: if is_wayland {
            "xdg-desktop-portal-screenshot"
        } else {
            "x11"
        },
        encryption_backend: "luks-findmnt-lsblk",
        indexer_exclusion: "gnome-nomedia-and-baloo",
        requires_elevation: false,
        permissions: vec![
            PermissionCheck {
                id: "session-display",
                label: "Desktop session",
                state: if is_wayland || std::env::var_os("DISPLAY").is_some() {
                    "granted"
                } else {
                    "unavailable"
                },
                detail: if is_wayland {
                    "Wayland session detected; global shortcut and screenshots use XDG portals."
                        .into()
                } else if std::env::var_os("DISPLAY").is_some() {
                    "X11 display detected.".into()
                } else {
                    "No active graphical display session detected.".into()
                },
                settings_uri: None,
            },
            PermissionCheck {
                id: "indexer-exclusion",
                label: "OS search exclusion",
                state: if gnome_marker && baloo != Some(false) {
                    "granted"
                } else {
                    "optional"
                },
                detail: format!("GNOME .nomedia={gnome_marker}, KDE Baloo={baloo:?}"),
                settings_uri: None,
            },
        ],
    }
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn macos_permission_catalog(
    fda_granted: bool,
    spotlight_excluded: bool,
    filevault_status: &str,
) -> Vec<PermissionCheck> {
    vec![
        PermissionCheck {
            id: "full-disk-access",
            label: "Full Disk Access",
            state: if fda_granted { "granted" } else { "optional" },
            detail: if fda_granted {
                "Safari history and protected app databases are readable.".into()
            } else {
                "Required only for Safari history backfill and Mail/Messages archives.".into()
            },
            settings_uri: Some(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles",
            ),
        },
        PermissionCheck {
            id: "accessibility",
            label: "Accessibility",
            state: "optional",
            detail: "Required only for active window title capture via NSWorkspace/AXUIElement."
                .into(),
            settings_uri: Some(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
            ),
        },
        PermissionCheck {
            id: "screen-recording",
            label: "Screen Recording",
            state: "optional",
            detail: "Required only when opted-in ambient screenshots are enabled.".into(),
            settings_uri: Some(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
            ),
        },
        PermissionCheck {
            id: "spotlight-exclusion",
            label: "Spotlight exclusion",
            state: if spotlight_excluded {
                "granted"
            } else {
                "optional"
            },
            detail: if spotlight_excluded {
                ".metadata_never_index marker present in record directory.".into()
            } else {
                ".metadata_never_index marker missing in record directory.".into()
            },
            settings_uri: Some(
                "x-apple.systempreferences:com.apple.Spotlight-Settings.extension",
            ),
        },
        PermissionCheck {
            id: "filevault",
            label: "FileVault encryption",
            state: if filevault_status == "encrypted" {
                "granted"
            } else {
                "required"
            },
            detail: format!("Volume FileVault status: {filevault_status}."),
            settings_uri: Some(
                "x-apple.systempreferences:com.apple.preference.security?FDE",
            ),
        },
    ]
}

#[cfg(target_os = "macos")]
fn macos_report(record_path: &Path) -> PlatformReport {
    let fda_granted = std::env::var_os("HOME")
        .map(|home| Path::new(&home).join("Library/Safari/History.db"))
        .is_some_and(|safari| std::fs::File::open(safari).is_ok());
    let (spotlight_excluded, _) = crate::record_location::index_exclusions(record_path);
    let filevault = crate::record_encryption::status(record_path);
    PlatformReport {
        os: "macos",
        arch: std::env::consts::ARCH,
        file_watcher_backend: "fsevents",
        ambient_backend: "nsworkspace-accessibility",
        screenshot_backend: "screencapturekit",
        encryption_backend: "filevault-diskutil-fdesetup",
        indexer_exclusion: "spotlight-metadata-never-index",
        requires_elevation: false,
        permissions: macos_permission_catalog(fda_granted, spotlight_excluded, filevault),
    }
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn windows_permission_catalog(
    psreadline_found: bool,
    search_excluded: bool,
    bitlocker_status: &str,
) -> Vec<PermissionCheck> {
    vec![
        PermissionCheck {
            id: "psreadline-history",
            label: "PowerShell PSReadLine history",
            state: if psreadline_found {
                "granted"
            } else {
                "optional"
            },
            detail: if psreadline_found {
                "ConsoleHost_history.txt located under %APPDATA%\\Microsoft\\Windows\\PowerShell\\PSReadLine."
                    .into()
            } else {
                "PSReadLine history file not found yet; shell backfill starts once created.".into()
            },
            settings_uri: None,
        },
        PermissionCheck {
            id: "windows-search-exclusion",
            label: "Windows Search exclusion",
            state: if search_excluded {
                "granted"
            } else {
                "optional"
            },
            detail: if search_excluded {
                "FILE_ATTRIBUTE_NOT_CONTENT_INDEXED set on record directory.".into()
            } else {
                "Record directory is not marked FILE_ATTRIBUTE_NOT_CONTENT_INDEXED.".into()
            },
            settings_uri: Some("ms-settings:cortana-windowssearch"),
        },
        PermissionCheck {
            id: "bitlocker",
            label: "BitLocker encryption",
            state: if bitlocker_status == "encrypted" {
                "granted"
            } else {
                "required"
            },
            detail: format!("Volume BitLocker status: {bitlocker_status}."),
            settings_uri: Some("ms-settings:deviceencryption"),
        },
    ]
}

#[cfg(target_os = "windows")]
fn windows_report(record_path: &Path) -> PlatformReport {
    let psreadline_found = std::env::var_os("APPDATA")
        .map(|appdata| {
            Path::new(&appdata)
                .join("Microsoft")
                .join("Windows")
                .join("PowerShell")
                .join("PSReadLine")
                .join("ConsoleHost_history.txt")
        })
        .is_some_and(|path| path.is_file());
    let (search_excluded, _) = crate::record_location::index_exclusions(record_path);
    let bitlocker = crate::record_encryption::status(record_path);
    PlatformReport {
        os: "windows",
        arch: std::env::consts::ARCH,
        file_watcher_backend: "read-directory-changes-w",
        ambient_backend: "win-event-foreground-hook",
        screenshot_backend: "print-window-with-ocr-screening",
        encryption_backend: "bitlocker-manage-bde",
        indexer_exclusion: "file-attribute-not-content-indexed",
        requires_elevation: false,
        permissions: windows_permission_catalog(psreadline_found, search_excluded, bitlocker),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conformance_platform_report_never_requires_elevation() {
        let report = platform_report(Path::new("/tmp/corpusbrain-conformance.db"));
        assert!(!report.requires_elevation);
        assert!(!report.file_watcher_backend.is_empty());
        assert!(!report.encryption_backend.is_empty());
    }

    #[test]
    fn conformance_macos_catalog_includes_system_settings_deep_links() {
        let checks = macos_permission_catalog(false, true, "encrypted");
        assert!(checks.iter().any(|c| c.id == "full-disk-access" && c.settings_uri.is_some()));
        assert!(checks.iter().any(|c| c.id == "screen-recording" && c.settings_uri.is_some()));
        assert!(checks.iter().any(|c| c.id == "accessibility" && c.settings_uri.is_some()));
        assert!(checks.iter().any(|c| c.id == "spotlight-exclusion" && c.state == "granted"));
        assert!(checks.iter().any(|c| c.id == "filevault" && c.state == "granted"));
    }

    #[test]
    fn conformance_windows_catalog_covers_psreadline_bitlocker_and_search() {
        let checks = windows_permission_catalog(true, true, "unencrypted");
        assert!(checks.iter().any(|c| c.id == "psreadline-history" && c.state == "granted"));
        assert!(checks.iter().any(|c| c.id == "windows-search-exclusion" && c.state == "granted"));
        assert!(checks.iter().any(|c| c.id == "bitlocker" && c.state == "required"));
    }
}
