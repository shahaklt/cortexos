//! Keeps capture out of the way: the capture process asks the OS to schedule it only after
//! everything else (games included), and capture sources back off while a full-screen app runs.
//!
//! - Windows: idle priority class plus background processing mode (lowest CPU, I/O and memory
//!   priority) plus EcoQoS, so Windows runs it on efficiency cores at low clocks.
//! - Linux: SCHED_IDLE, which only runs when a core would otherwise be idle.
//! - macOS: nice 10.
//!
//! None of these need elevation; a process may always lower its own priority.

/// Lowers this process's priority for the rest of its life. Failures are ignored: capture still
/// works at normal priority.
pub fn enter_background() {
    #[cfg(target_os = "windows")]
    // SAFETY: both calls act on the current process with a caller-owned, correctly sized struct.
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, IDLE_PRIORITY_CLASS, PROCESS_MODE_BACKGROUND_BEGIN, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling,
            SetPriorityClass, SetProcessInformation,
        };
        let process = GetCurrentProcess();
        // Background mode lowers I/O and memory priority but resets the class, so the idle
        // class for CPU comes after it.
        SetPriorityClass(process, PROCESS_MODE_BACKGROUND_BEGIN);
        SetPriorityClass(process, IDLE_PRIORITY_CLASS);
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        };
        SetProcessInformation(
            process,
            ProcessPowerThrottling,
            (&state as *const PROCESS_POWER_THROTTLING_STATE).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
    }
    #[cfg(target_os = "linux")]
    // SAFETY: plain syscalls on the current process with a zeroed sched_param.
    unsafe {
        let param: libc::sched_param = std::mem::zeroed();
        if libc::sched_setscheduler(0, libc::SCHED_IDLE, &param) != 0 {
            libc::setpriority(libc::PRIO_PROCESS, 0, 19);
        }
    }
    #[cfg(target_os = "macos")]
    // SAFETY: plain syscall on the current process.
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
    }
}

/// A window rectangle as (left, top, right, bottom).
pub type Rect = (i32, i32, i32, i32);

/// True when a window covers its whole monitor: a game, a full-screen video or a presentation.
/// Borderless windows count as well as exclusive full screen. A window may overhang the monitor
/// by its invisible borders, so covering is enough.
pub fn covers_monitor(window: Rect, monitor: Rect) -> bool {
    let (width, height) = (monitor.2 - monitor.0, monitor.3 - monitor.1);
    width > 0
        && height > 0
        && window.0 <= monitor.0
        && window.1 <= monitor.1
        && window.2 >= monitor.2
        && window.3 >= monitor.3
}

/// Shell windows that cover the screen but are not an app in use.
pub fn is_shell_window(class: &str) -> bool {
    matches!(class, "Progman" | "WorkerW" | "Shell_TrayWnd" | "Windows.UI.Core.CoreWindow")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_screen_detection() {
        let monitor = (0, 0, 2560, 1440);
        assert!(covers_monitor((0, 0, 2560, 1440), monitor));
        // Maximised windows keep the taskbar visible, so they are not full screen.
        assert!(!covers_monitor((-8, -8, 2568, 1400), monitor));
        // Invisible borders overhang the monitor.
        assert!(covers_monitor((-8, -8, 2568, 1448), monitor));
        // A second monitor to the right.
        assert!(covers_monitor((2560, 0, 4480, 1080), (2560, 0, 4480, 1080)));
        assert!(!covers_monitor((0, 0, 1920, 1080), monitor));
        assert!(is_shell_window("Progman") && !is_shell_window("UnrealWindow"));
    }
}
