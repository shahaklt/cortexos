//! System events as T3: boot, shutdown, sleep and wake, VPN up and down, and Docker container
//! starts and stops. Like every ambient signal they are never kept as raw events: each becomes a
//! short label on its five-minute moment (at most eight distinct labels per moment), so they show
//! in the ribbon density and on the moment card and expire with T3 retention.
//!
//! Collection is incremental from a checkpoint in settings. On Windows boot, shutdown, sleep and
//! wake come from the System event log (wevtutil); VPN state from the network adapters; Docker from
//! `docker events` when the CLI and daemon are available. Linux reports boot from /proc/stat and
//! Docker the same way.

use crate::Record;
use crate::source::SourceResult;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use std::process::{Command, Stdio};

const MAX_LABELS: usize = 8;

#[derive(Debug, Default, Serialize)]
pub struct SystemReport {
    pub collected: u64,
    pub stored: u64,
    pub since: i64,
    pub until: i64,
    pub sources: Vec<String>,
}

/// Windows System log events worth a label, by provider and id.
#[cfg_attr(not(windows), allow(dead_code))] // Used by Windows capture; tested everywhere.
pub(crate) fn power_label(provider: &str, id: u32) -> Option<&'static str> {
    match (provider, id) {
        ("Microsoft-Windows-Kernel-General", 12) => Some("System started"),
        ("Microsoft-Windows-Kernel-General", 13) => Some("System shut down"),
        ("Microsoft-Windows-Kernel-Power", 42) => Some("Went to sleep"),
        ("Microsoft-Windows-Kernel-Power", 107) => Some("Resumed from sleep"),
        ("Microsoft-Windows-Power-Troubleshooter", 1) => Some("Woke up"),
        _ => None,
    }
}

/// Parse wevtutil XML output into (time, label) pairs.
#[cfg_attr(not(windows), allow(dead_code))] // Used by Windows capture; tested everywhere.
pub(crate) fn parse_event_log(xml: &str) -> Vec<(i64, String)> {
    let mut events = Vec::new();
    for event in xml.split("<Event ").skip(1) {
        let attribute = |tag: &str, name: &str| -> Option<String> {
            let at = event.find(&format!("<{tag} "))?;
            let rest = &event[at..];
            let key = rest.find(&format!("{name}="))? + name.len() + 1;
            let quote = rest[key..].chars().next()?;
            let value = &rest[key + 1..];
            Some(value[..value.find(quote)?].to_owned())
        };
        let element = |tag: &str| -> Option<String> {
            let open = event.find(&format!("<{tag}>"))? + tag.len() + 2;
            let close = event[open..].find('<')?;
            Some(event[open..open + close].to_owned())
        };
        let (Some(provider), Some(id), Some(time)) = (attribute("Provider", "Name"), element("EventID"), attribute("TimeCreated", "SystemTime")) else {
            continue;
        };
        let Ok(id) = id.trim().parse::<u32>() else { continue };
        if let (Some(label), Some(at)) = (power_label(&provider, id), crate::ai_chats::parse_time(&time)) {
            events.push((at, label.to_owned()));
        }
    }
    events
}

/// `docker events --format '{{json .}}'` lines into labels.
pub(crate) fn parse_docker(lines: &str) -> Vec<(i64, String)> {
    lines
        .lines()
        .filter_map(|line| {
            let value: serde_json::Value = serde_json::from_str(line).ok()?;
            let action = value["Action"].as_str().or(value["status"].as_str())?;
            let verb = match action {
                "start" => "started",
                "stop" => "stopped",
                "die" => "exited",
                _ => return None,
            };
            let name = value["Actor"]["Attributes"]["name"].as_str().unwrap_or("container");
            let at = value["time"].as_i64()?;
            Some((at, format!("Docker {name} {verb}")))
        })
        .collect()
}

fn docker_events(since: i64, until: i64) -> Option<Vec<(i64, String)>> {
    let output = Command::new("docker")
        .args(["events", "--since", &since.to_string(), "--until", &until.to_string(), "--format", "{{json .}}",
               "--filter", "type=container", "--filter", "event=start", "--filter", "event=stop", "--filter", "event=die"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output.status.success().then(|| parse_docker(&String::from_utf8_lossy(&output.stdout)))
}

#[cfg(target_os = "windows")]
fn power_events(since: i64) -> Option<Vec<(i64, String)>> {
    let query = "*[System[(EventID=12 or EventID=13 or EventID=42 or EventID=107 or EventID=1)]]";
    let output = Command::new("wevtutil")
        .args(["qe", "System", &format!("/q:{query}"), "/f:xml", "/c:500", "/rd:true"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| parse_event_log(&String::from_utf8_lossy(&output.stdout)).into_iter().filter(|(at, _)| *at > since).collect())
}

#[cfg(target_os = "linux")]
fn power_events(since: i64) -> Option<Vec<(i64, String)>> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let boot: i64 = stat.lines().find_map(|line| line.strip_prefix("btime "))?.trim().parse().ok()?;
    Some(if boot > since { vec![(boot, "System started".to_owned())] } else { Vec::new() })
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn power_events(_: i64) -> Option<Vec<(i64, String)>> {
    None
}

/// Names of VPN adapters that are up right now.
#[cfg(target_os = "windows")]
fn vpn_adapters() -> Option<Vec<String>> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH};
    const IF_OPER_STATUS_UP: i32 = 1;
    let mut size: u32 = 32 * 1024;
    let mut buffer = vec![0u8; size as usize];
    // SAFETY: the buffer is sized by the call itself on overflow and walked only within it.
    unsafe {
        let mut result = GetAdaptersAddresses(0, GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST, std::ptr::null(), buffer.as_mut_ptr().cast(), &mut size);
        if result == 111 {
            buffer = vec![0u8; size as usize];
            result = GetAdaptersAddresses(0, GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST, std::ptr::null(), buffer.as_mut_ptr().cast(), &mut size);
        }
        if result != 0 {
            return None;
        }
        let mut names = Vec::new();
        let mut adapter = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        while !adapter.is_null() {
            let item = &*adapter;
            let wide = |pointer: *const u16| {
                if pointer.is_null() {
                    return String::new();
                }
                let mut length = 0;
                while *pointer.add(length) != 0 {
                    length += 1;
                }
                String::from_utf16_lossy(std::slice::from_raw_parts(pointer, length))
            };
            let description = wide(item.Description);
            let friendly = wide(item.FriendlyName);
            let lower = format!("{description} {friendly}").to_lowercase();
            let vpn_type = matches!(item.IfType, 23 | 131); // PPP, tunnel
            let vpn_name = ["vpn", "wireguard", "openvpn", "tap-windows", "anyconnect", "globalprotect", "tailscale", "zerotier", "nordlynx", "proton", "mullvad", "fortinet"]
                .iter()
                .any(|word| lower.contains(word));
            if item.OperStatus == IF_OPER_STATUS_UP && (vpn_name || (vpn_type && !lower.contains("loopback") && !lower.contains("teredo"))) {
                names.push(friendly);
            }
            adapter = item.Next;
        }
        names.sort();
        Some(names)
    }
}

#[cfg(not(target_os = "windows"))]
fn vpn_adapters() -> Option<Vec<String>> {
    // Interfaces named like VPN tunnels that are up.
    let entries = std::fs::read_dir("/sys/class/net").ok()?;
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.file_name().to_string_lossy().into_owned()))
        .filter(|name| ["tun", "wg", "ppp", "tailscale", "nordlynx", "proton"].iter().any(|prefix| name.starts_with(prefix)))
        .filter(|name| std::fs::read_to_string(format!("/sys/class/net/{name}/operstate")).map_or(true, |state| state.trim() != "down"))
        .collect();
    names.sort();
    Some(names)
}

impl Record {
    /// Roll labels into their five-minute moments, honouring pause and discarded windows.
    pub fn store_system_events(&self, events: &[(i64, String)]) -> SourceResult<u64> {
        let mut writer = self.writer.lock().unwrap();
        let transaction = writer.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if crate::source::capture_paused(&transaction)? || crate::source::source_paused(&transaction, "system-events")? {
            return Ok(0);
        }
        let mut stored = 0;
        for (at, label) in events {
            if crate::source::capture_discarded(&transaction, *at)? {
                continue;
            }
            let start = at.div_euclid(300) * 300;
            let current: Option<String> =
                transaction.query_row("SELECT system_events FROM moments WHERE start = ?1", [start], |row| row.get(0)).optional()?;
            let mut labels: Vec<String> = current.and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default();
            if labels.contains(label) || labels.len() >= MAX_LABELS {
                continue;
            }
            labels.push(label.clone());
            transaction.execute(
                "INSERT INTO moments (start, end, dominant_app, dominant_title, titles_json, screenshot_ids, keystrokes, idle_seconds, system_events)
                 VALUES (?1, ?1 + 300, '', '', '[]', '[]', 0, 0, ?2)
                 ON CONFLICT(start) DO UPDATE SET system_events = excluded.system_events",
                params![start, serde_json::to_string(&labels)?],
            )?;
            stored += 1;
        }
        transaction.commit()?;
        Ok(stored)
    }

    /// Collect everything new since the last run (or `backfill_days` back on the first run).
    pub fn collect_system_events(&self, backfill_days: i64) -> SourceResult<SystemReport> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
        let checkpoint: Option<i64> = self.read(|db| {
            db.query_row("SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'system_events_since'", [], |row| row.get(0)).optional()
        })?;
        let since = checkpoint.unwrap_or(now - backfill_days.clamp(0, 90) * 86_400);
        let mut report = SystemReport { since, until: now, ..SystemReport::default() };
        let mut events = Vec::new();
        if let Some(found) = power_events(since) {
            report.sources.push("power".into());
            events.extend(found);
        }
        if let Some(found) = docker_events(since, now) {
            report.sources.push("docker".into());
            events.extend(found);
        }
        if let Some(up) = vpn_adapters() {
            report.sources.push("vpn".into());
            let previous: Vec<String> = self.read(|db| {
                db.query_row("SELECT value FROM settings WHERE key = 'system_events_vpn'", [], |row| row.get::<_, String>(0)).optional()
            })?
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
            // Transitions only: the first run records the current state without inventing events.
            if checkpoint.is_some() {
                events.extend(up.iter().filter(|name| !previous.contains(name)).map(|name| (now, format!("VPN {name} connected"))));
                events.extend(previous.iter().filter(|name| !up.contains(name)).map(|name| (now, format!("VPN {name} disconnected"))));
            }
            let writer = self.writer.lock().unwrap();
            writer.execute(
                "INSERT INTO settings(key, value) VALUES ('system_events_vpn', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [serde_json::to_string(&up)?],
            )?;
        }
        events.sort();
        report.collected = events.len() as u64;
        report.stored = self.store_system_events(&events)?;
        let writer = self.writer.lock().unwrap();
        writer.execute(
            "INSERT INTO settings(key, value) VALUES ('system_events_since', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [now.to_string()],
        )?;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_log_and_docker_lines_become_labels() {
        let xml = "<Events><Event xmlns='x'><System><Provider Name='Microsoft-Windows-Kernel-Power' Guid='{g}'/><EventID>42</EventID><TimeCreated SystemTime='2026-12-05T21:00:00.000Z'/></System></Event>\
                   <Event xmlns='x'><System><Provider Name='Microsoft-Windows-Kernel-General' Guid='{g}'/><EventID>1</EventID><TimeCreated SystemTime='2026-12-05T21:01:00.000Z'/></System></Event>\
                   <Event xmlns='x'><System><Provider Name='Microsoft-Windows-Kernel-General' Guid='{g}'/><EventID>12</EventID><TimeCreated SystemTime='2026-12-05T21:02:00.000Z'/></System></Event></Events>";
        let events = parse_event_log(xml);
        assert_eq!(events, vec![(1_796_504_400, "Went to sleep".to_owned()), (1_796_504_520, "System started".to_owned())]);
        let docker = "{\"status\":\"start\",\"Action\":\"start\",\"Actor\":{\"Attributes\":{\"name\":\"tide-db\"}},\"time\":1796504600}\n{\"Action\":\"exec_start\",\"time\":1}\n";
        assert_eq!(parse_docker(docker), vec![(1_796_504_600, "Docker tide-db started".to_owned())]);
    }

    #[test]
    fn labels_roll_into_moments_without_duplicates_or_raw_rows() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let at = 1_796_504_400;
        let events = vec![(at, "Went to sleep".to_owned()), (at + 10, "Went to sleep".to_owned()), (at + 60, "Docker tide-db started".to_owned())];
        assert_eq!(record.store_system_events(&events).unwrap(), 2);
        let moment = record.moment_at(at).unwrap().unwrap();
        assert_eq!(moment.system_events, vec!["Went to sleep", "Docker tide-db started"]);
        // No raw event table: the only trace is the moment.
        let tables: i64 = record
            .read(|db| db.query_row("SELECT count(*) FROM sqlite_master WHERE name LIKE '%system_event%' AND type = 'table'", [], |row| row.get(0)))
            .unwrap();
        assert_eq!(tables, 0);
        record.set_source_paused("system-events", true).unwrap();
        assert_eq!(record.store_system_events(&[(at + 900, "System started".to_owned())]).unwrap(), 0);
    }
}
