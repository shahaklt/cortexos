//! Read-only inspection of the Linux block devices that back the record.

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

fn json_command(command: &mut Command) -> Option<Value> {
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}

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
    use serde_json::json;

    #[test]
    fn encrypted_mapping_protects_upstream_disk() {
        assert_eq!(
            inspect(&json!({"type": "crypt", "children": [{"type": "disk"}]})),
            Encryption::Encrypted
        );
    }

    #[test]
    fn layered_volume_requires_protection_on_every_branch() {
        let volumes =
            |second| json!({"type": "lvm", "children": [{"type": "crypt"}, {"type": second}]});
        assert_eq!(inspect(&volumes("crypt")), Encryption::Encrypted);
        assert_eq!(inspect(&volumes("disk")), Encryption::Unencrypted);
        assert_eq!(inspect(&volumes("loop")), Encryption::Unknown);
    }
}
