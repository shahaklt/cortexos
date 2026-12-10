//! Background recording: one low-priority process (`--watch-all`) that runs everything this
//! device has turned on, started at sign-in for the current user only.
//!
//! - Focus, idle and clipboard capture for this OS (Windows; Wayland, KDE/GNOME or X11 on Linux).
//! - Browser and shell history, found where each browser and shell keeps it, read only when the
//!   file changed and only past the last visit imported.
//! - Conversations with coding agents (Claude Code, Codex, Antigravity): transcripts that changed
//!   since the last pass.
//! - File activity in Documents and Desktop (what changed, with a short excerpt of text files).
//! - Google documents, when the user connected Google.
//! - Device links: serves spokes when this device is a hub, syncs when it has a hub.
//!
//! Each part restarts itself after an error, so one failure (a compositor restart, a hub out of
//! reach) never stops the others. Pausing capture or a source still works as everywhere else.
//! `cortexos background install` registers it per user, without elevation: a scheduled task on
//! Windows, an XDG autostart entry on Linux, a LaunchAgent on macOS. `uninstall` removes it.

use crate::Record;
use std::path::{Path, PathBuf};
use std::time::Duration;

const TASK: &str = r"\cortexos\Background";
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

/// Runs every enabled part until the process ends.
pub fn run_all(record: &Record) {
    crate::low_load::enter_background();
    std::thread::scope(|scope| {
        scope.spawn(|| focus_loop(record));
        scope.spawn(|| history_loop(record));
        scope.spawn(|| ai_chat_loop(record));
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
        for folder in ["Documents", "Desktop"] {
            if let Some(root) = home.as_ref().map(|home| home.join(folder)).filter(|root| root.is_dir()) {
                scope.spawn(move || file_loop(record, root));
            }
        }
        if let Some(downloads) = home.as_ref().map(|home| home.join("Downloads")).filter(|root| root.is_dir()) {
            scope.spawn(move || downloads_loop(record, downloads));
        }
        scope.spawn(|| google_loop(record));
        scope.spawn(|| auto_tag_loop(record));
        scope.spawn(|| global_loop(record));
        scope.spawn(|| link_sync_loop(record));
        scope.spawn(|| link_serve_loop(record));
        scope.spawn(|| backup_loop(record));
        scope.spawn(|| skills_loop(record));
        scope.spawn(|| cloud_loop(record));
        scope.spawn(update_loop);
        scope.spawn(|| night_loop(record));
        scope.spawn(|| user_tools_loop(record));
        #[cfg(windows)]
        scope.spawn(|| crate::screen_grab::hotkey_loop(record));
    });
}

fn retry(part: &str, error: impl std::fmt::Display) {
    eprintln!("{part}: {error}; retrying in 30 s");
    std::thread::sleep(Duration::from_secs(30));
}

#[allow(unreachable_code)]
fn focus_loop(record: &Record) {
    #[cfg(target_os = "windows")]
    loop {
        use crate::source::Source;
        let mut source = crate::windows_capture::WindowsFocus::default().with_clipboard();
        if let Err(error) = source.enable() {
            retry("Focus capture", error);
            continue;
        }
        // Capture until something fails, then start over with a fresh source.
        loop {
            if let Err(error) = source.live(record) {
                retry("Focus capture", error);
                break;
            }
        }
    }
    #[cfg(target_os = "linux")]
    loop {
        use crate::source::Source;
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        let result: Result<(), String> = (|| {
            if wayland {
                let mut source = crate::wayland_capture::WaylandFocus::default().with_clipboard();
                if source.enable().is_ok() {
                    loop {
                        source.live(record).map_err(|e| e.to_string())?;
                    }
                }
                // KDE and GNOME don't offer wlr toplevels; their extension reports focus instead.
                let mut source = crate::compositor_capture::CompositorFocus::default();
                source.enable().map_err(|e| e.to_string())?;
                loop {
                    source.live(record).map_err(|e| e.to_string())?;
                }
            }
            let mut source = crate::x11_capture::X11Focus::default().with_clipboard();
            source.enable().map_err(|e| e.to_string())?;
            loop {
                source.live(record).map_err(|e| e.to_string())?;
            }
        })();
        if let Err(error) = result {
            retry("Focus capture", error);
        }
    }
    #[cfg(target_os = "macos")]
    loop {
        use crate::source::Source;
        let mut source = crate::macos_capture::MacFocus::default().with_clipboard();
        if let Err(error) = source.enable() {
            retry("Focus capture", error);
            continue;
        }
        loop {
            if let Err(error) = source.live(record) {
                retry("Focus capture", error);
                break;
            }
        }
    }
}

/// History files this user's browsers and shells keep, on this OS.
pub fn history_files(home: &Path, app_data: &Path, local_app_data: &Path) -> Vec<(PathBuf, &'static str)> {
    use std::fs::read_dir;
    let mut found = Vec::new();
    // Chromium browsers keep one History per profile ("Default", "Profile 1", ...).
    let chromium_roots: Vec<PathBuf> = if cfg!(windows) {
        ["Google/Chrome/User Data", "Microsoft/Edge/User Data", "BraveSoftware/Brave-Browser/User Data", "Chromium/User Data", "Vivaldi/User Data"]
            .iter().map(|p| local_app_data.join(p)).collect()
    } else if cfg!(target_os = "macos") {
        ["Google/Chrome", "Microsoft Edge", "BraveSoftware/Brave-Browser", "Chromium", "Arc/User Data", "Vivaldi"]
            .iter().map(|p| home.join("Library/Application Support").join(p)).collect()
    } else {
        ["google-chrome", "chromium", "microsoft-edge", "BraveSoftware/Brave-Browser", "vivaldi"]
            .iter().map(|p| home.join(".config").join(p)).collect()
    };
    for root in chromium_roots {
        for profile in read_dir(&root).into_iter().flatten().flatten() {
            let history = profile.path().join("History");
            if history.is_file() {
                found.push((history, "chromium"));
            }
        }
    }
    let firefox_roots: Vec<PathBuf> = if cfg!(windows) {
        vec![app_data.join("Mozilla/Firefox/Profiles")]
    } else if cfg!(target_os = "macos") {
        vec![home.join("Library/Application Support/Firefox/Profiles")]
    } else {
        vec![home.join(".mozilla/firefox"), home.join("snap/firefox/common/.mozilla/firefox")]
    };
    for root in firefox_roots {
        for profile in read_dir(&root).into_iter().flatten().flatten() {
            let places = profile.path().join("places.sqlite");
            if places.is_file() {
                found.push((places, "firefox"));
            }
        }
    }
    if cfg!(target_os = "macos") {
        // Readable only with Full Disk Access; skipped quietly without it.
        found.push((home.join("Library/Safari/History.db"), "safari"));
    }
    let shells = [
        (app_data.join("Microsoft/Windows/PowerShell/PSReadLine/ConsoleHost_history.txt"), "powershell"),
        (home.join(".local/share/powershell/PSReadLine/ConsoleHost_history.txt"), "powershell"),
        (home.join(".bash_history"), "bash"),
        (home.join(".zsh_history"), "zsh"),
        (home.join(".local/share/fish/fish_history"), "fish"),
    ];
    found.extend(shells.into_iter().filter(|(path, _)| path.is_file()));
    found
}

fn history_loop(record: &Record) {
    use crate::source::Source;
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
    let app_data = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
    let mut seen: std::collections::HashMap<PathBuf, std::time::SystemTime> = std::collections::HashMap::new();
    loop {
        for (path, format) in history_files(&home, &app_data, &local) {
            let Ok(modified) = std::fs::metadata(&path).and_then(|m| m.modified()) else { continue };
            if seen.get(&path) == Some(&modified) {
                continue;
            }
            let result = if matches!(format, "chromium" | "firefox" | "safari") {
                use crate::browser_capture::{BrowserFormat, BrowserSource};
                let format = match format {
                    "firefox" => BrowserFormat::Firefox,
                    "safari" => BrowserFormat::Safari,
                    _ => BrowserFormat::Chromium,
                };
                let mut source = BrowserSource::new(path.clone(), format);
                source.enable().and_then(|()| source.backfill(record))
            } else {
                use crate::linux_capture::{HistoryFormat, ShellHistory};
                use crate::shell_history::TextHistory;
                let format = match format {
                    "powershell" => TextHistory::PowerShell,
                    "zsh" => TextHistory::Zsh,
                    "fish" => TextHistory::Fish,
                    _ => TextHistory::Bash,
                };
                let mut source = ShellHistory::new(path.clone(), HistoryFormat::Text(format));
                source.enable().and_then(|()| source.backfill(record))
            };
            match result {
                Ok(_) => {
                    seen.insert(path, modified);
                }
                // Locked or unreadable this time (a browser mid-write, no permission): try later.
                Err(error) => eprintln!("History {}: {error}", path.display()),
            }
        }
        std::thread::sleep(Duration::from_secs(120));
    }
}

fn file_loop(record: &Record, root: PathBuf) {
    use crate::source::Source;
    loop {
        let mut source = crate::file_capture::FileSource::new(root.clone());
        if let Err(error) = source.enable() {
            retry("File events", error);
            continue;
        }
        // Catch up on what changed while the recorder wasn't running. The first run only starts
        // the clock, so installing doesn't import the whole folder.
        let key = format!("files.last-seen.{}", root.display());
        let since = record.setting(&key).ok().flatten().and_then(|value| value.parse::<i64>().ok());
        if let Some(since) = since
            && let Err(error) = crate::file_capture::catch_up(record, &root, since - 5)
        {
            eprintln!("File catch-up {}: {error}", root.display());
        }
        let mut stamped = std::time::Instant::now() - Duration::from_secs(60);
        loop {
            if stamped.elapsed() >= Duration::from_secs(60) {
                let _ = record.set_setting(&key, &now().to_string());
                stamped = std::time::Instant::now();
            }
            if let Err(error) = source.live(record) {
                retry("File events", error);
                break;
            }
        }
    }
}

/// Notes where new downloads came from. Reads one folder listing every two minutes and only
/// fingerprints files it hasn't seen at that size.
/// Every five minutes: propose projects and file entries by folder (cheap SQL), then, if a local
/// model is chosen and the computer is free, let it file up to 12 more. The pass stops between
/// entries as soon as a game comes to the front or the machine goes on battery.
fn auto_tag_loop(record: &Record) {
    loop {
        std::thread::sleep(Duration::from_secs(300));
        if record.capture_paused().unwrap_or(true) {
            continue;
        }
        let at = now();
        if let Err(error) = record.discover_projects().and_then(|_| record.folder_tags(at)) {
            eprintln!("Projects: {error}");
        }
        // Tag new entries (rules at once; the small local model only while the computer is free).
        let idle = record.machine_load(at).is_ok_and(|load| load.busy().is_none());
        let tagger = if idle { crate::node_tags::model() } else { None };
        if let Err(error) = record.tag_nodes(tagger.as_deref(), 200, at, &mut || None, &|_, _| {}) {
            eprintln!("Node tags: {error}");
        }
        if record.local_model_name().is_none() {
            continue;
        }
        match record.machine_load(at) {
            Ok(load) if load.busy().is_none() => {
                let mut free = || {
                    let load = crate::compute::Load { game_in_front: record.game_in_front(now()).unwrap_or(true), ..Default::default() };
                    load.busy()
                };
                if let Err(error) = record.auto_tag_pass(at, 256, &mut free) {
                    eprintln!("Auto-tag: {error}");
                }
            }
            _ => {}
        }
    }
}

/// Encrypted backups when due, only while the computer is free (no game in front, not on battery).
fn backup_loop(record: &Record) {
    loop {
        std::thread::sleep(Duration::from_secs(600));
        let at = now();
        if !record.backup_due(at) {
            continue;
        }
        let load = crate::compute::Load { game_in_front: record.game_in_front(at).unwrap_or(true), ..Default::default() };
        #[cfg(windows)]
        let busy = load.busy().is_some() || crate::windows_capture::on_battery();
        #[cfg(not(windows))]
        let busy = load.busy().is_some();
        if busy {
            continue;
        }
        if let Err(error) = record.backup_now(at) {
            eprintln!("Backup: {error}");
        }
    }
}

/// Todo due notifications, and opt-in connector syncs that are due. Reads only; nothing is sent.
fn user_tools_loop(record: &Record) {
    loop {
        if let Err(error) = crate::toolbox::tick(record) {
            eprintln!("Todos: {error}");
        }
        if let Err(error) = crate::connectors::sync_due(record) {
            eprintln!("Connectors: {error}");
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

/// Public world feeds the user turned on, each at its own pace (see `global_data`).
fn global_loop(record: &Record) {
    loop {
        for (source, result) in record.global_pass(now(), None, false) {
            if let Err(error) = result {
                eprintln!("Global {source}: {error}");
            }
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

/// Keeps the record and the agents' skill folders in step: new skills go into the record (and
/// from there to linked devices); skills from other devices are installed here. Every two minutes.
fn skills_loop(record: &Record) {
    let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from) else { return };
    loop {
        let dirs = crate::skills::default_dirs(&home);
        if !dirs.is_empty() {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default();
            let report = record.skills_sync(&dirs, now, true);
            for problem in report.problems {
                eprintln!("Skills: {problem}");
            }
        }
        std::thread::sleep(Duration::from_secs(120));
    }
}

/// Cloud sync every five minutes when it is set up. Quiet when offline; stops itself near the
/// free plan's monthly allowance (see `cloud`).
fn cloud_loop(record: &Record) {
    loop {
        if record.cloud_configured()
            && let Ok(store) = record.cloud_store()
        {
            match record.cloud_sync(&store) {
                Ok(report) => {
                    if let Some(reason) = report.skipped {
                        eprintln!("Cloud sync paused: {reason}");
                    }
                }
                Err(error) => eprintln!("Cloud sync: {error}"),
            }
        }
        std::thread::sleep(Duration::from_secs(300));
    }
}

/// Once a day: installs a newer release over the cortexos and cortex-cli binaries beside this one
/// (or only says one exists, per the cortex-cli `auto_update` setting). Quiet when offline.
fn update_loop() {
    loop {
        let mode = crate::cortex::models::Config::load().map(|c| c.auto_update).unwrap_or_else(|_| "install".into());
        if let Some(Ok(outcome)) = crate::update::auto(&mode) {
            eprintln!("Update: {}", outcome.describe());
        }
        std::thread::sleep(Duration::from_secs(6 * 3600));
    }
}

/// Every minute: if night mode is on and it is night, run tonight's session (once per night).
fn night_loop(record: &Record) {
    loop {
        if let Ok(config) = crate::cortex::models::Config::load()
            && config.night.enabled
        {
            // `run` needs shared ownership; open a second handle on the same record for it.
            if let Ok(path) = crate::record_location::default_record_path()
                && let Ok(shared) = Record::open(&path)
            {
                crate::night::tick(&std::sync::Arc::new(shared));
            }
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn downloads_loop(record: &Record, folder: PathBuf) {
    loop {
        if let Err(error) = record.scan_downloads(&folder) {
            eprintln!("Downloads {}: {error}", folder.display());
        }
        std::thread::sleep(Duration::from_secs(120));
    }
}

fn ai_chat_loop(record: &Record) {
    use crate::ai_chats::Agent;
    loop {
        for agent in [Agent::ClaudeCode, Agent::Codex, Agent::Antigravity] {
            let Some(root) = agent.default_root().filter(|root| root.exists()) else { continue };
            let key = format!("ai-chat.last-pass.{}", root.display());
            // Once, read every session again so older ones get their folder (imports are idempotent).
            let backfill = format!("ai-chat.folders.{}", root.display());
            let since = if record.setting(&backfill).ok().flatten().is_none() {
                None
            } else {
                record.setting(&key).ok().flatten().and_then(|value| value.parse::<i64>().ok())
            };
            // Files written during the pass are read again next time; imports are idempotent.
            let started = now() - 5;
            match record.import_ai_chats_since(agent, Some(&root), since) {
                Ok(_) => {
                    let _ = record.set_setting(&key, &started.to_string());
                    let _ = record.set_setting(&backfill, "1");
                }
                Err(error) => eprintln!("AI chats {}: {error}", root.display()),
            }
        }
        std::thread::sleep(Duration::from_secs(300));
    }
}

fn google_loop(record: &Record) {
    let endpoints = crate::google::Endpoints::default();
    loop {
        if record.google_status().is_ok_and(|status| status.consent && status.connected) {
            if let Err(error) = record.google_sync(&endpoints, now() - 600) {
                eprintln!("Google sync: {error}");
            }
        }
        std::thread::sleep(Duration::from_secs(300));
    }
}

fn link_sync_loop(record: &Record) {
    loop {
        if let Ok(results) = record.link_sync() {
            for error in results.into_iter().filter_map(Result::err) {
                eprintln!("Hub not reachable: {error}");
            }
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn link_serve_loop(record: &Record) {
    let stop = std::sync::atomic::AtomicBool::new(false);
    loop {
        let is_hub = record.link_list().is_ok_and(|links| links.iter().any(|link| link.role == "spoke"));
        if is_hub {
            match std::net::TcpListener::bind(("0.0.0.0", crate::link::DEFAULT_PORT)) {
                Ok(listener) => {
                    if let Err(error) = record.link_serve(listener, &stop) {
                        retry("Link server", error);
                    }
                }
                Err(error) => retry("Link server", error),
            }
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The Windows scheduled task: at this user's sign-in, as this user, restarted on failure. Both
/// the trigger and the principal name the user: an unnamed logon trigger means anyone's logon,
/// which needs elevation. Task Scheduler reads the XML as UTF-16.
pub fn windows_task_xml(executable: &Path, user: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.4" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>cortexOS background recording for this user: focus, idle, clipboard, Google documents and linked devices, at idle priority. Remove with: cortexos background uninstall</Description>
    <URI>{TASK}</URI>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>999</Count>
    </RestartOnFailure>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{command}</Command>
      <Arguments>--default-record --watch-all</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        user = xml_escape(user),
        command = xml_escape(&executable.display().to_string())
    )
}

/// The Linux XDG autostart entry: started inside the graphical session, so it sees the display.
pub fn linux_autostart(executable: &Path) -> String {
    let quoted = format!("\"{}\"", executable.display().to_string().replace('\\', "\\\\").replace('"', "\\\""));
    format!(
        "[Desktop Entry]\nType=Application\nName=cortexOS background recording\nExec={quoted} --default-record --watch-all\n\
         NoDisplay=true\nX-GNOME-Autostart-enabled=true\nX-KDE-autostart-phase=2\n"
    )
}

/// The macOS LaunchAgent: at login, kept alive, background priority and throttled I/O.
pub fn macos_agent(executable: &Path) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>org.cortexos.background</string>
  <key>ProgramArguments</key>
  <array><string>{}</string><string>--default-record</string><string>--watch-all</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
  <key>ProcessType</key><string>Background</string>
  <key>LowPriorityIO</key><true/>
  <key>Nice</key><integer>10</integer>
</dict>
</plist>
"#,
        xml_escape(&executable.display().to_string())
    )
}

fn home() -> std::io::Result<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| std::io::Error::other("No HOME"))
}

fn run(program: &str, args: &[&str]) -> std::io::Result<bool> {
    Ok(std::process::Command::new(program)
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?
        .success())
}

/// Starts background recording at every sign-in, and now.
pub fn install(executable: &Path) -> std::io::Result<String> {
    if cfg!(windows) {
        let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
            (Ok(domain), Ok(name)) => format!(r"{domain}\{name}"),
            (_, Ok(name)) => name,
            _ => return Err(std::io::Error::other("No USERNAME")),
        };
        let file = std::env::temp_dir().join("cortexos-background-task.xml");
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(windows_task_xml(executable, &user).encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(&file, bytes)?;
        // The earlier opt-in task captured focus only; this one replaces it.
        let _ = run("schtasks", &["/Delete", "/TN", r"\cortexos\AmbientCapture", "/F"]);
        let created = run("schtasks", &["/Create", "/TN", TASK, "/XML", &file.display().to_string(), "/F"])?;
        let _ = std::fs::remove_file(&file);
        if created {
            run("schtasks", &["/Run", "/TN", TASK])?;
            return Ok(format!("scheduled task {TASK}"));
        }
        // Some managed PCs forbid user tasks; the per-user Run key needs no rights at all.
        let command = format!(r#""{}" --default-record --watch-all"#, executable.display());
        if !run("reg", &["add", RUN_KEY, "/v", "cortexOS", "/t", "REG_SZ", "/d", &command, "/f"])? {
            return Err(std::io::Error::other("Windows refused both the scheduled task and the Run key"));
        }
        std::process::Command::new(executable)
            .args(["--default-record", "--watch-all"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        Ok(format!(r"{RUN_KEY}\cortexOS"))
    } else if cfg!(target_os = "macos") {
        let file = home()?.join("Library/LaunchAgents/org.cortexos.background.plist");
        std::fs::create_dir_all(file.parent().unwrap())?;
        let _ = run("launchctl", &["unload", &file.display().to_string()]);
        std::fs::write(&file, macos_agent(executable))?;
        run("launchctl", &["load", "-w", &file.display().to_string()])?;
        Ok(file.display().to_string())
    } else {
        let directory = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).map_or_else(|| home().map(|h| h.join(".config")), Ok)?;
        let file = directory.join("autostart/cortexos-background.desktop");
        std::fs::create_dir_all(file.parent().unwrap())?;
        std::fs::write(&file, linux_autostart(executable))?;
        // Start now too, detached, so recording doesn't wait for the next sign-in.
        if !running_elsewhere() {
            std::process::Command::new(executable)
                .args(["--default-record", "--watch-all"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()?;
        }
        Ok(file.display().to_string())
    }
}

fn running_elsewhere() -> bool {
    run("pgrep", &["-f", "--watch-all"]).unwrap_or(false)
}

pub fn uninstall() -> std::io::Result<String> {
    if cfg!(windows) {
        let _ = run("schtasks", &["/End", "/TN", TASK]);
        let _ = run("schtasks", &["/Delete", "/TN", TASK, "/F"]);
        let _ = run("reg", &["delete", RUN_KEY, "/v", "cortexOS", "/f"]);
        Ok("removed".into())
    } else if cfg!(target_os = "macos") {
        let file = home()?.join("Library/LaunchAgents/org.cortexos.background.plist");
        let _ = run("launchctl", &["unload", "-w", &file.display().to_string()]);
        let _ = std::fs::remove_file(file);
        Ok("removed".into())
    } else {
        let directory = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).map_or_else(|| home().map(|h| h.join(".config")), Ok)?;
        let _ = std::fs::remove_file(directory.join("autostart/cortexos-background.desktop"));
        let _ = run("pkill", &["-f", "--default-record --watch-all"]);
        Ok("removed".into())
    }
}

pub fn installed() -> bool {
    if cfg!(windows) {
        run("schtasks", &["/Query", "/TN", TASK]).unwrap_or(false)
            || run("reg", &["query", RUN_KEY, "/v", "cortexOS"]).unwrap_or(false)
    } else if cfg!(target_os = "macos") {
        home().is_ok_and(|h| h.join("Library/LaunchAgents/org.cortexos.background.plist").exists())
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home().ok().map(|h| h.join(".config")))
            .is_some_and(|d| d.join("autostart/cortexos-background.desktop").exists())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registrations_point_at_this_executable_and_escape_it() {
        let path = Path::new(r"C:\Users\A & B\AppData\Local\Programs\cortexos\cortexos.exe");
        let task = windows_task_xml(path, r"PC\A & B");
        assert_eq!(task.matches(r"<UserId>PC\A &amp; B</UserId>").count(), 2, "trigger and principal are this user's");
        assert!(task.contains(r"<Command>C:\Users\A &amp; B\AppData\Local\Programs\cortexos\cortexos.exe</Command>"));
        assert!(task.contains("<RunLevel>LeastPrivilege</RunLevel>") && task.contains("--watch-all"));
        let desktop = linux_autostart(Path::new("/opt/cortex \"os\"/bin/cortexos"));
        assert!(desktop.contains(r#"Exec="/opt/cortex \"os\"/bin/cortexos" --default-record --watch-all"#));
        let plist = macos_agent(Path::new("/Applications/cortexOS.app/Contents/MacOS/cortexos"));
        assert!(plist.contains("<string>/Applications/cortexOS.app/Contents/MacOS/cortexos</string>"));
    }

    #[test]
    fn finds_browser_profiles_and_shell_histories() {
        let root = tempfile::tempdir().unwrap();
        let (home, app_data, local) = (root.path().join("home"), root.path().join("roaming"), root.path().join("local"));
        let chromium = if cfg!(windows) {
            local.join("Google/Chrome/User Data")
        } else if cfg!(target_os = "macos") {
            home.join("Library/Application Support/Google/Chrome")
        } else {
            home.join(".config/google-chrome")
        };
        for profile in ["Default", "Profile 1", "System Profile"] {
            std::fs::create_dir_all(chromium.join(profile)).unwrap();
        }
        std::fs::write(chromium.join("Default/History"), b"").unwrap();
        std::fs::write(chromium.join("Profile 1/History"), b"").unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join(".bash_history"), b"ls
").unwrap();
        let found = history_files(&home, &app_data, &local);
        let kinds: Vec<_> = found.iter().filter(|(_, kind)| *kind != "safari").map(|(_, kind)| *kind).collect();
        assert_eq!(kinds, ["chromium", "chromium", "bash"]);
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "registers (then deletes) a real scheduled task for this user"]
    fn task_scheduler_accepts_the_task_without_elevation() {
        let user = format!(r"{}\{}", std::env::var("USERDOMAIN").unwrap(), std::env::var("USERNAME").unwrap());
        let file = std::env::temp_dir().join("cortexos-task-selftest.xml");
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(windows_task_xml(Path::new(r"C:\Windows\System32\whoami.exe"), &user).encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(&file, bytes).unwrap();
        let name = r"\cortexos\SelfTest";
        assert!(run("schtasks", &["/Create", "/TN", name, "/XML", &file.display().to_string(), "/F"]).unwrap());
        assert!(run("schtasks", &["/Query", "/TN", name]).unwrap());
        assert!(run("schtasks", &["/Delete", "/TN", name, "/F"]).unwrap());
        std::fs::remove_file(file).unwrap();
    }
}
