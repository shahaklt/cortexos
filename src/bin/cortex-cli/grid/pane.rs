//! One workspace: a child process on its own PTY, whose output feeds a vt100 parser.

use super::loadout::{Spec, resolve_cwd};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Instant;
use vt100::{Callbacks, Parser, Screen};

pub const SCROLLBACK: usize = 5000;
/// Output newer than this is "working".
pub const WORKING_MS: u64 = 2000;

const REMOVED_ENV: [&str; 6] =
    ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_CHILD_SESSION", "CMUX_WORKSPACE_ID", "CMUX_SURFACE_ID"];

pub fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub fn nz(value: u16) -> NonZeroU16 {
    NonZeroU16::new(value.max(1)).unwrap_or(NonZeroU16::MIN)
}

/// Collects what the child asked of us while its output was parsed: a bell or a desktop
/// notification (needs you), and the answers to terminal queries (cursor position, colours).
#[derive(Default)]
pub struct Cb {
    pub attention: bool,
    pub replies: Vec<u8>,
}

impl Callbacks for Cb {
    fn audible_bell(&mut self, _: &mut Screen) {
        self.attention = true;
    }

    fn unhandled_osc(&mut self, _: &mut Screen, params: &[&[u8]]) {
        let Some(&kind) = params.first() else { return };
        let arg = params.get(1).copied().unwrap_or(&[]);
        match kind {
            // OSC 9 is a notification, except its ConEmu "9;4;..." progress form.
            b"9" if !(arg == b"4" || arg.starts_with(b"4;")) => self.attention = true,
            b"777" => self.attention = true,
            b"10" if arg == b"?" => self.replies.extend_from_slice(b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\"),
            b"11" if arg == b"?" => self.replies.extend_from_slice(b"\x1b]11;rgb:0000/0000/0000\x1b\\"),
            _ => {}
        }
    }

    fn unhandled_csi(&mut self, screen: &mut Screen, i1: Option<u8>, _i2: Option<u8>, params: &[&[u16]], c: char) {
        let first = params.first().and_then(|p| p.first()).copied().unwrap_or(0);
        match (i1, c) {
            (None, 'c') if first == 0 => self.replies.extend_from_slice(b"\x1b[?62;22c"),
            (Some(b'>'), 'c') => self.replies.extend_from_slice(b"\x1b[>0;10;0c"),
            (None, 'n') if first == 5 => self.replies.extend_from_slice(b"\x1b[0n"),
            (None, 'n') if first == 6 => {
                let (row, col) = screen.cursor_position();
                self.replies.extend_from_slice(format!("\x1b[{};{}R", row + 1, col + 1).as_bytes());
            }
            (Some(b'?'), 'u') => self.replies.extend_from_slice(b"\x1b[?0u"),
            _ => {}
        }
    }
}

pub struct Shared {
    pub parser: Mutex<Parser<Cb>>,
    pub last_output_ms: AtomicU64,
    /// Bell or notification since the pane was last focused.
    pub attention: AtomicBool,
    pub eof: AtomicBool,
    generation: AtomicU64,
}

impl Shared {
    fn new(rows: u16, cols: u16) -> Self {
        Shared {
            parser: Mutex::new(Parser::new_with_callbacks(nz(rows), nz(cols), SCROLLBACK, Cb::default())),
            last_output_ms: AtomicU64::new(0),
            attention: AtomicBool::new(false),
            eof: AtomicBool::new(false),
            generation: AtomicU64::new(0),
        }
    }

    pub fn lock(&self) -> MutexGuard<'_, Parser<Cb>> {
        self.parser.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Process ids of live children, so a panic (the release profile aborts, skipping Drop) can still stop them.
static LIVE: Mutex<Vec<i32>> = Mutex::new(Vec::new());

fn live_add(pid: i32) {
    if let Ok(mut live) = LIVE.lock() {
        live.push(pid);
    }
}

fn live_remove(pid: i32) {
    if let Ok(mut live) = LIVE.lock() {
        live.retain(|p| *p != pid);
    }
}

/// Called from the panic hook: SIGKILL every registered child's process group and the child itself.
#[cfg(unix)]
pub fn kill_registered_children() {
    let pids: Vec<i32> = match LIVE.try_lock() {
        Ok(live) => live.clone(),
        Err(_) => return,
    };
    for pid in pids {
        signal_group(pid, libc::SIGKILL);
        // SAFETY: kill only sends a signal; pid > 1 guards against init and process-group semantics.
        if pid > 1 {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
}

#[cfg(not(unix))]
pub fn kill_registered_children() {}

pub struct Run {
    master: Box<dyn MasterPty + Send>,
    tx: Sender<Vec<u8>>,
    child: Box<dyn Child + Send + Sync>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    NotStarted,
    Working,
    Idle,
    NeedsYou,
    Exited(i32),
}

impl Status {
    pub fn label(self) -> String {
        match self {
            Status::NotStarted => "not started".into(),
            Status::Working => "working".into(),
            Status::Idle => "idle".into(),
            Status::NeedsYou => "NEEDS YOU".into(),
            Status::Exited(code) => format!("exited({code})"),
        }
    }
}

pub struct Pane {
    pub spec: Spec,
    pub shared: Arc<Shared>,
    pub run: Option<Run>,
    pub exit: Option<i32>,
    /// rows, cols of the parser and PTY.
    pub size: (u16, u16),
}

#[cfg(unix)]
fn signal_group(pgid: i32, signal: i32) {
    // SAFETY: getpgrp has no preconditions; killpg only sends a signal, and a stale group just errors.
    if pgid > 1 && pgid != unsafe { libc::getpgrp() } {
        unsafe { libc::killpg(pgid, signal) };
    }
}

/// (pid, parent pid, controlling tty) of every process.
pub type ProcTable = Vec<(i32, i32, String)>;

pub fn process_table() -> ProcTable {
    let Ok(out) = std::process::Command::new("ps").args(["-ax", "-o", "pid=,ppid=,tty="]).output() else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut it = line.split_whitespace();
            Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next().unwrap_or("").to_owned()))
        })
        .collect()
}

/// "/dev/ttys012" and "ttys012" and "s012" name the same terminal.
fn tty_key(name: &str) -> String {
    name.trim_start_matches("/dev/").trim_start_matches("tty").to_owned()
}

#[cfg(unix)]
#[derive(Default)]
pub struct Doomed {
    pids: Vec<i32>,
    groups: Vec<i32>,
}

#[cfg(unix)]
impl Doomed {
    pub fn signal(&self, signal: i32) {
        for &group in &self.groups {
            signal_group(group, signal);
        }
        let own = std::process::id() as i32;
        for &pid in &self.pids {
            // SAFETY: kill only sends a signal; never to ourselves or to init.
            if pid > 1 && pid != own {
                unsafe { libc::kill(pid, signal) };
            }
        }
    }
}

impl Pane {
    pub fn new(spec: Spec) -> Self {
        Pane { spec, shared: Arc::new(Shared::new(24, 80)), run: None, exit: None, size: (24, 80) }
    }

    pub fn running(&self) -> bool {
        self.run.is_some()
    }

    pub fn status(&self, now: u64) -> Status {
        if let Some(code) = self.exit {
            return Status::Exited(code);
        }
        if self.run.is_none() {
            return Status::NotStarted;
        }
        if self.shared.attention.load(Ordering::Relaxed) {
            return Status::NeedsYou;
        }
        if now.saturating_sub(self.shared.last_output_ms.load(Ordering::Relaxed)) < WORKING_MS { Status::Working } else { Status::Idle }
    }

    /// Spawns the command under `zsh -l -i -c` on a fresh PTY of the pane's current size.
    pub fn start(&mut self, wake: Arc<dyn Fn() + Send + Sync>) -> Result<(), String> {
        if self.run.is_some() {
            return Ok(());
        }
        let (rows, cols) = self.size;
        let generation = {
            let mut parser = self.shared.lock();
            *parser = Parser::new_with_callbacks(nz(rows), nz(cols), SCROLLBACK, Cb::default());
            self.shared.generation.fetch_add(1, Ordering::SeqCst) + 1
        };
        self.shared.attention.store(false, Ordering::Relaxed);
        self.shared.eof.store(false, Ordering::Relaxed);
        self.shared.last_output_ms.store(now_ms(), Ordering::Relaxed);
        self.exit = None;

        let pair = native_pty_system()
            .openpty(PtySize { rows: rows.max(1), cols: cols.max(1), pixel_width: 0, pixel_height: 0 })
            .map_err(|e| format!("pty: {e}"))?;
        let mut cmd = CommandBuilder::new("/bin/zsh");
        cmd.args(["-l", "-i", "-c", &self.spec.command]);
        cmd.cwd(resolve_cwd(&self.spec.cwd));
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        for name in REMOVED_ENV {
            cmd.env_remove(name);
        }
        let child = pair.slave.spawn_command(cmd).map_err(|e| format!("spawn {}: {e}", self.spec.command))?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(|e| format!("pty reader: {e}"))?;
        let mut writer = pair.master.take_writer().map_err(|e| format!("pty writer: {e}"))?;

        let (tx, rx) = channel::<Vec<u8>>();
        std::thread::spawn(move || {
            while let Ok(bytes) = rx.recv() {
                if writer.write_all(&bytes).and_then(|_| writer.flush()).is_err() {
                    break;
                }
            }
        });

        let shared = self.shared.clone();
        let replies = tx.clone();
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                    Ok(n) => {
                        let reply = {
                            let mut parser = shared.lock();
                            if shared.generation.load(Ordering::SeqCst) != generation {
                                return;
                            }
                            parser.process(&buf[..n]);
                            let cb = parser.callbacks_mut();
                            if std::mem::take(&mut cb.attention) {
                                shared.attention.store(true, Ordering::Relaxed);
                            }
                            std::mem::take(&mut cb.replies)
                        };
                        shared.last_output_ms.store(now_ms(), Ordering::Relaxed);
                        if !reply.is_empty() {
                            let _ = replies.send(reply);
                        }
                        wake();
                    }
                }
            }
            if shared.generation.load(Ordering::SeqCst) == generation {
                shared.eof.store(true, Ordering::Relaxed);
                wake();
            }
        });

        if let Some(pid) = child.process_id() {
            live_add(pid as i32);
        }
        self.run = Some(Run { master: pair.master, tx, child });
        Ok(())
    }

    pub fn send(&self, bytes: &[u8]) {
        if let Some(run) = &self.run {
            let _ = run.tx.send(bytes.to_vec());
        }
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        let (rows, cols) = (rows.max(1), cols.max(1));
        if self.size == (rows, cols) {
            return;
        }
        self.size = (rows, cols);
        if let Some(run) = &self.run {
            let _ = run.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
        }
        self.shared.lock().set_size(nz(rows), nz(cols));
    }

    /// Reaps an exited child; true when the state changed.
    pub fn poll_exit(&mut self) -> bool {
        let Some(run) = &mut self.run else { return false };
        match run.child.try_wait() {
            Ok(Some(status)) => {
                if let Some(pid) = run.child.process_id() {
                    live_remove(pid as i32);
                }
                self.exit = Some(status.exit_code() as i32);
                self.run = None;
                true
            }
            _ => false,
        }
    }

    /// Everything this pane started: its child, that child's descendants (jobs get their own
    /// process groups) and anything else still on the pane's terminal.
    #[cfg(unix)]
    pub fn doomed(&self, table: &ProcTable) -> Doomed {
        let Some(run) = &self.run else { return Doomed::default() };
        let mut doomed = Doomed::default();
        let Some(pid) = run.child.process_id().map(|p| p as i32) else { return doomed };
        doomed.groups.push(pid);
        if let Some(pgid) = run.master.process_group_leader() {
            doomed.groups.push(pgid);
        }
        doomed.pids.push(pid);
        let tty = run.master.tty_name().map(|p| tty_key(&p.to_string_lossy()));
        loop {
            let before = doomed.pids.len();
            for (child, parent, row_tty) in table {
                if !doomed.pids.contains(child) && (doomed.pids.contains(parent) || (tty.is_some() && tty.as_deref() == Some(tty_key(row_tty).as_str()))) {
                    doomed.pids.push(*child);
                }
            }
            if doomed.pids.len() == before {
                break;
            }
        }
        doomed
    }

    /// Stops the child (SIGHUP, then SIGKILL after a short grace) and forgets the PTY.
    #[cfg(unix)]
    pub fn terminate(&mut self) {
        if self.run.is_none() {
            return;
        }
        let doomed = self.doomed(&process_table());
        doomed.signal(libc::SIGHUP);
        let deadline = Instant::now() + std::time::Duration::from_millis(400);
        while self.run.is_some() && Instant::now() < deadline {
            if self.poll_exit() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        doomed.signal(libc::SIGKILL);
        if let Some(mut run) = self.run.take() {
            if let Some(pid) = run.child.process_id() {
                live_remove(pid as i32);
            }
            let _ = run.child.kill();
            let _ = run.child.wait();
        }
    }

    #[cfg(not(unix))]
    pub fn terminate(&mut self) {
        if let Some(mut run) = self.run.take() {
            let _ = run.child.kill();
            let _ = run.child.wait();
        }
    }

    /// Scrolls the history view; 0 is live.
    pub fn scroll_by(&self, delta: isize) {
        let mut parser = self.shared.lock();
        let current = parser.screen().scrollback() as isize;
        parser.screen_mut().set_scrollback((current + delta).max(0) as usize);
    }

    pub fn scroll_live(&self) {
        let mut parser = self.shared.lock();
        if parser.screen().scrollback() > 0 {
            parser.screen_mut().set_scrollback(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bells_notifications_and_queries_are_noticed() {
        let mut parser: Parser<Cb> = Parser::new_with_callbacks(nz(5), nz(20), 10, Cb::default());
        parser.process(b"hello");
        assert!(!parser.callbacks().attention);
        parser.process(b"\x07");
        assert!(std::mem::take(&mut parser.callbacks_mut().attention), "BEL");
        parser.process(b"\x1b]9;build done\x07");
        assert!(std::mem::take(&mut parser.callbacks_mut().attention), "OSC 9");
        parser.process(b"\x1b]777;notify;title;body\x07");
        assert!(std::mem::take(&mut parser.callbacks_mut().attention), "OSC 777");
        parser.process(b"\x1b]9;4;3;50\x07");
        assert!(!parser.callbacks().attention, "OSC 9;4 is progress, not a notification");
        parser.process(b"\x1b[6n");
        assert_eq!(std::mem::take(&mut parser.callbacks_mut().replies), b"\x1b[1;6R", "cursor report after 'hello'");
        parser.process(b"\x1b[c");
        assert!(!parser.callbacks().replies.is_empty(), "device attributes answered");
    }

    #[cfg(unix)]
    #[test]
    fn panic_cleanup_kills_registered_children() {
        let mut child = std::process::Command::new("sleep").arg("31339").spawn().unwrap();
        let pid = child.id() as i32;
        live_add(pid);
        kill_registered_children();
        let status = child.wait().unwrap();
        live_remove(pid);
        assert!(!status.success(), "sleep was killed");
    }

    #[test]
    fn status_precedence() {
        let mut pane = Pane::new(Spec::new("a", "~", "zsh", true));
        assert_eq!(pane.status(0), Status::NotStarted);
        pane.exit = Some(3);
        assert_eq!(pane.status(0), Status::Exited(3));
        assert_eq!(Status::Exited(3).label(), "exited(3)");
    }
}
