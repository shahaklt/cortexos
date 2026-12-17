//! `cortex grid`: every task in its own PTY, all of them visible at once (a cmux-style view).
//!
//! Each workspace is a command run under `zsh -l -i -c` on its own pseudo-terminal. A reader
//! thread per pane feeds a vt100 parser; this module tiles the screens, shows a status sidebar,
//! forwards keys, and redraws only when something changed.

mod keys;
mod loadout;
mod pane;
mod view;

use keys::{Cmd, Dir, NewKind};
use loadout::Spec;
use pane::{Pane, Status, now_ms};
use ratatui::DefaultTerminal;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent,
    MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Widget};
use std::error::Error;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

const MAX_PANES: usize = 16;
const FRAME: Duration = Duration::from_millis(12);

const HELP: &[&str] = &[
    "cortex grid",
    "",
    "Alt+1..9        focus workspace N          (or Ctrl+Space, then the key)",
    "Alt+arrows      move focus between panes",
    "Alt+z           zoom / unzoom the focused pane",
    "Alt+n           new shell      Alt+c  new claude",
    "Alt+x           new codex      Alt+g  new cortex",
    "Alt+a           new local model (opencode; starts when you press Enter)",
    "Alt+r           restart focused (Enter also starts a stopped pane)",
    "Alt+w           close focused (press twice)",
    "Alt+s           save these workspaces as the loadout",
    "Alt+q           quit (press twice while anything runs)",
    "Alt+?           this help",
    "",
    "Ctrl+Space Ctrl+Space sends a literal Ctrl+Space to the pane.",
    "Mouse: click a pane or a sidebar row to focus; wheel scrolls history.",
    "Any other key goes to the focused pane (and returns it to live).",
    "",
    "press any key to close",
];

enum Msg {
    Input(Event),
    Wake,
}

struct App {
    panes: Vec<Pane>,
    focus: usize,
    zoom: bool,
    loadout_name: String,
    loadouts_file: PathBuf,
    size: (u16, u16),
    sidebar: Rect,
    rects: Vec<Option<Rect>>,
    prefix: bool,
    confirm: Option<Cmd>,
    help: bool,
    notice: Option<(String, Instant)>,
    dirty: bool,
    quit: bool,
    wake: Arc<dyn Fn() + Send + Sync>,
    last_status: Vec<Status>,
}

pub fn run(loadout_arg: Option<String>) -> Result<(), Box<dyn Error>> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err("cortex grid needs a terminal".into());
    }
    let file = loadout::path();
    let loadouts = loadout::load_or_create(&file)?;
    let (name, specs) = match &loadout_arg {
        Some(wanted) => match loadouts.iter().find(|(n, _)| n == wanted) {
            Some((n, s)) => (n.clone(), s.clone()),
            None => {
                let have: Vec<&str> = loadouts.iter().map(|(n, _)| n.as_str()).collect();
                return Err(format!("no loadout named {wanted} in {} (have: {})", file.display(), have.join(", ")).into());
            }
        },
        None => match loadouts.iter().find(|(n, _)| n == "main").or(loadouts.first()) {
            Some((n, s)) => (n.clone(), s.clone()),
            None => ("main".into(), Vec::new()),
        },
    };

    let (tx, rx) = channel::<Msg>();
    let pending = Arc::new(AtomicBool::new(false));
    let wake: Arc<dyn Fn() + Send + Sync> = {
        let tx = tx.clone();
        let pending = pending.clone();
        Arc::new(move || {
            if !pending.swap(true, Ordering::SeqCst) {
                let _ = tx.send(Msg::Wake);
            }
        })
    };
    let size = ratatui::crossterm::terminal::size().unwrap_or((120, 40));
    let mut app = App::new(name, file, specs, size, wake);

    let mut terminal = ratatui::init();
    let _ = ratatui::crossterm::execute!(std::io::stdout(), EnableMouseCapture, EnableBracketedPaste);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        pane::kill_registered_children();
        let _ = ratatui::crossterm::execute!(std::io::stdout(), DisableMouseCapture, DisableBracketedPaste);
        previous(info);
    }));
    spawn_input_thread(tx);

    app.layout();
    app.autostart();
    let outcome = event_loop(&mut terminal, &mut app, rx, pending);
    app.shutdown();
    let _ = ratatui::crossterm::execute!(std::io::stdout(), DisableMouseCapture, DisableBracketedPaste);
    ratatui::restore();
    outcome
}

fn spawn_input_thread(tx: Sender<Msg>) {
    std::thread::spawn(move || {
        while let Ok(event) = ratatui::crossterm::event::read() {
            if tx.send(Msg::Input(event)).is_err() {
                break;
            }
        }
    });
}

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App, rx: Receiver<Msg>, pending: Arc<AtomicBool>) -> Result<(), Box<dyn Error>> {
    let mut last_draw = Instant::now() - FRAME;
    while !app.quit {
        app.tick();
        if app.dirty && last_draw.elapsed() >= FRAME {
            terminal.draw(|frame| app.draw(frame))?;
            app.dirty = false;
            last_draw = Instant::now();
        }
        let timeout = if app.dirty { FRAME.saturating_sub(last_draw.elapsed()).max(Duration::from_millis(1)) } else { app.idle_timeout() };
        let mut next = match rx.recv_timeout(timeout) {
            Ok(msg) => Some(msg),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let mut handled = 0;
        while let Some(msg) = next {
            match msg {
                Msg::Wake => {
                    pending.store(false, Ordering::SeqCst);
                    app.dirty = true;
                }
                Msg::Input(event) => app.on_event(event),
            }
            handled += 1;
            next = if handled < 512 { rx.try_recv().ok() } else { None };
        }
    }
    Ok(())
}

/// Pasted text must not carry escape sequences: an embedded ESC[201~ would end the bracket early
/// and run the rest as typed commands.
fn sanitize_paste(text: &str) -> String {
    text.chars().filter(|c| *c != '\x1b').collect()
}

fn short(text: &str, max: usize) -> String {
    if text.chars().count() <= max { text.to_owned() } else { format!("{}…", text.chars().take(max.saturating_sub(1)).collect::<String>()) }
}

impl App {
    fn new(loadout_name: String, loadouts_file: PathBuf, specs: Vec<Spec>, size: (u16, u16), wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let panes: Vec<Pane> = specs.into_iter().map(Pane::new).collect();
        App {
            panes,
            focus: 0,
            zoom: false,
            loadout_name,
            loadouts_file,
            size,
            sidebar: Rect::default(),
            rects: Vec::new(),
            prefix: false,
            confirm: None,
            help: false,
            notice: None,
            dirty: true,
            quit: false,
            wake,
            last_status: Vec::new(),
        }
    }

    fn say(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now()));
        self.dirty = true;
    }

    fn main_area(&self) -> Rect {
        let side = view::sidebar_width(self.size.0);
        Rect { x: side, y: 0, width: self.size.0.saturating_sub(side), height: self.size.1 }
    }

    /// Recomputes the tiles and resizes every visible pane's PTY and parser to its inner size.
    fn layout(&mut self) {
        let side = view::sidebar_width(self.size.0);
        self.sidebar = Rect { x: 0, y: 0, width: side, height: self.size.1 };
        let area = self.main_area();
        let n = self.panes.len();
        self.rects = vec![None; n];
        if n == 0 {
            return;
        }
        self.focus = self.focus.min(n - 1);
        if self.zoom {
            self.rects[self.focus] = Some(area);
        } else {
            for (i, rect) in view::tile(area, n).into_iter().enumerate() {
                self.rects[i] = Some(rect);
            }
        }
        for (pane, rect) in self.panes.iter_mut().zip(&self.rects) {
            if let Some(rect) = rect {
                let (_, _, w, h) = view::inner(*rect);
                pane.resize(h, w);
            }
        }
        self.dirty = true;
    }

    fn autostart(&mut self) {
        for i in 0..self.panes.len() {
            if self.panes[i].spec.may_autostart() {
                self.start(i);
            }
        }
    }

    fn start(&mut self, index: usize) {
        let wake = self.wake.clone();
        if let Some(pane) = self.panes.get_mut(index) {
            if let Err(error) = pane.start(wake) {
                self.say(error);
            }
        }
        self.dirty = true;
    }

    fn tick(&mut self) {
        for pane in &mut self.panes {
            if pane.run.is_some() && pane.poll_exit() {
                self.dirty = true;
            }
        }
        if let Some(pane) = self.panes.get(self.focus) {
            if pane.shared.attention.swap(false, Ordering::Relaxed) {
                self.dirty = true;
            }
        }
        let now = now_ms();
        let status: Vec<Status> = self.panes.iter().map(|p| p.status(now)).collect();
        if status != self.last_status {
            self.last_status = status;
            self.dirty = true;
        }
        if self.notice.as_ref().is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(4)) {
            self.notice = None;
            self.dirty = true;
        }
    }

    fn idle_timeout(&self) -> Duration {
        let pending_exit = self.panes.iter().any(|p| p.run.is_some() && p.shared.eof.load(Ordering::Relaxed));
        if pending_exit {
            return Duration::from_millis(30);
        }
        if self.last_status.contains(&Status::Working) || self.notice.is_some() {
            return Duration::from_millis(250);
        }
        Duration::from_millis(1000)
    }

    fn focus_pane(&mut self, index: usize) {
        if index >= self.panes.len() {
            return;
        }
        self.focus = index;
        self.panes[index].shared.attention.store(false, Ordering::Relaxed);
        if self.zoom {
            self.layout();
        }
        self.dirty = true;
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => self.on_key(key),
            Event::Mouse(mouse) => self.on_mouse(mouse),
            Event::Paste(text) => self.on_paste(&text),
            Event::Resize(w, h) => {
                self.size = (w, h);
                self.layout();
            }
            _ => {}
        }
    }

    fn on_key(&mut self, key: KeyEvent) {
        self.dirty = true;
        if self.help {
            self.help = false;
            return;
        }
        if self.prefix {
            self.prefix = false;
            if keys::is_prefix(&key) {
                self.send_to_focused(&[0]);
            } else if key.code == KeyCode::Esc {
                self.confirm = None;
            } else if let Some(cmd) = keys::command(key.code) {
                self.run(cmd);
            } else {
                self.say("unknown command (Ctrl+Space ? lists them)");
            }
            return;
        }
        if keys::is_prefix(&key) {
            self.prefix = true;
            return;
        }
        if let Some(cmd) = keys::direct(&key) {
            self.run(cmd);
            return;
        }
        self.confirm = None;
        let Some(pane) = self.panes.get(self.focus) else { return };
        if !pane.running() {
            if key.code == KeyCode::Enter {
                self.start(self.focus);
            }
            return;
        }
        pane.scroll_live();
        let app_cursor = pane.shared.lock().screen().application_cursor();
        let bytes = keys::encode(&key, app_cursor);
        if !bytes.is_empty() {
            pane.send(&bytes);
        }
    }

    fn send_to_focused(&self, bytes: &[u8]) {
        if let Some(pane) = self.panes.get(self.focus) {
            pane.send(bytes);
        }
    }

    fn on_paste(&mut self, text: &str) {
        let Some(pane) = self.panes.get(self.focus) else { return };
        if !pane.running() {
            return;
        }
        pane.scroll_live();
        let bracketed = pane.shared.lock().screen().bracketed_paste();
        let text = sanitize_paste(text);
        let text = text.as_str();
        if bracketed {
            let mut bytes = b"\x1b[200~".to_vec();
            bytes.extend_from_slice(text.as_bytes());
            bytes.extend_from_slice(b"\x1b[201~");
            pane.send(&bytes);
        } else {
            pane.send(text.replace("\r\n", "\r").replace('\n', "\r").as_bytes());
        }
        self.dirty = true;
    }

    fn pane_at(&self, col: u16, row: u16) -> Option<usize> {
        self.rects.iter().position(|r| r.is_some_and(|r| col >= r.x && col < r.x + r.width && row >= r.y && row < r.y + r.height))
    }

    fn on_mouse(&mut self, mouse: MouseEvent) {
        let (col, row) = (mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if self.help {
                    self.help = false;
                    self.dirty = true;
                } else if col < self.sidebar.width {
                    let first = self.sidebar.y + 2;
                    if row >= first && ((row - first) as usize) < self.panes.len() {
                        self.focus_pane((row - first) as usize);
                    }
                } else if let Some(i) = self.pane_at(col, row) {
                    self.focus_pane(i);
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = mouse.kind == MouseEventKind::ScrollUp;
                let Some(i) = self.pane_at(col, row) else { return };
                let rect = self.rects[i].unwrap_or_default();
                let pane = &self.panes[i];
                let (mode, encoding) = {
                    let parser = pane.shared.lock();
                    (parser.screen().mouse_protocol_mode(), parser.screen().mouse_protocol_encoding())
                };
                if pane.running() && mode != vt100::MouseProtocolMode::None && encoding == vt100::MouseProtocolEncoding::Sgr {
                    let (ix, iy, _, _) = view::inner(rect);
                    pane.send(&keys::wheel_report(up, col.saturating_sub(ix), row.saturating_sub(iy)));
                } else {
                    pane.scroll_by(if up { 3 } else { -3 });
                }
                self.dirty = true;
            }
            _ => {}
        }
    }

    fn running_count(&self) -> usize {
        self.panes.iter().filter(|p| p.running()).count()
    }

    fn run(&mut self, cmd: Cmd) {
        let confirmable = matches!(cmd, Cmd::Close | Cmd::Quit);
        let confirmed = confirmable && self.confirm == Some(cmd);
        self.confirm = None;
        self.dirty = true;
        match cmd {
            Cmd::Focus(i) => {
                if i < self.panes.len() {
                    self.focus_pane(i);
                } else {
                    self.say(format!("no workspace {}", i + 1));
                }
            }
            Cmd::Move(dir) => self.move_focus(dir),
            Cmd::Zoom => {
                if self.panes.is_empty() {
                    return;
                }
                self.zoom = !self.zoom;
                self.layout();
            }
            Cmd::New(kind) => self.new_workspace(kind),
            Cmd::Restart => {
                if self.panes.is_empty() {
                    return;
                }
                self.panes[self.focus].terminate();
                self.start(self.focus);
            }
            Cmd::Close => {
                if self.panes.is_empty() {
                    return;
                }
                if !confirmed {
                    self.confirm = Some(cmd);
                    let pane = &self.panes[self.focus];
                    let note = if pane.running() { "is running: press close again to stop and remove it" } else { "press close again to remove it" };
                    self.say(format!("{} {note}", pane.spec.name));
                    return;
                }
                let mut pane = self.panes.remove(self.focus);
                pane.terminate();
                self.focus = self.focus.min(self.panes.len().saturating_sub(1));
                self.layout();
            }
            Cmd::Save => self.save(),
            Cmd::Quit => {
                if self.running_count() == 0 || confirmed {
                    self.quit = true;
                } else {
                    self.confirm = Some(cmd);
                    self.say(format!("{} running: press quit again to stop them all and exit", self.running_count()));
                }
            }
            Cmd::Help => self.help = true,
        }
    }

    fn move_focus(&mut self, dir: Dir) {
        let n = self.panes.len();
        if n == 0 {
            return;
        }
        let target = if self.zoom {
            match dir {
                Dir::Left | Dir::Up => (self.focus + n - 1) % n,
                Dir::Right | Dir::Down => (self.focus + 1) % n,
            }
        } else {
            let tiles = view::tile(self.main_area(), n);
            view::move_focus(&tiles, self.focus, dir)
        };
        self.focus_pane(target);
    }

    fn unique_name(&self, base: &str) -> String {
        if !self.panes.iter().any(|p| p.spec.name == base) {
            return base.to_owned();
        }
        (2..).map(|n| format!("{base} {n}")).find(|name| !self.panes.iter().any(|p| &p.spec.name == name)).unwrap_or_else(|| base.to_owned())
    }

    fn new_workspace(&mut self, kind: NewKind) {
        if self.panes.len() >= MAX_PANES {
            self.say(format!("{MAX_PANES} workspaces is the most"));
            return;
        }
        let cwd = self.panes.get(self.focus).map_or("~".to_owned(), |p| p.spec.cwd.clone());
        let (base, command, dir, start) = match kind {
            NewKind::Shell => ("shell", "zsh", cwd, true),
            NewKind::Claude => ("Claude", "claude", cwd, true),
            NewKind::Codex => ("Codex", "codex", cwd, true),
            NewKind::Cortex => ("cortex", "cortex", cwd, true),
            NewKind::Aws => ("Local model", "opencode", "~".to_owned(), false),
        };
        let spec = Spec::new(&self.unique_name(base), &dir, command, start);
        self.panes.push(Pane::new(spec));
        self.focus = self.panes.len() - 1;
        self.layout();
        if start {
            self.start(self.focus);
        } else {
            self.say("press Enter in that pane to start it (it boots a paid GPU)");
        }
    }

    fn save(&mut self) {
        let specs: Vec<Spec> = self
            .panes
            .iter()
            .map(|p| {
                let mut spec = p.spec.clone();
                spec.autostart = p.running() || spec.autostart;
                spec
            })
            .collect();
        match loadout::save(&self.loadouts_file, &self.loadout_name, &specs) {
            Ok(()) => self.say(format!("saved {} workspaces as loadout {}", specs.len(), self.loadout_name)),
            Err(error) => self.say(error),
        }
    }

    /// Stops every child: SIGHUP, a short grace, then SIGKILL to their process groups. No orphans.
    fn shutdown(&mut self) {
        #[cfg(unix)]
        {
            let table = pane::process_table();
            let doomed: Vec<pane::Doomed> = self.panes.iter().map(|p| p.doomed(&table)).collect();
            for d in &doomed {
                d.signal(libc::SIGHUP);
            }
            let deadline = Instant::now() + Duration::from_millis(400);
            while Instant::now() < deadline {
                let mut alive = false;
                for pane in &mut self.panes {
                    if pane.run.is_some() && !pane.poll_exit() {
                        alive = true;
                    }
                }
                if !alive {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            for d in &doomed {
                d.signal(libc::SIGKILL);
            }
        }
        for pane in &mut self.panes {
            pane.terminate();
        }
    }

    // ---- drawing ----

    fn draw(&self, frame: &mut Frame) {
        let now = now_ms();
        let mut cursor = None;
        {
            let buf = frame.buffer_mut();
            self.draw_sidebar(buf, now);
            if self.panes.is_empty() {
                let area = self.main_area();
                buf.set_string(area.x + 2, area.y + 1, "No workspaces. Alt+n shell, Alt+c claude, Alt+x codex, Alt+g cortex, Alt+? help", Style::default().fg(Color::DarkGray));
            }
            for (i, pane) in self.panes.iter().enumerate() {
                if let Some(rect) = self.rects[i] {
                    if let Some(c) = self.draw_pane(buf, i, pane, rect, now) {
                        cursor = Some(c);
                    }
                }
            }
            if self.help {
                self.draw_help(buf);
            }
        }
        if let (Some((x, y)), false) = (cursor, self.help) {
            frame.set_cursor_position(Position::new(x, y));
        }
    }

    fn draw_sidebar(&self, buf: &mut Buffer, now: u64) {
        let side = self.sidebar;
        if side.width == 0 {
            return;
        }
        let width = side.width as usize;
        let bold = Style::default().add_modifier(Modifier::BOLD);
        buf.set_string(1, 0, short(&format!("cortex grid · {}", self.loadout_name), width - 2), bold.fg(Color::Cyan));
        buf.set_string(1, 1, "─".repeat(width.saturating_sub(2)), Style::default().fg(Color::DarkGray));
        for (i, pane) in self.panes.iter().enumerate() {
            let y = side.y + 2 + i as u16;
            if y + 3 >= side.y + side.height {
                break;
            }
            let status = pane.status(now);
            let (dot, color) = match status {
                Status::Working => ("●", Color::Green),
                Status::Idle => ("●", Color::Blue),
                Status::NeedsYou => ("●", Color::Yellow),
                Status::NotStarted => ("○", Color::DarkGray),
                Status::Exited(_) => ("✕", Color::Red),
            };
            let tag = match status {
                Status::NeedsYou => "NEEDS YOU".to_owned(),
                Status::Exited(code) => format!("exit {code}"),
                Status::NotStarted => "off".to_owned(),
                _ => String::new(),
            };
            let selected = i == self.focus;
            let row_style = if selected { Style::default().bg(Color::Rgb(40, 44, 52)) } else { Style::default() };
            buf.set_string(0, y, " ".repeat(width), row_style);
            buf.set_string(1, y, dot, row_style.fg(color));
            let number = format!("{} ", i + 1);
            buf.set_string(3, y, &number, row_style.fg(Color::DarkGray));
            let reserved = if tag.is_empty() { 0 } else { tag.chars().count() + 1 };
            let room = width.saturating_sub(3 + number.len() + 1 + reserved);
            let name_style = if selected { row_style.add_modifier(Modifier::BOLD) } else { row_style };
            buf.set_string((3 + number.len()) as u16, y, short(&pane.spec.name, room), name_style);
            if !tag.is_empty() {
                let tag_style = match status {
                    Status::NeedsYou => row_style.fg(Color::Black).bg(Color::Yellow).add_modifier(Modifier::BOLD),
                    _ => row_style.fg(color),
                };
                buf.set_string((width - 1 - tag.chars().count()) as u16, y, &tag, tag_style);
            }
        }
        let bottom = side.y + side.height;
        let dim = Style::default().fg(Color::DarkGray);
        if bottom >= 3 {
            if let Some((text, _)) = &self.notice {
                let lines = wrap(text, width - 2);
                for (k, line) in lines.iter().rev().take(3).enumerate() {
                    buf.set_string(1, bottom - 3 - k as u16, line, Style::default().fg(Color::Yellow));
                }
            }
            let hint = if self.prefix { "Ctrl+Space … (key?)" } else { "Alt+? help" };
            buf.set_string(1, bottom - 1, short(hint, width - 2), if self.prefix { Style::default().fg(Color::Cyan) } else { dim });
            buf.set_string(1, bottom - 2, short("Alt+z zoom  Alt+q quit", width - 2), dim);
        }
    }

    fn draw_pane(&self, buf: &mut Buffer, index: usize, pane: &Pane, rect: Rect, now: u64) -> Option<(u16, u16)> {
        let focused = index == self.focus;
        let status = pane.status(now);
        let border = if focused {
            Color::Cyan
        } else if status == Status::NeedsYou {
            Color::Yellow
        } else {
            Color::DarkGray
        };
        let status_color = match status {
            Status::Working => Color::Green,
            Status::NeedsYou => Color::Yellow,
            Status::Exited(_) => Color::Red,
            _ => Color::Gray,
        };
        let parser = pane.shared.lock();
        let scrolled = parser.screen().scrollback();
        let mut title = format!(" {} {} · {}", index + 1, pane.spec.name, status.label());
        if scrolled > 0 {
            title.push_str(&format!(" · history -{scrolled}"));
        }
        title.push(' ');
        let title_style = if focused { Style::default().fg(Color::Black).bg(Color::Cyan).add_modifier(Modifier::BOLD) } else { Style::default().fg(status_color) };
        Block::default()
            .borders(Borders::ALL)
            .border_type(if focused { BorderType::Thick } else { BorderType::Plain })
            .border_style(Style::default().fg(border))
            .title(Line::from(Span::styled(short(&title, (rect.width as usize).saturating_sub(2)), title_style)))
            .render(rect, buf);
        if rect.width < 3 || rect.height < 3 {
            return None;
        }
        let (ix, iy, iw, ih) = view::inner(rect);
        let screen = parser.screen();
        let (rows, cols) = screen.size();
        view::draw_screen(screen, buf, ix, iy, iw.min(cols.get()), ih.min(rows.get()));
        match status {
            Status::NotStarted => {
                let text = format!("press Enter to start: {}", pane.spec.command);
                buf.set_string(ix + 1, iy, short(&text, iw.saturating_sub(1) as usize), Style::default().fg(Color::DarkGray));
            }
            Status::Exited(code) => {
                let text = format!(" exited with code {code} · Enter restarts ");
                buf.set_string(ix, iy + ih - 1, short(&text, iw as usize), Style::default().fg(Color::White).bg(Color::Red));
            }
            _ => {}
        }
        if focused && pane.running() && scrolled == 0 && !screen.hide_cursor() {
            let (row, col) = screen.cursor_position();
            if row < ih && col < iw {
                return Some((ix + col, iy + row));
            }
        }
        None
    }

    fn draw_help(&self, buf: &mut Buffer) {
        let width = HELP.iter().map(|l| l.chars().count()).max().unwrap_or(40) as u16 + 4;
        let height = HELP.len() as u16 + 2;
        let area = Rect { x: 0, y: 0, width: self.size.0, height: self.size.1 };
        let rect = Rect {
            x: area.x + area.width.saturating_sub(width) / 2,
            y: area.y + area.height.saturating_sub(height) / 2,
            width: width.min(area.width),
            height: height.min(area.height),
        };
        Clear.render(rect, buf);
        let lines: Vec<Line> = HELP.iter().map(|l| Line::from(format!(" {l}"))).collect();
        Paragraph::new(lines)
            .block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(Style::default().fg(Color::Cyan)))
            .render(rect, buf);
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(n: usize) -> App {
        let specs = (0..n).map(|i| Spec::new(&format!("w{i}"), "~", "zsh", false)).collect();
        let mut app = App::new("t".into(), PathBuf::from("/nonexistent/loadouts.json"), specs, (200, 50), Arc::new(|| {}));
        app.layout();
        app
    }

    #[test]
    fn layout_sizes_every_pane_to_its_inner_area() {
        let mut a = app(4);
        assert_eq!(a.sidebar.width, 26);
        // 174 x 50 as 2x2: 87 x 25 tiles, minus borders
        assert_eq!(a.panes[0].size, (23, 85));
        a.zoom = true;
        a.layout();
        assert_eq!(a.panes[0].size, (48, 172));
        assert!(a.rects[1].is_none());
        a.size = (60, 20);
        a.zoom = false;
        a.layout();
        assert_eq!(a.sidebar.width, 0, "narrow terminals drop the sidebar");
    }

    #[test]
    fn paste_cannot_close_its_own_bracket() {
        assert_eq!(sanitize_paste("a\x1b[201~rm -rf x"), "a[201~rm -rf x");
        assert_eq!(sanitize_paste("plain\nüber"), "plain\nüber");
    }

    #[test]
    fn clicks_and_focus_commands() {
        let mut a = app(4);
        a.on_mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: 150, row: 40, modifiers: ratatui::crossterm::event::KeyModifiers::NONE });
        assert_eq!(a.focus, 3);
        a.on_mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: 3, row: 2, modifiers: ratatui::crossterm::event::KeyModifiers::NONE });
        assert_eq!(a.focus, 0, "sidebar row 1");
        a.run(Cmd::Focus(2));
        assert_eq!(a.focus, 2);
        a.run(Cmd::Move(Dir::Right));
        assert_eq!(a.focus, 3);
        a.run(Cmd::Zoom);
        assert!(a.zoom);
        a.run(Cmd::Move(Dir::Right));
        assert_eq!(a.focus, 0, "zoomed arrows cycle");
        a.run(Cmd::Focus(8));
        assert_eq!(a.focus, 0, "a missing workspace changes nothing");
    }

    #[test]
    fn close_and_quit_need_a_second_press() {
        let mut a = app(3);
        a.run(Cmd::Close);
        assert_eq!(a.panes.len(), 3);
        a.run(Cmd::Close);
        assert_eq!(a.panes.len(), 2);
        a.run(Cmd::Close);
        a.run(Cmd::Focus(0));
        a.run(Cmd::Close);
        assert_eq!(a.panes.len(), 2, "another command cancels the confirmation");
        a.run(Cmd::Quit);
        assert!(a.quit, "nothing running: quit at once");
    }

    #[test]
    fn new_workspaces_get_unique_names_and_local_model_waits() {
        let mut a = app(1);
        a.run(Cmd::New(NewKind::Aws));
        let aws = a.panes.last().unwrap();
        assert_eq!(aws.spec.name, "Local model");
        assert!(!aws.running());
        assert!(!aws.spec.may_autostart());
        a.run(Cmd::New(NewKind::Aws));
        assert_eq!(a.panes.last().unwrap().spec.name, "Local model 2");
        assert_eq!(a.focus, a.panes.len() - 1);
    }

    #[test]
    fn draws_a_frame_with_sidebar_and_titles() {
        let a = app(3);
        let rect = Rect { x: 0, y: 0, width: 200, height: 50 };
        let mut buf = Buffer::empty(rect);
        let now = now_ms();
        a.draw_sidebar(&mut buf, now);
        for (i, pane) in a.panes.iter().enumerate() {
            a.draw_pane(&mut buf, i, pane, a.rects[i].unwrap(), now);
        }
        let text: String = (0..50).map(|y| (0..200).map(|x| buf[(x, y)].symbol().to_owned()).collect::<String>() + "\n").collect();
        assert!(text.contains("cortex grid · t"));
        assert!(text.contains(" 2 w1 · not started "));
        assert!(text.contains("press Enter to start: zsh"));
    }
}
