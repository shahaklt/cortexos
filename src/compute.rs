//! Is the computer free? Background model work (auto-tagging) only runs when nothing important
//! needs the machine: no game in front, the processor and graphics card mostly idle, and not on
//! battery. Every check is cheap: one second of processor counters, and one `nvidia-smi` query
//! where an NVIDIA card is present.

use crate::Record;
use serde::Serialize;
use std::time::Duration;

/// Above this share of processor time in use, something is working (a build, a render, a game).
pub const CPU_BUSY: f64 = 25.0;
/// Above this graphics-card use, something is rendering or playing.
pub const GPU_BUSY: f64 = 20.0;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Load {
    pub cpu_percent: Option<f64>,
    pub gpu_percent: Option<f64>,
    pub on_battery: bool,
    pub game_in_front: bool,
}

impl Load {
    /// None when the machine is free, or the reason it is busy.
    pub fn busy(&self) -> Option<String> {
        if self.game_in_front {
            return Some("a game is in front".into());
        }
        if self.on_battery {
            return Some("on battery".into());
        }
        if let Some(cpu) = self.cpu_percent.filter(|cpu| *cpu > CPU_BUSY) {
            return Some(format!("processor {cpu:.0}% busy"));
        }
        if let Some(gpu) = self.gpu_percent.filter(|gpu| *gpu > GPU_BUSY) {
            return Some(format!("graphics card {gpu:.0}% busy"));
        }
        None
    }
}

/// A command with no console window, so background checks never flash one.
pub(crate) fn quiet(program: &str) -> std::process::Command {
    #[allow(unused_mut)]
    let mut command = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(windows)]
fn cpu_percent() -> Option<f64> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetSystemTimes;
    fn sample() -> Option<(u64, u64)> {
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut idle, mut kernel, mut user) = (zero, zero, zero);
        // SAFETY: fills three caller-owned structs.
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return None;
        }
        let value = |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
        // Kernel time includes idle time.
        Some((value(idle), value(kernel) + value(user)))
    }
    let (idle_a, total_a) = sample()?;
    std::thread::sleep(Duration::from_secs(1));
    let (idle_b, total_b) = sample()?;
    let total = total_b.saturating_sub(total_a);
    (total > 0).then(|| 100.0 * (1.0 - idle_b.saturating_sub(idle_a) as f64 / total as f64))
}

#[cfg(target_os = "linux")]
fn cpu_percent() -> Option<f64> {
    fn sample() -> Option<(u64, u64)> {
        let stat = std::fs::read_to_string("/proc/stat").ok()?;
        let values: Vec<u64> = stat.lines().next()?.split_whitespace().skip(1).filter_map(|v| v.parse().ok()).collect();
        // idle + iowait count as idle.
        let idle = values.get(3)? + values.get(4).copied().unwrap_or(0);
        Some((idle, values.iter().sum()))
    }
    let (idle_a, total_a) = sample()?;
    std::thread::sleep(Duration::from_secs(1));
    let (idle_b, total_b) = sample()?;
    let total = total_b.saturating_sub(total_a);
    (total > 0).then(|| 100.0 * (1.0 - idle_b.saturating_sub(idle_a) as f64 / total as f64))
}

#[cfg(target_os = "macos")]
fn cpu_percent() -> Option<f64> {
    // The one-minute load average per core, as a share.
    let mut load = [0f64; 3];
    // SAFETY: writes at most three doubles into a caller-owned array.
    if unsafe { libc::getloadavg(load.as_mut_ptr(), 1) } < 1 {
        return None;
    }
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    Some((100.0 * load[0] / cores).min(100.0))
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn cpu_percent() -> Option<f64> {
    None
}

/// Graphics-card use from `nvidia-smi`, where there is one; the busiest card counts.
fn gpu_percent() -> Option<f64> {
    if cfg!(target_os = "macos") {
        return None;
    }
    let output = quiet("nvidia-smi").args(["--query-gpu=utilization.gpu", "--format=csv,noheader,nounits"]).output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout).lines().filter_map(|line| line.trim().parse::<f64>().ok()).reduce(f64::max)
}

fn on_battery() -> bool {
    #[cfg(windows)]
    return crate::windows_capture::on_battery();
    #[cfg(target_os = "linux")]
    return crate::ambient::on_battery();
    #[allow(unreachable_code)]
    false
}

impl Record {
    /// Whether a game was the main window in the last ten minutes, on this device.
    pub fn game_in_front(&self, now: i64) -> rusqlite::Result<bool> {
        self.read(|db| {
            db.query_row(
                "SELECT EXISTS (SELECT 1 FROM moments m JOIN app_kinds k ON k.app = m.dominant_app AND k.kind = 'game'
                                WHERE m.start >= ?1 AND m.idle_seconds < 300)",
                [now - 600],
                |row| row.get(0),
            )
        })
    }

    /// The machine's load now (takes about a second).
    pub fn machine_load(&self, now: i64) -> rusqlite::Result<Load> {
        Ok(Load { cpu_percent: cpu_percent(), gpu_percent: gpu_percent(), on_battery: on_battery(), game_in_front: self.game_in_front(now)? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_reasons() {
        assert_eq!(Load::default().busy(), None);
        assert_eq!(Load { cpu_percent: Some(12.0), gpu_percent: Some(3.0), ..Load::default() }.busy(), None);
        assert_eq!(Load { cpu_percent: Some(60.0), ..Load::default() }.busy().as_deref(), Some("processor 60% busy"));
        assert_eq!(Load { gpu_percent: Some(97.0), ..Load::default() }.busy().as_deref(), Some("graphics card 97% busy"));
        assert_eq!(Load { game_in_front: true, cpu_percent: Some(1.0), ..Load::default() }.busy().as_deref(), Some("a game is in front"));
    }

    #[test]
    fn a_recent_game_moment_makes_the_machine_busy() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        record.set_app_kind("eldenring", Some("game")).unwrap();
        record.writer.lock().unwrap().execute(
            "INSERT INTO moments (start, end, dominant_app, dominant_title, titles_json, screenshot_ids, keystrokes, idle_seconds)
             VALUES (9900, 10200, 'eldenring', '', '[]', '[]', 0, 0)", []).unwrap();
        assert!(record.game_in_front(10_000).unwrap());
        assert!(!record.game_in_front(20_000).unwrap());
    }
}
