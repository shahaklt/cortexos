//! Read-only inspection of disk encryption (LUKS, FileVault, BitLocker) backing the record.

#[cfg(target_os = "linux")]
use serde_json::Value;
use std::{path::Path, process::Command};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Encryption {
    Encrypted,
    Unencrypted,
    Unknown,
}

pub fn status(path: &Path) -> &'static str {
    match probe(path).unwrap_or(Encryption::Unknown) {
        Encryption::Encrypted => "encrypted",
        Encryption::Unencrypted => "unencrypted",
        Encryption::Unknown => "unknown",
    }
}

#[cfg(target_os = "linux")]
fn probe(path: &Path) -> Option<Encryption> {
    let absolute = std::path::absolute(path).ok()?;
    let existing = absolute
        .ancestors()
        .find_map(|path| path.canonicalize().ok())?;
    let mount = json_command(
        Command::new("findmnt")
            .args([
                "--json",
                "--noheadings",
                "--output",
                "SOURCE,SOURCES",
                "--target",
            ])
            .arg(existing),
    )?;
    let filesystem = mount["filesystems"].as_array()?.first()?;
    let mut devices = vec![filesystem["source"].as_str()?];
    if let Some(sources) = filesystem["sources"].as_array() {
        devices.extend(sources.iter().filter_map(Value::as_str));
    }
    devices.iter_mut().for_each(|source| {
        *source = source.split_once('[').map_or(*source, |(device, _)| device);
    });
    devices.sort_unstable();
    devices.dedup();
    Some(combine(devices.into_iter().map(|device| {
        if !device.starts_with("/dev/") {
            return Encryption::Unknown;
        }
        json_command(Command::new("lsblk").args([
            "--json",
            "--inverse",
            "--output",
            "NAME,TYPE",
            "--",
            device,
        ]))
        .and_then(|layout| {
            layout["blockdevices"]
                .as_array()
                .map(|nodes| combine(nodes.iter().map(inspect)))
        })
        .unwrap_or(Encryption::Unknown)
    })))
}

#[cfg(target_os = "macos")]
fn probe(path: &Path) -> Option<Encryption> {
    let absolute = std::path::absolute(path).ok()?;
    let existing = absolute
        .ancestors()
        .find_map(|candidate| candidate.canonicalize().ok())?;
    // First inspect the specific APFS volume via `diskutil info`, falling back to `fdesetup status`.
    if let Ok(output) = Command::new("diskutil").arg("info").arg(&existing).output() {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            let parsed = parse_macos_diskutil(&text);
            if parsed != Encryption::Unknown {
                return Some(parsed);
            }
        }
    }
    let output = Command::new("fdesetup").arg("status").output().ok()?;
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Some(parse_macos_fdesetup(&combined))
}

#[cfg(target_os = "windows")]
fn probe(path: &Path) -> Option<Encryption> {
    let absolute = std::path::absolute(path).ok()?;
    let drive = windows_drive_letter(&absolute)?;
    if let Ok(output) = Command::new("manage-bde")
        .args(["-status", &drive])
        .output()
    {
        if output.status.success() {
            let parsed = parse_windows_manage_bde(&String::from_utf8_lossy(&output.stdout));
            if parsed != Encryption::Unknown {
                return Some(parsed);
            }
        }
    }
    // Non-elevated fallback via PowerShell Shell.Application ProtectionStatus check.
    let script = format!(
        "(New-Object -ComObject Shell.Application).NameSpace('{drive}\\').Self.ExtendedProperty('System.Volume.BitLockerProtection')"
    );
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .ok()?;
    if !output.status.success() {
        return Some(Encryption::Unknown);
    }
    Some(parse_windows_shell_bitlocker(&String::from_utf8_lossy(
        &output.stdout,
    )))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn probe(_path: &Path) -> Option<Encryption> {
    Some(Encryption::Unknown)
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_fdesetup(output: &str) -> Encryption {
    let lower = output.to_ascii_lowercase();
    if lower.contains("filevault is on") {
        Encryption::Encrypted
    } else if lower.contains("filevault is off") {
        Encryption::Unencrypted
    } else {
        Encryption::Unknown
    }
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_diskutil(output: &str) -> Encryption {
    for line in output.lines() {
        let lower = line.trim().to_ascii_lowercase();
        if let Some(value) = lower.strip_prefix("filevault:") {
            let value = value.trim();
            if value == "yes" {
                return Encryption::Encrypted;
            }
            if value == "no" {
                return Encryption::Unencrypted;
            }
        }
        if let Some(value) = lower.strip_prefix("encrypted:") {
            let value = value.trim();
            if value.starts_with("yes") {
                return Encryption::Encrypted;
            }
            if value.starts_with("no") {
                return Encryption::Unencrypted;
            }
        }
    }
    Encryption::Unknown
}

#[cfg(any(target_os = "windows", test))]
fn windows_drive_letter(path: &Path) -> Option<String> {
    let raw = path.to_str()?;
    let trimmed = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    let mut chars = trimmed.chars();
    let letter = chars.next()?;
    if letter.is_ascii_alphabetic() && chars.next() == Some(':') {
        Some(format!("{letter}:"))
    } else {
        None
    }
}

#[cfg(any(target_os = "windows", test))]
fn parse_windows_manage_bde(output: &str) -> Encryption {
    let mut protection_on = false;
    let mut fully_encrypted = false;
    let mut fully_decrypted = false;
    for line in output.lines() {
        let lower = line.trim().to_ascii_lowercase();
        if lower.starts_with("protection status:") {
            if lower.contains("protection on") {
                protection_on = true;
            } else if lower.contains("protection off") {
                protection_on = false;
            }
        }
        if lower.starts_with("conversion status:") {
            if lower.contains("fully encrypted") || lower.contains("used space only encrypted") {
                fully_encrypted = true;
            } else if lower.contains("fully decrypted") {
                fully_decrypted = true;
            }
        }
    }
    if protection_on && fully_encrypted {
        Encryption::Encrypted
    } else if fully_decrypted || (!protection_on && fully_encrypted) {
        Encryption::Unencrypted
    } else {
        Encryption::Unknown
    }
}

#[cfg(any(target_os = "windows", test))]
fn parse_windows_shell_bitlocker(output: &str) -> Encryption {
    // System.Volume.BitLockerProtection: 1 = On, 2 = Off, 3 = Encrypting, 5 = Suspended, 6 = Locked.
    match output.trim() {
        "1" | "6" => Encryption::Encrypted,
        "2" | "5" => Encryption::Unencrypted,
        _ => Encryption::Unknown,
    }
}

#[cfg(target_os = "linux")]
fn json_command(command: &mut Command) -> Option<Value> {
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}

#[cfg(target_os = "linux")]
fn inspect(node: &Value) -> Encryption {
    if node["type"] == "crypt" {
        return Encryption::Encrypted;
    }
    if let Some(children) = node["children"]
        .as_array()
        .filter(|children| !children.is_empty())
    {
        return combine(children.iter().map(inspect));
    }
    match node["type"].as_str() {
        Some("disk" | "part") => Encryption::Unencrypted,
        _ => Encryption::Unknown,
    }
}

#[cfg(target_os = "linux")]
fn combine(states: impl Iterator<Item = Encryption>) -> Encryption {
    let mut seen = false;
    let mut unknown = false;
    for state in states {
        match state {
            Encryption::Unencrypted => return Encryption::Unencrypted,
            Encryption::Unknown => unknown = true,
            Encryption::Encrypted => {}
        }
        seen = true;
    }
    if seen && !unknown {
        Encryption::Encrypted
    } else {
        Encryption::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn encrypted_mapping_protects_upstream_disk() {
        use serde_json::json;
        assert_eq!(
            inspect(&json!({"type": "crypt", "children": [{"type": "disk"}]})),
            Encryption::Encrypted
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn layered_volume_requires_protection_on_every_branch() {
        use serde_json::json;
        let volumes =
            |second| json!({"type": "lvm", "children": [{"type": "crypt"}, {"type": second}]});
        assert_eq!(inspect(&volumes("crypt")), Encryption::Encrypted);
        assert_eq!(inspect(&volumes("disk")), Encryption::Unencrypted);
        assert_eq!(inspect(&volumes("loop")), Encryption::Unknown);
    }

    #[test]
    fn parses_macos_filevault_and_diskutil_outputs() {
        assert_eq!(parse_macos_fdesetup("FileVault is On.\n"), Encryption::Encrypted);
        assert_eq!(parse_macos_fdesetup("FileVault is Off.\n"), Encryption::Unencrypted);
        assert_eq!(parse_macos_fdesetup("Permission denied"), Encryption::Unknown);
        assert_eq!(
            parse_macos_diskutil("   FileVault:                Yes\n"),
            Encryption::Encrypted
        );
        assert_eq!(
            parse_macos_diskutil("   Encrypted:                No\n"),
            Encryption::Unencrypted
        );
    }

    #[test]
    fn parses_windows_bitlocker_outputs() {
        let encrypted = "Volume C:\n    Conversion Status:    Fully Encrypted\n    Protection Status:    Protection On\n";
        let decrypted = "Volume C:\n    Conversion Status:    Fully Decrypted\n    Protection Status:    Protection Off\n";
        let suspended = "Volume C:\n    Conversion Status:    Fully Encrypted\n    Protection Status:    Protection Off\n";
        assert_eq!(parse_windows_manage_bde(encrypted), Encryption::Encrypted);
        assert_eq!(parse_windows_manage_bde(decrypted), Encryption::Unencrypted);
        assert_eq!(parse_windows_manage_bde(suspended), Encryption::Unencrypted);
        assert_eq!(parse_windows_shell_bitlocker("1\r\n"), Encryption::Encrypted);
        assert_eq!(parse_windows_shell_bitlocker("2\r\n"), Encryption::Unencrypted);
        assert_eq!(windows_drive_letter(Path::new(r"\\?\C:\Users\alex\record.db")).as_deref(), Some("C:"));
    }
}
