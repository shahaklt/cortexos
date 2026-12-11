//! The TUI: a conversation (like Claude Code, Codex and opencode) with slash commands and
//! autocomplete, `@file` mentions, `!shell`, `#notes`, history, queued prompts, and a live
//! dashboard of usage, models and what each agent is fetching.
//!
//! It redraws only when something changed (a key, an agent event, or a spinner tick while agents
//! run) and sleeps in `poll` otherwise, so an idle cortex-cli costs no CPU.

mod complete;
mod fx;
mod dash;
mod render;
mod theme;

use complete::{COMMANDS, Context, Kind, Popup, resolve};
use cortexos::Record;
use cortexos::cortex::difficulty::{Level, Signals, assess};
use cortexos::cortex::models::Config;
use cortexos::cortex::orchestrate::{self, Event};
use cortexos::cortex::prefs;
use cortexos::cortex::profile::Profile;
use dash::compact;
use ratatui::DefaultTerminal;
use ratatui::Frame;
use ratatui::crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste, Event as Key, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::event::{KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use render::{label, markdown, uw, wrap_hard, wrap_spans};
use std::collections::VecDeque;
use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use theme::Theme;

mod agents_view;

pub(crate) const SPINNER: [&str; 8] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧"];

pub(crate) fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max { text.to_owned() } else { format!("{}…", text.chars().take(max.saturating_sub(1)).collect::<String>()) }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

#[derive(PartialEq, Clone, Copy)]
pub(crate) enum AgentState {
    Running,
    Done,
    Failed,
}

pub(crate) struct Agent {
    pub id: String,
    #[allow(dead_code)]
    pub role: String,
    pub model: String,
    pub level: u8,
    #[allow(dead_code)]
    pub task: String,
    pub state: AgentState,
    pub text: String,
    pub tin: u64,
    pub tout: u64,
    pub cost: f64,
    pub baseline: f64,
    pub cached: bool,
    pub started: Instant,
    pub ended: Option<Instant>,
    pub acts: Vec<(String, String)>,
}

pub(crate) struct Run {
    pub started: Instant,
    pub ended: Option<Instant>,
    pub assessed: Option<(u8, Level, String)>,
    pub plan: Vec<(String, String, u8)>,
    pub agents: Vec<Agent>,
    pub notes: Vec<String>,
    pub memory: Option<String>,
    pub result: Option<(bool, String)>,
    pub footer: Option<String>,
    /// What the orchestrator booked for the whole run: spent, baseline, tokens.
    pub totals: Option<(f64, f64, u64)>,
}

pub(crate) enum Item {
    Welcome,
    User(String),
    Notice(String),
    Error(String),
    Table(String, Vec<(String, String)>),
    Text(String),
    Shell { cmd: String, out: String, running: bool },
    Run(Box<Run>),
}

pub(crate) struct Feed {
    pub agent: String,
    pub model: String,
    pub kind: String,
    pub detail: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Dash {
    Auto,
    On,
    Off,
}

enum Bg {
    Shell(usize, String),
    Update(Result<String, String>),
}

#[derive(Default)]
struct Input {
    chars: Vec<char>,
    cursor: usize,
}

impl Input {
    fn text(&self) -> String { self.chars.iter().collect() }
    fn is_empty(&self) -> bool { self.chars.is_empty() }
    fn set(&mut self, text: &str) { self.chars = text.chars().collect(); self.cursor = self.chars.len(); }
    fn clear(&mut self) { self.chars.clear(); self.cursor = 0; }
    fn insert(&mut self, c: char) { self.chars.insert(self.cursor, c); self.cursor += 1; }
    fn insert_str(&mut self, text: &str) { for c in text.replace("\r\n", "\n").replace('\r', "\n").chars() { self.insert(c); } }
    fn backspace(&mut self) { if self.cursor > 0 { self.cursor -= 1; self.chars.remove(self.cursor); } }
    fn delete(&mut self) { if self.cursor < self.chars.len() { self.chars.remove(self.cursor); } }
    fn line_start(&self) -> usize { self.chars[..self.cursor].iter().rposition(|c| *c == '\n').map_or(0, |i| i + 1) }
    fn line_end(&self) -> usize { self.chars[self.cursor..].iter().position(|c| *c == '\n').map_or(self.chars.len(), |i| self.cursor + i) }
    fn kill_to_end(&mut self) {
        let mut end = self.line_end();
        if end == self.cursor && end < self.chars.len() { end += 1; }
        self.chars.drain(self.cursor..end);
    }
    fn kill_to_start(&mut self) { let start = self.line_start(); self.chars.drain(start..self.cursor); self.cursor = start; }
    fn word_left(&self) -> usize {
        let mut i = self.cursor;
        while i > 0 && self.chars[i - 1].is_whitespace() { i -= 1; }
        while i > 0 && !self.chars[i - 1].is_whitespace() { i -= 1; }
        i
    }
    fn word_right(&self) -> usize {
        let mut i = self.cursor;
        while i < self.chars.len() && self.chars[i].is_whitespace() { i += 1; }
        while i < self.chars.len() && !self.chars[i].is_whitespace() { i += 1; }
        i
    }
    fn kill_word(&mut self) { let start = self.word_left(); self.chars.drain(start..self.cursor); self.cursor = start; }
    fn on_first_line(&self) -> bool { !self.chars[..self.cursor].contains(&'\n') }
    fn on_last_line(&self) -> bool { !self.chars[self.cursor..].contains(&'\n') }
    fn up(&mut self) {
        let column = self.cursor - self.line_start();
        let start = self.line_start();
        if start == 0 { return; }
        let prev_end = start - 1;
        let prev_start = self.chars[..prev_end].iter().rposition(|c| *c == '\n').map_or(0, |i| i + 1);
        self.cursor = (prev_start + column).min(prev_end);
    }
    fn down(&mut self) {
        let column = self.cursor - self.line_start();
        let end = self.line_end();
        if end >= self.chars.len() { return; }
        let next_start = end + 1;
        let next_end = self.chars[next_start..].iter().position(|c| *c == '\n').map_or(self.chars.len(), |i| next_start + i);
        self.cursor = (next_start + column).min(next_end);
    }
    /// Visual rows of the text wrapped to `width`, and where the cursor lands in them.
    fn layout(&self, width: usize) -> (Vec<String>, usize, usize) {
        let width = width.max(4);
        let (mut rows, mut cursor_row, mut cursor_col) = (Vec::new(), 0, 0);
        let mut base = 0;
        for logical in self.chars.split(|c| *c == '\n') {
            let text: String = logical.iter().collect();
            let wrapped = wrap_hard(&text, width);
            if self.cursor >= base && self.cursor <= base + logical.len() {
                let mut pos = self.cursor - base;
                for (i, row) in wrapped.iter().enumerate() {
                    let len = row.chars().count();
                    if pos < len || i == wrapped.len() - 1 {
                        cursor_row = rows.len() + i;
                        cursor_col = uw(&row.chars().take(pos.min(len)).collect::<String>());
                        break;
                    }
                    pos -= len;
                }
            }
            rows.extend(wrapped);
            base += logical.len() + 1;
        }
        (rows, cursor_row, cursor_col)
    }
}

pub(crate) struct App {
    pub cfg: Config,
    cwd: PathBuf,
    record: Arc<Record>,
    pub theme: Theme,
    pub items: Vec<Item>,
    input: Input,
    popup: Option<Popup>,
    popup_sel: usize,
    history: Vec<String>,
    history_pos: Option<usize>,
    history_draft: String,
    history_path: Option<PathBuf>,
    scroll: usize,
    running: bool,
    rx: Option<Receiver<Event>>,
    bg_tx: std::sync::mpsc::Sender<Bg>,
    bg_rx: Receiver<Bg>,
    queue: VecDeque<String>,
    verbose: bool,
    dash: Dash,
    session_context: bool,
    last_exchange: Option<(String, String)>,
    attached: Vec<(String, String)>,
    skills: Vec<String>,
    runs: Vec<(i64, String)>,
    held_files: Vec<String>,
    agents_view: Option<agents_view::AgentsView>,
    popup_token: String,
    pub feed: VecDeque<Feed>,
    pub week: Vec<u64>,
    pub day_spent: f64,
    pub frame: usize,
    branch: String,
    born: Instant,
    /// Animations keep redrawing until this moment, then the screen goes still.
    anim_until: Instant,
    /// A brief colour flash on the mode pill: when it started and what colour.
    pulse: Option<(Instant, Color)>,
    run_started: Option<Instant>,
    dirty: bool,
    quit: bool,
    last_ctrl_c: Option<Instant>,
    last_esc: Option<Instant>,
    notice: Option<(String, Instant)>,
    update_note: Option<String>,
    /// First-run questions in progress: the index of the question waiting for an answer.
    setup: Option<usize>,
}

impl App {
    pub fn model_color(&self, id: &str) -> Color {
        let index = self.cfg.models.iter().position(|m| m.id == id).unwrap_or(0);
        self.theme.models[index % self.theme.models.len()]
    }

    fn push(&mut self, item: Item) {
        self.items.push(item);
        self.scroll = 0;
        self.dirty = true;
    }
    fn notice(&mut self, text: impl Into<String>) { self.push(Item::Notice(text.into())); }
    fn error(&mut self, text: impl Into<String>) { self.push(Item::Error(text.into())); }
    fn table(&mut self, title: &str, rows: Vec<(String, String)>) { self.push(Item::Table(title.into(), rows)); }
    fn flash(&mut self, text: impl Into<String>) { self.notice = Some((text.into(), Instant::now())); self.dirty = true; }

    fn current_run(&mut self) -> Option<&mut Run> {
        self.items.iter_mut().rev().find_map(|i| if let Item::Run(r) = i { Some(&mut **r) } else { None })
    }

    fn refresh_stats(&mut self) {
        let since = now() - 7 * 86_400;
        if let Ok(report) = self.record.cortex_usage(since, 12) {
            let today = (now() / 86_400) as i64;
            let mut week = vec![0u64; 7];
            for day in report["by_day"].as_array().into_iter().flatten() {
                if let Some(date) = day["day"].as_str() {
                    // days are local dates; place them by position from the newest
                    let _ = date;
                }
            }
            let days: Vec<u64> = report["by_day"].as_array().map(|a| a.iter().map(|d| d["tokens"].as_u64().unwrap_or(0)).collect()).unwrap_or_default();
            let take = days.len().min(7);
            week.splice(7 - take.., days[days.len() - take..].iter().copied());
            let _ = today;
            self.week = week;
            self.runs = report["recent_runs"].as_array().map(|a| a.iter().filter_map(|r| Some((r["id"].as_i64()?, r["task"].as_str()?.chars().take(60).collect()))).collect()).unwrap_or_default();
        }
        self.day_spent = self.record.cortex_spent_since(now() - 86_400).unwrap_or(0.0);
    }

    fn refresh_skills(&mut self) {
        self.skills = self.record.skills().map(|rows| rows.into_iter().map(|r| r.bundle.name).collect()).unwrap_or_default();
    }

    // ───────────────────────── running tasks

    fn start_run(&mut self, text: String) {
        self.run_started = Some(Instant::now());
        self.launch(text, false);
    }

    fn launch(&mut self, text: String, resume: bool) {
        let mut extra = String::new();
        if self.session_context {
            if let Some((task, answer)) = &self.last_exchange {
                extra.push_str(&format!("# Previous exchange\nUser: {}\nResult: {}\n\n", truncate(task, 300), truncate(answer, 600)));
            }
        }
        for (name, body) in self.attached.drain(..) {
            extra.push_str(&format!("# {name}\n{body}\n\n"));
        }
        let mut mentioned = 0;
        for word in text.split_whitespace().filter_map(|w| w.strip_prefix('@')) {
            let path = self.cwd.join(word);
            if mentioned < 3 && path.is_file() && std::fs::metadata(&path).is_ok_and(|m| m.len() <= 20_000) {
                if let Ok(body) = std::fs::read_to_string(&path) {
                    extra.push_str(&format!("# File {word}\n```\n{body}\n```\n\n"));
                    mentioned += 1;
                }
            }
        }
        self.push(Item::User(text.clone()));
        self.push(Item::Run(Box::new(Run { started: Instant::now(), ended: None, assessed: None, plan: vec![], agents: vec![], notes: vec![], memory: None, result: None, footer: None, totals: None })));
        self.feed.clear();
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.running = true;
        self.cfg.cancel.store(false, std::sync::atomic::Ordering::Relaxed);
        let mut config = self.cfg.clone();
        config.extra_context = extra;
        let (record, cwd) = (Arc::clone(&self.record), self.cwd.clone());
        let task = text;
        std::thread::spawn(move || {
            let outcome = if resume { orchestrate::resume(&record, &config, &cwd, &tx) } else { cortexos::cortex::persist::run(&record, &config, &task, &cwd, &tx) };
            if let Err(error) = outcome {
                let _ = tx.send(Event::Note(format!("✗ {error}")));
                let _ = tx.send(Event::Finished { run: 0, ok: false, text: String::new(), cost: 0.0, baseline: 0.0, tokens: 0 });
            }
        });
    }

    fn cancel(&mut self) {
        self.cfg.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        self.flash("cancelling: stopping agents…");
    }

    fn apply(&mut self, event: Event) {
        self.dirty = true;
        let baseline_spec = self.cfg.baseline().cloned();
        match event {
            Event::RunStarted { level, score, reasons, mode, .. } => {
                if let Some(run) = self.current_run() { run.assessed = Some((score, level, format!("{mode}  {}", reasons.join("  ")))); }
            }
            Event::Planned { subtasks } => {
                if let Some(run) = self.current_run() { run.plan = subtasks; }
            }
            Event::AgentStarted { agent, role, model, level, task } => {
                if let Some(run) = self.current_run() {
                    run.agents.push(Agent { id: agent, role, model, level, task, state: AgentState::Running, text: String::new(), tin: 0, tout: 0, cost: 0.0, baseline: 0.0, cached: false, started: Instant::now(), ended: None, acts: vec![] });
                }
            }
            Event::Activity { agent, kind, detail } => {
                if agent == "memory" {
                    if let Some(run) = self.current_run() { run.memory = Some(detail); }
                    return;
                }
                let mut model = String::new();
                if let Some(run) = self.current_run() {
                    if let Some(a) = run.agents.iter_mut().rev().find(|a| a.id == agent && a.state == AgentState::Running) {
                        model = a.model.clone();
                        if kind == "usage" {
                            let mut parts = detail.split_whitespace().filter_map(|n| n.parse::<u64>().ok());
                            a.tin = parts.next().unwrap_or(a.tin);
                            a.tout = parts.next().unwrap_or(a.tout);
                            return;
                        }
                        a.acts.push((kind.clone(), detail.clone()));
                        if a.acts.len() > 300 { a.acts.remove(0); }
                    }
                }
                if kind != "usage" {
                    self.feed.push_back(Feed { agent, model, kind, detail });
                    if self.feed.len() > 40 { self.feed.pop_front(); }
                }
            }
            Event::AgentDone { agent, ok, text, tokens_in, tokens_out, cost, cached, .. } => {
                if let Some(run) = self.current_run() {
                    if let Some(a) = run.agents.iter_mut().rev().find(|a| a.id == agent && a.state == AgentState::Running) {
                        a.state = if ok { AgentState::Done } else { AgentState::Failed };
                        a.text = text;
                        a.ended = Some(Instant::now());
                        a.cached = cached;
                        a.tin = tokens_in;
                        a.tout = tokens_out;
                        a.cost = cost;
                        a.baseline = baseline_spec.as_ref().map_or(0.0, |m| m.cost(a.tin, a.tout)).max(a.cost);
                    }
                }
                if let Ok(spent) = self.record.cortex_spent_since(now() - 86_400) {
                    self.day_spent = spent;
                }
            }
            Event::Note(note) => {
                if let Some(run) = self.current_run() { run.notes.push(note); }
            }
            Event::Finished { ok, text, cost, baseline, tokens, .. } => {
                let cancelled = self.cfg.cancel.load(std::sync::atomic::Ordering::Relaxed);
                self.running = false;
                self.rx = None;
                self.run_started = None;
                let c = if ok && !cancelled { self.theme.ok } else { self.theme.bad };
                self.flare(c);
                let task = self.items.iter().rev().find_map(|i| if let Item::User(t) = i { Some(t.clone()) } else { None }).unwrap_or_default();
                if let Some(run) = self.current_run() {
                    run.ended = Some(Instant::now());
                    run.totals = Some((cost, baseline, tokens));
                    run.footer = Some(format!("{} tokens · API-equivalent ${cost:.3} · saved ${:.3}{}", compact(tokens), (baseline - cost).max(0.0), if cancelled { " · cancelled" } else { "" }));
                    if !text.is_empty() { run.result = Some((ok, text.clone())); }
                }
                if ok && !text.is_empty() { self.last_exchange = Some((task, text)); }
                self.refresh_stats();
                self.refresh_held();
                if let Some(next) = self.queue.pop_front() { self.start_run(next); }
            }
        }
    }

    // ───────────────────────── input

    fn context(&self) -> Context<'_> {
        Context { models: self.cfg.models.iter().map(|m| m.id.clone()).collect(), skills: &self.skills, runs: &self.runs, cwd: &self.cwd, held: &self.held_files }
    }

    fn refresh_popup(&mut self) {
        let popup = complete::compute(&self.input.chars, self.input.cursor, &self.context());
        // The highlight goes back to the top whenever the word being completed changes, so it can
        // never point past the end of a shorter list.
        let token: String = popup.as_ref().map(|p| self.input.chars[p.start.min(self.input.chars.len())..p.end.min(self.input.chars.len())].iter().collect()).unwrap_or_default();
        if token != self.popup_token || popup.as_ref().map(|p| p.start) != self.popup.as_ref().map(|p| p.start) { self.popup_sel = 0; }
        self.popup_token = token;
        if let Some(p) = &popup { self.popup_sel = self.popup_sel.min(p.items.len().saturating_sub(1)); }
        self.popup = popup;
    }

    fn refresh_held(&mut self) {
        self.held_files = cortexos::cortex::held::find(None).map(|h| cortexos::cortex::held::files(&h)).unwrap_or_default();
    }

    /// Takes the highlighted entry. Returns true when the prompt should now be submitted.
    fn accept(&mut self) -> bool {
        // Work from what is in the box right now, not from a popup computed before the last edit.
        self.refresh_popup();
        let Some(popup) = self.popup.take() else { return false };
        let Some(item) = popup.items.get(self.popup_sel.min(popup.items.len().saturating_sub(1))).cloned() else { return false };
        let end = popup.end.min(self.input.chars.len());
        let start = popup.start.min(end);
        let typed: String = self.input.chars[start..end].iter().collect();
        let exact = typed == item.insert;
        // Enter on something already typed in full means "send it", not "complete it again".
        if exact && (popup.kind != Kind::Command || item.complete) {
            self.popup_token.clear();
            return popup.kind == Kind::Command || self.input.chars.get(end).is_none();
        }
        self.input.chars.splice(start..end, item.insert.chars());
        self.input.cursor = start + item.insert.chars().count();
        // A finished word gets a space after it so the next one can start; a folder keeps going.
        let folder = item.insert.ends_with('/');
        if popup.kind == Kind::Command || !folder { self.input.insert(' '); }
        self.refresh_popup();
        false
    }

    /// `/held`, `/approve [file...]`, `/reject` for changes held by approval mode `ask`.
    fn held_command(&mut self, name: &str, arg: &str) {
        use cortexos::cortex::held;
        let Some(h) = held::find(None) else { return self.notice("nothing is held for approval (use /approval ask to hold changes)") };
        let files: Vec<String> = arg.split_whitespace().map(str::to_owned).collect();
        match name {
            "held" => {
                let text = match files.first() { Some(f) => held::diff(&h, Some(f)), None => format!("{}\n{}", h.task, held::stat(&h)) };
                self.push(Item::Text(if text.trim().is_empty() { "no differences".into() } else { text }));
            }
            "approve" => match held::approve(&h, &files) { Ok(m) => self.notice(m), Err(e) => self.error(e) },
            _ => { let m = held::reject(&h); self.notice(m); }
        }
        self.refresh_held();
    }

    fn seconds(&self) -> f32 { self.born.elapsed().as_secs_f32() }

    /// Colour animation only on truecolor themes; mono stays still.
    fn animated(&self) -> bool { fx::rgb(self.theme.accent).is_some() || fx::rgb(self.theme.dim).is_some() }

    fn animating(&self) -> bool { self.running || Instant::now() < self.anim_until }

    fn flare(&mut self, color: Color) {
        self.pulse = Some((Instant::now(), color));
        self.anim_until = self.anim_until.max(Instant::now() + Duration::from_millis(900));
        self.dirty = true;
    }

    fn history_move(&mut self, older: bool) {
        if self.history.is_empty() { return; }
        let next = match (self.history_pos, older) {
            (None, true) => { self.history_draft = self.input.text(); Some(self.history.len() - 1) }
            (Some(0), true) => Some(0),
            (Some(i), true) => Some(i - 1),
            (Some(i), false) if i + 1 < self.history.len() => Some(i + 1),
            (Some(_), false) => None,
            (None, false) => None,
        };
        self.history_pos = next;
        let text = next.map_or_else(|| self.history_draft.clone(), |i| self.history[i].clone());
        self.input.set(&text);
    }

    fn remember(&mut self, text: &str) {
        if self.history.last().is_some_and(|last| last == text) { return; }
        self.history.push(text.to_owned());
        if let Some(path) = &self.history_path {
            use std::io::Write;
            if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(file, "{}", serde_json::json!(text));
            }
        }
    }

    /// Ask the first-run questions, one per Enter. Skippable: an empty answer or `skip` keeps the default.
    fn start_setup(&mut self) {
        self.setup = Some(0);
        self.notice(format!("First run, 2 quick questions (Enter to skip each; a /command ends them; /setup asks again later).\n{}", prefs::SETUP_QUESTIONS[0]));
    }

    /// Take the answer to the waiting setup question; asks the next one or finishes.
    fn setup_answer(&mut self, answer: &str) {
        let Some(step) = self.setup else { return };
        let path = self.record.profile_path();
        let message = match Profile::load(&path) {
            Ok(mut profile) => {
                let message = prefs::answer_setup(&mut self.cfg, &mut profile, step, answer);
                if let Err(error) = profile.save(&path) { self.error(error); }
                message
            }
            // Never overwrite a profile that could not be read.
            Err(error) => {
                self.error(error);
                "profile not changed".into()
            }
        };
        self.notice(message);
        if step + 1 < prefs::SETUP_QUESTIONS.len() {
            self.setup = Some(step + 1);
            self.notice(prefs::SETUP_QUESTIONS[step + 1]);
        } else {
            self.setup = None;
            prefs::finish_setup(&mut self.cfg);
            let _ = self.cfg.save();
            self.flash("setup done. /terse and /me change these later");
        }
    }

    fn submit(&mut self) {
        let text = self.input.text().trim().to_owned();
        self.input.clear();
        self.popup = None;
        self.history_pos = None;
        // A waiting question takes any line that is not a command; a command ends the questions (ask again with /setup).
        if self.setup.is_some() {
            if !text.starts_with('/') { return self.setup_answer(&text); }
            self.setup = None;
        }
        if text.is_empty() { return; }
        self.remember(&text);
        if let Some(command) = text.strip_prefix('/') {
            return self.command(command);
        }
        if let Some(shell) = text.strip_prefix('!') {
            return self.shell(shell.trim());
        }
        if let Some(note) = text.strip_prefix('#') {
            return self.remember_note(note.trim());
        }
        if self.running {
            self.queue.push_back(text);
            self.flash(format!("queued ({} waiting)", self.queue.len()));
            return;
        }
        self.learn(&text);
        self.start_run(text);
    }

    /// A follow-up that says the last answer was wrong or did not work becomes a lesson every agent
    /// reads from the shared memory; "did not work" also nudges the router one notch harder.
    fn learn(&mut self, text: &str) {
        use cortexos::cortex::learn::{detect, nudge};
        let (Some(correction), Some((previous, _))) = (detect(text), self.last_exchange.clone()) else { return };
        let summary = format!("Correction after the task '{}': {}", truncate(&previous, 120), truncate(text, 240));
        let event = cortexos::agent_memory::Event { kind: "lesson", summary: &summary, outcome: None, files: vec![], commands: vec![], next_steps: None, project_path: self.cwd.to_str() };
        let _ = self.record.log_agent_event("cortex-cli", &event, now());
        let bias = nudge(self.cfg.bias, correction);
        if bias != self.cfg.bias {
            self.cfg.bias = bias;
            let _ = self.cfg.save();
        }
        self.flash("noted as a lesson for every agent");
    }

    fn remember_note(&mut self, note: &str) {
        if note.is_empty() { return; }
        let event = cortexos::agent_memory::Event { kind: "lesson", summary: note, outcome: None, files: vec![], commands: vec![], next_steps: None, project_path: self.cwd.to_str() };
        match self.record.log_agent_event("cortex-cli", &event, now()) {
            Ok(Some(_)) => self.notice(format!("remembered for every agent: {note}")),
            Ok(None) => self.error("capture is paused, so nothing was remembered"),
            Err(error) => self.error(error),
        }
    }

    fn shell(&mut self, cmd: &str) {
        if cmd.is_empty() { return; }
        self.push(Item::Shell { cmd: cmd.to_owned(), out: String::new(), running: true });
        let index = self.items.len() - 1;
        let (tx, cwd, cmd) = (self.bg_tx.clone(), self.cwd.clone(), cmd.to_owned());
        std::thread::spawn(move || {
            let out = std::process::Command::new("sh").current_dir(cwd).args(["-c", &cmd]).output().map(|o| {
                let mut text = String::from_utf8_lossy(&o.stdout).into_owned();
                text.push_str(&String::from_utf8_lossy(&o.stderr));
                text.chars().take(20_000).collect::<String>()
            });
            let _ = tx.send(Bg::Shell(index, out.unwrap_or_else(|e| e.to_string())));
        });
    }

    // ───────────────────────── commands

    fn command(&mut self, line: &str) {
        let mut parts = line.split_whitespace();
        let name = resolve(parts.next().unwrap_or_default()).to_owned();
        let rest: Vec<&str> = parts.collect();
        let arg = rest.join(" ");
        match name.as_str() {
            "help" | "" => self.help(),
            "agents" => self.agents_view = Some(agents_view::AgentsView::new()),
            "clear" => {
                self.items.clear();
                self.items.push(Item::Welcome);
                self.last_exchange = None;
                self.attached.clear();
                self.feed.clear();
                self.queue.clear();
                self.dirty = true;
            }
            "exit" => self.quit = true,
            "model" => self.cmd_model(&arg),
            "models" => self.cmd_models(&arg),
            "mode" => match arg.as_str() {
                "eco" | "balanced" | "max" => {
                    self.cfg.mode = arg.clone();
                    let saved = self.cfg.save();
                    self.notice(format!("mode: {arg}{}", saved.err().map(|e| format!(" (not saved: {e})")).unwrap_or_default()));
                }
                "" => self.notice(format!("mode: {} (eco, balanced or max; Shift+Tab cycles)", self.cfg.mode)),
                _ => self.error("mode is eco, balanced or max"),
            },
            "route" => self.cmd_route(&arg),
            "me" => match prefs::me_command(&self.record.profile_path(), &rest) {
                Ok(text) => self.notice(text),
                Err(error) => self.error(error),
            },
            "terse" => match prefs::style_command(&mut self.cfg, &arg) {
                Ok(text) => {
                    if !arg.is_empty() { let _ = self.cfg.save(); }
                    self.notice(text);
                }
                Err(error) => self.error(error),
            },
            "savings" => match prefs::savings_report(&self.record, &self.record.savings_path(), now() - 7 * 86_400) {
                Ok(report) => {
                    self.table("measured (provider usage, last 7 days)", report.measured);
                    self.table("estimated (characters / 4, not provider numbers)", report.estimated);
                }
                Err(error) => self.error(error),
            },
            "setup" => {
                if self.running { return self.flash("wait for the current task"); }
                self.start_setup();
            }
            "continue" => {
                if self.running { return self.flash("wait for the current task"); }
                self.launch("continue the last unfinished run".into(), true);
            }
            "forecast" => {
                let f = cortexos::cortex::forecast::forecast(&self.record, &self.cfg, now());
                self.notice(cortexos::cortex::forecast::describe(&f, now(), cortexos::habits::local_utc_offset_minutes()));
            }
            "usage" if rest.first() == Some(&"branches") => match self.record.cortex_by_branch(now() - 30 * 86_400) {
                Ok(rows) if !rows.is_empty() => self.table("spend per git branch, 30 days", rows.iter().map(|r| (r["branch"].as_str().unwrap_or("?").to_owned(), format!("{} runs · {} tok · ${:.2} · saved ${:.2}", r["runs"], compact(r["tokens"].as_u64().unwrap_or(0)), r["cost_usd"].as_f64().unwrap_or(0.0), r["saved_usd"].as_f64().unwrap_or(0.0)))).collect()),
                Ok(_) => self.notice("no runs on a git branch yet"),
                Err(error) => self.error(error.to_string()),
            },
            "usage" => self.cmd_usage(rest.first().and_then(|d| d.parse().ok()).unwrap_or(7)),
            "budget" => {
                match arg.as_str() {
                    "off" => self.cfg.budget_usd_day = None,
                    "" => {}
                    value => match value.trim_start_matches('$').parse::<f64>() {
                        Ok(v) if v > 0.0 => self.cfg.budget_usd_day = Some(v),
                        _ => return self.error("budget is a number of dollars, or off"),
                    },
                }
                let _ = self.cfg.save();
                let text = self.cfg.budget_usd_day.map_or("off".to_owned(), |b| format!("${b:.2} a day (${:.2} used in the last 24 hours)", self.day_spent));
                self.notice(format!("daily budget: {text}"));
            }
            "dash" => {
                self.dash = match arg.as_str() { "on" => Dash::On, "off" => Dash::Off, "auto" | "" => Dash::Auto, _ => return self.error("dash is auto, on or off") };
                self.flash(format!("dashboard: {}", match self.dash { Dash::Auto => "auto (while agents work)", Dash::On => "on", Dash::Off => "off" }));
            }
            "verbose" => { self.verbose = !self.verbose; self.flash(if self.verbose { "verbose: every fetch and full agent output" } else { "verbose off" }); }
            "resume" => match arg.parse::<i64>() {
                Ok(id) => match self.runs.iter().find(|(i, _)| *i == id) {
                    Some((_, task)) => { let task = task.clone(); self.input.set(&task); self.refresh_popup(); }
                    None => self.error(format!("no run {id}; /resume lists them")),
                },
                Err(_) => {
                    self.refresh_stats();
                    let rows = self.runs.iter().map(|(id, task)| (id.to_string(), task.clone())).collect::<Vec<_>>();
                    if rows.is_empty() { self.notice("no runs yet"); } else { self.table("recent runs (/resume <number> puts one back in the prompt)", rows); }
                }
            },
            "memory" => {
                let topic = if arg.is_empty() { self.last_exchange.as_ref().map(|(t, _)| t.clone()).unwrap_or_else(|| "this project".into()) } else { arg };
                match self.record.brief(&topic, self.cfg.brief_tokens, now()) {
                    Ok(brief) if !brief.trim().is_empty() => self.push(Item::Text(format!("## shared memory for “{}”\n{brief}", truncate(&topic, 60)))),
                    Ok(_) => self.notice("nothing relevant in cortexOS for that yet"),
                    Err(error) => self.error(error.to_string()),
                }
            }
            "handoff" => {
                let project = self.cwd.to_str().and_then(|p| self.record.resolve_project(p).ok().flatten());
                match self.record.latest_handoff(project) {
                    Ok(Some(h)) => self.push(Item::Text(format!("## last handoff\n{}", h["text"].as_str().unwrap_or_default()))),
                    _ => self.notice("no handoff yet. one is written after every run."),
                }
            }
            "skills" => {
                match self.record.skills_listing((!arg.is_empty()).then_some(arg.as_str()), 30) {
                    Ok(list) => {
                        let rows: Vec<(String, String)> = list["skills"].as_array().into_iter().flatten().map(|s| (s["name"].as_str().unwrap_or("").to_owned(), s["description"].as_str().unwrap_or("").chars().take(90).collect())).collect();
                        if rows.is_empty() { self.notice("no synced skills yet. `cortexos agent skills-sync` imports your local ones."); } else { self.table(&format!("skills ({} total)", list["total"]), rows); }
                    }
                    Err(error) => self.error(error.to_string()),
                }
                self.refresh_skills();
            }
            "skill" => match self.record.skill(&arg) {
                Ok(Some(row)) => {
                    let body = row.bundle.files.get("SKILL.md").cloned().unwrap_or_default();
                    self.attached.push((format!("Skill {}", row.bundle.name), body));
                    self.notice(format!("skill {} will go with your next task", row.bundle.name));
                }
                _ => self.error(format!("no skill named {arg}")),
            },
            "context" => {
                self.session_context = match arg.as_str() { "off" => false, "on" | "" => true, _ => return self.error("context is on or off") };
                self.notice(format!("previous exchange {} the next task", if self.session_context { "goes with" } else { "stays out of" }));
            }
            "compact" => { self.last_exchange = None; self.notice("previous exchange forgotten; the next task starts light"); }
            "diff" => self.shell("git diff --stat"),
            "status" => self.cmd_status(),
            "doctor" | "setup" | "today" => self.onboarding_command(&name, &rest),
            "todo" | "connect" => self.user_tool_command(&name, &rest),
            "theme" => match Theme::named(&arg) {
                Some(theme) => { self.theme = theme; self.dirty = true; }
                None => self.notice(format!("theme: {} (dark, light or mono)", self.theme.name)),
            },
            "permissions" | "plan" | "approval" => {
                let value = if name == "plan" { "plan" } else { arg.as_str() };
                if value.is_empty() {
                    let rows = cortexos::cortex::models::APPROVALS.iter().map(|m| (format!("{}{m}", if *m == self.cfg.approval { "● " } else { "  " }), approval_help(m).to_owned())).collect();
                    self.table("Approval mode (Ctrl+G cycles)", rows);
                } else if self.cfg.set_approval(value) {
                    let _ = self.cfg.save();
                    let m = self.cfg.approval.clone();
                    self.notice(format!("approval: {m} — {}", approval_help(&m)));
                } else {
                    self.notice(format!("approval: {} (plan, ask, edits or auto)", self.cfg.approval));
                }
            }
            "power" => {
                match arg.as_str() {
                    "on" => { self.cfg.power = true; let _ = self.cfg.save(); self.flare(self.theme.bad); self.notice("⚡ power on: agents may run any command, install tools and use the web without asking, with your account's full reach. /power off undoes it; plan mode stays read-only."); }
                    "off" => { self.cfg.power = false; let _ = self.cfg.save(); self.flare(self.theme.ok); self.notice("power off: agents ask again"); }
                    _ => self.notice(format!("power: {} (/power on or /power off)", if self.cfg.power { "on" } else { "off" })),
                }
            }
            "backup" => {
                // Choosing a drive asks for a passphrase, which needs the plain terminal.
                if arg.starts_with("to ") { return self.notice("set the destination from a terminal: cortex backup to <folder>"); }
                let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "cortex".into());
                self.shell(&format!("'{}' backup {}", exe.replace('\'', "'\\''"), arg.replace([';', '&', '|', '`', '$', '>', '<'], "")));
            }
            "held" | "approve" | "reject" => self.held_command(&name, &arg),
            "review" => {
                if self.running { return self.flash("wait for the current task"); }
                self.start_run("Review the uncommitted changes (git diff) for bugs, risky changes and missing tests. List concrete issues with file and line.".into());
            }
            "copy" => match self.last_exchange.as_ref().map(|(_, a)| a.clone()) {
                Some(text) => match arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
                    Ok(()) => self.flash("copied the last answer"),
                    Err(error) => self.error(format!("clipboard: {error}")),
                },
                None => self.error("nothing to copy yet"),
            },
            "export" => {
                let file = if arg.is_empty() { format!("cortex-{}.md", now()) } else { arg };
                match std::fs::write(self.cwd.join(&file), self.plain_transcript()) {
                    Ok(()) => self.notice(format!("saved {file}")),
                    Err(error) => self.error(error.to_string()),
                }
            }
            "cd" => {
                let target = if arg.starts_with('/') { PathBuf::from(&arg) } else if let Some(rest) = arg.strip_prefix("~/") { std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(rest) } else { self.cwd.join(&arg) };
                match target.canonicalize() {
                    Ok(path) if path.is_dir() => { self.cwd = path; self.notice(format!("working in {}", self.cwd.display())); }
                    _ => self.error(format!("not a folder: {arg}")),
                }
            }
            "login" => self.push(Item::Text("## logging in\ncortex-cli uses your subscriptions, never API keys.\n- Claude Code: run `claude` once and sign in (or `claude login`)\n- Codex: `codex login`\n- Gemini: `gemini` and sign in\n- Local: install Ollama and `ollama pull qwen2.5-coder:7b`\nThen `/models detect`.".into())),
            "night" => match rest.first().copied() {
                Some(state @ ("on" | "off")) => {
                    self.cfg.night.enabled = state == "on";
                    let _ = self.cfg.save();
                    self.notice(if self.cfg.night.enabled { format!("night mode on: from {} until {} it continues unfinished projects on branches, and leaves your usage alone after {}. Keep the computer awake and plugged in.", self.cfg.night.start, self.cfg.night.wake, self.cfg.night.wake) } else { "night mode off".into() });
                }
                Some("ideas") => {
                    let ideas = cortexos::night::mine(&self.record, &self.cfg, now());
                    if ideas.is_empty() { self.notice("nothing unfinished found (needs cortexOS projects with a git folder)"); } else {
                        self.table("tonight's candidates", ideas.into_iter().map(|i| (format!("{} {}", i.score, i.project), i.why.join("; "))).collect());
                    }
                }
                Some("review") => match cortexos::night::review() {
                    Ok(tasks) if !tasks.is_empty() => self.table("last night: /night keep N or /night discard N", tasks.into_iter().map(|(n, t, stat)| (format!("{n} {} {}", if t.ok { "✓" } else { "✗" }, t.project), format!("{} · {stat}", t.status))).collect()),
                    Ok(_) => self.notice("the last night made no changes"),
                    Err(error) => self.error(error),
                },
                Some(verb @ ("keep" | "discard")) => match rest.get(1).and_then(|n| n.parse::<usize>().ok()) {
                    Some(n) => match cortexos::night::decide(n, verb == "keep") { Ok(text) => self.notice(text), Err(error) => self.error(error) },
                    None => self.error("/night keep|discard <number from /night review>"),
                },
                Some("report") => match cortexos::night::latest_report() { Ok(text) => self.push(Item::Text(text)), Err(error) => self.error(error) },
                Some("skip") if rest.len() > 1 => {
                    self.cfg.night.skip.push(rest[1..].join(" "));
                    let _ = self.cfg.save();
                    self.notice(format!("night mode will leave alone anything matching {}", rest[1..].join(" ")));
                }
                _ => self.notice(format!("night mode is {}: {} to {}, up to {} tasks. /night on|off|ideas|report|skip <word>. `cortex-cli night run` starts one now.", if self.cfg.night.enabled { "on" } else { "off" }, self.cfg.night.start, self.cfg.night.wake, self.cfg.night.max_tasks)),
            },
            "update" => {
                let apply = arg != "check";
                self.flash(if apply { "updating…" } else { "checking for updates…" });
                let tx = self.bg_tx.clone();
                std::thread::spawn(move || {
                    let result = if apply { cortexos::update::update(true).map(|o| o.describe()) } else { cortexos::update::update(false).map(|o| o.describe()) };
                    let _ = tx.send(Bg::Update(result));
                });
            }
            "harder" | "easier" => {
                self.cfg.bias += if name == "harder" { 5 } else { -5 };
                let _ = self.cfg.save();
                self.notice(format!("prompts now score {:+} from your corrections", self.cfg.bias));
            }
            other => self.error(format!("unknown command /{other}. /help lists them.")),
        }
    }

    fn help(&mut self) {
        let rows: Vec<(String, String)> = COMMANDS.iter().map(|(n, a, d)| (if a.is_empty() { format!("/{n}") } else { format!("/{n} {a}") }, (*d).to_owned())).collect();
        self.table("commands", rows);
        self.table("shortcuts", [
            ("Enter", "send (queues while agents work)"), ("Shift+Enter · Ctrl+J · \\Enter", "new line"), ("Tab · ↑↓", "complete · pick"),
            ("@path", "attach a file to the task"), ("!command", "run a shell command"), ("#note", "remember something for every agent"),
            ("Shift+Tab", "cycle eco / balanced / max"), ("Ctrl+G", "cycle approval: plan / ask / edits / auto"), ("Ctrl+T", "dashboard: auto / on / off"), ("Ctrl+O", "verbose: every fetch, full outputs"),
            ("Esc", "stop the agents (Esc Esc clears the prompt)"), ("Ctrl+C", "stop, then clear, then quit"), ("PgUp / PgDn", "scroll"),
            ("↑ ↓ at the edge", "history"), ("Ctrl+A E K U W", "line editing"),
        ].iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect());
    }

    fn cmd_model(&mut self, arg: &str) {
        if arg.is_empty() {
            let mut rows: Vec<(String, String)> = vec![("auto".into(), format!("let cortex choose{}", if self.cfg.pinned.is_none() { "  ← now" } else { "" }))];
            rows.extend(self.cfg.models.iter().map(|m| (m.id.clone(), format!("levels {}-{}{}{}{}", m.min_level, m.max_level, if m.enabled { "" } else { "  (disabled)" }, if self.cfg.pinned.as_deref() == Some(&m.id) { "  ← pinned" } else { "" }, self.cfg.codex_reasoning(&m.id)))));
            if let Some(error) = &self.cfg.codex_discovery_error {
                rows.push(("Codex discovery".into(), error.clone()));
            }
            return self.table("models (/model <id> [reasoning])", rows);
        }
        let mut words = arg.split_whitespace();
        let Some(id) = words.next() else { return; };
        let effort = words.next();
        if words.next().is_some() { return self.error("/model <id> [reasoning]"); }
        match self.cfg.select_model(id, effort) {
            Ok(()) => self.notice(format!("model: {arg}")),
            Err(error) => self.error(error),
        }
    }

    fn cmd_models(&mut self, arg: &str) {
        if arg == "detect" {
            let found = Config::detect();
            self.cfg.codex_catalog = found.codex_catalog;
            self.cfg.codex_discovery_error = found.codex_discovery_error;
            let mut added = vec![];
            for model in found.models {
                if !self.cfg.models.iter().any(|m| m.id == model.id) { added.push(model.id.clone()); self.cfg.models.push(model); }
            }
            let _ = self.cfg.save();
            return self.notice(if added.is_empty() { "no new models found".to_owned() } else { format!("added {}", added.join(", ")) });
        }
        let rows = self.cfg.models.iter().map(|m| (format!("{} {}", if m.enabled { "●" } else { "○" }, m.id), format!("{} · levels {}-{} · ${:.2}/${:.2} per Mtok{}{}", m.provider, m.min_level, m.max_level, m.in_per_mtok, m.out_per_mtok, if m.orchestrator { " · orchestrator" } else { "" }, if m.edits { " · edits files" } else { "" }))).collect::<Vec<_>>();
        if rows.is_empty() { self.notice("no models found. /login shows how, then /models detect."); } else { self.table("models", rows); }
    }

    fn cmd_route(&mut self, prompt: &str) {
        if prompt.is_empty() { return self.error("/route <prompt>"); }
        let mut a = assess(prompt, &Signals::default(), self.cfg.bias);
        let routed = cortexos::cortex::router::route(&self.cfg, prompt, &a);
        if !routed.note.is_empty() { a.reasons.insert(0, format!("{}: {}", routed.by, routed.note)); }
        a.level = routed.level;
        let worker = self.cfg.pick_for(a.level, &[], routed.edits).map_or("none".into(), |m| m.id.clone());
        let planner = (a.level >= Level::Heavy).then(|| self.cfg.pick_orchestrator(a.level).map(|m| m.id.clone())).flatten();
        let mut rows = vec![("difficulty".to_owned(), format!("{} / 100 → {}", a.score, a.level.name())), ("planner".to_owned(), planner.unwrap_or_else(|| "none: goes straight to one agent".into())), ("worker".to_owned(), worker), ("mode".to_owned(), self.cfg.mode.clone())];
        rows.extend(a.reasons.into_iter().map(|r| ("why".to_owned(), r)));
        self.table("route", rows);
    }

    fn cmd_usage(&mut self, days: i64) {
        let days = days.clamp(1, 365);
        match self.record.cortex_usage(now() - days * 86_400, 0) {
            Ok(report) => {
                let t = &report["totals"];
                let f = |k: &str| t[k].as_f64().unwrap_or(0.0);
                let mut rows = vec![
                    ("runs · calls".to_owned(), format!("{} · {}", t["runs"], t["calls"])),
                    ("tokens".to_owned(), format!("{} in · {} out", compact(t["tokens_in"].as_u64().unwrap_or(0)), compact(t["tokens_out"].as_u64().unwrap_or(0)))),
                    ("api-equivalent".to_owned(), format!("${:.2}  (strongest-model baseline ${:.2})", f("cost_usd"), f("baseline_usd"))),
                    ("saved by routing".to_owned(), format!("${:.2}", f("saved_usd"))),
                    ("cache hits · failed".to_owned(), format!("{} · {}", t["cache_hits"], t["failed_calls"])),
                ];
                rows.extend(report["by_model"].as_array().into_iter().flatten().map(|m| (m["model"].as_str().unwrap_or("?").to_owned(), format!("{} calls · {} tok · ${:.2}", m["calls"], compact(m["tokens_in"].as_u64().unwrap_or(0) + m["tokens_out"].as_u64().unwrap_or(0)), m["cost_usd"].as_f64().unwrap_or(0.0)))));
                self.table(&format!("usage, last {days} days"), rows);
            }
            Err(error) => self.error(error.to_string()),
        }
    }

    fn cmd_status(&mut self) {
        let git = |args: &[&str]| std::process::Command::new("git").current_dir(&self.cwd).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
        let branch = git(&["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_else(|| "not a git repo".into());
        let dirty = git(&["status", "--short"]).map_or(0, |s| s.lines().count());
        let enabled = self.cfg.models.iter().filter(|m| m.enabled).count();
        let rows = vec![
            ("folder".into(), self.cwd.display().to_string()), ("branch".into(), format!("{branch} · {dirty} changed")),
            ("mode".into(), format!("{} · agents {}", self.cfg.mode, if self.cfg.permission == "plan" { "read-only" } else { "may edit" })),
            ("models".into(), format!("{enabled} enabled{}", self.cfg.pinned.as_ref().map_or(String::new(), |p| format!(" · pinned {p}")))),
            ("today".into(), format!("${:.2} api-equivalent{}", self.day_spent, self.cfg.budget_usd_day.map_or(String::new(), |b| format!(" of ${b:.2}")))),
            ("version".into(), env!("CARGO_PKG_VERSION").into()),
        ];
        self.table("status", rows);
    }

    /// `/doctor`, `/today`, `/setup`: the same report as `cortex doctor|today|setup`. Setup asks
    /// questions, which need a terminal, so here it only reports.
    fn onboarding_command(&mut self, name: &str, rest: &[&str]) {
        let args: Vec<String> = std::iter::once(name.to_owned()).chain(rest.iter().map(|w| w.to_string())).collect();
        match cortexos::onboarding::capture(&self.record, &args) {
            Ok(text) => self.push(Item::Text(text)),
            Err(error) => self.error(error),
        }
        if name == "setup" {
            self.notice("setup asks questions: run `cortex setup` in a terminal to change anything");
        }
    }

    /// `/todo` and `/connect`: the same commands as the terminal. Reading a URL from stdin is
    /// not possible inside the TUI, so `-` is refused here.
    fn user_tool_command(&mut self, name: &str, rest: &[&str]) {
        if rest.contains(&"-") {
            return self.notice("connect add ... - reads the URL from stdin: run it in a terminal");
        }
        let mut args: Vec<String> = std::iter::once(name.to_owned()).chain(rest.iter().map(|w| w.to_string())).collect();
        let result = if name == "todo" {
            if rest.is_empty() {
                args.push("list".into());
            }
            cortexos::toolbox::cli(&self.record, &args)
        } else {
            cortexos::connectors::cli(&self.record, &args[1..])
        };
        match result {
            Ok(text) => self.push(Item::Text(text)),
            Err(error) => self.error(error),
        }
    }

    fn plain_transcript(&self) -> String {
        let mut out = String::from("# cortex-cli conversation\n\n");
        for item in &self.items {
            match item {
                Item::User(t) => out.push_str(&format!("## {t}\n\n")),
                Item::Run(r) => {
                    for a in &r.agents { out.push_str(&format!("- {} on {} (L{}): {} tokens\n", a.id, a.model, a.level, a.tin + a.tout)); }
                    if let Some((_, text)) = &r.result { out.push_str(&format!("\n{text}\n\n")); }
                }
                Item::Text(t) | Item::Notice(t) | Item::Error(t) => out.push_str(&format!("{t}\n\n")),
                Item::Table(title, rows) => { out.push_str(&format!("**{title}**\n")); for (k, v) in rows { out.push_str(&format!("- {k}: {v}\n")); } out.push('\n'); }
                Item::Shell { cmd, out: o, .. } => out.push_str(&format!("```\n$ {cmd}\n{o}\n```\n\n")),
                Item::Welcome => {}
            }
        }
        out
    }

    // ───────────────────────── keys

    fn on_key(&mut self, key: KeyEvent) {
        self.dirty = true;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        if self.agents_view.is_some() && !(ctrl && key.code == KeyCode::Char('c')) {
            return self.agents_key(key);
        }
        if self.popup.is_some() {
            let count = self.popup.as_ref().map_or(0, |p| p.items.len());
            match key.code {
                KeyCode::Up => { self.popup_sel = (self.popup_sel + count - 1) % count; return; }
                KeyCode::Down => { self.popup_sel = (self.popup_sel + 1) % count; return; }
                KeyCode::Char('p') if ctrl => { self.popup_sel = (self.popup_sel + count - 1) % count; return; }
                KeyCode::Char('n') if ctrl => { self.popup_sel = (self.popup_sel + 1) % count; return; }
                KeyCode::Esc => { self.popup = None; return; }
                KeyCode::Tab => { self.accept(); return; }
                KeyCode::Enter if !alt && !shift => {
                    if self.accept() { self.submit(); }
                    return;
                }
                _ => {}
            }
        }
        match key.code {
            KeyCode::Char('c') if ctrl => {
                if self.running { self.cancel(); }
                else if !self.input.is_empty() { self.input.clear(); self.refresh_popup(); }
                else if self.last_ctrl_c.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) { self.quit = true; }
                else { self.last_ctrl_c = Some(Instant::now()); self.flash("press Ctrl+C again to quit"); }
            }
            KeyCode::Char('d') if ctrl => { if self.input.is_empty() { self.quit = true; } else { self.input.delete(); self.refresh_popup(); } }
            KeyCode::Char('l') if ctrl => { self.scroll = 0; }
            KeyCode::Char('o') if ctrl => self.command("verbose"),
            KeyCode::Char('t') if ctrl => { self.dash = match self.dash { Dash::Auto => Dash::On, Dash::On => Dash::Off, Dash::Off => Dash::Auto }; self.flash(match self.dash { Dash::Auto => "dashboard: auto", Dash::On => "dashboard: on", Dash::Off => "dashboard: off" }); }
            KeyCode::Char('a') if ctrl => { self.input.cursor = self.input.line_start(); self.refresh_popup(); }
            KeyCode::Char('e') if ctrl => { self.input.cursor = self.input.line_end(); self.refresh_popup(); }
            KeyCode::Char('g') if ctrl => {
                let next = self.cfg.next_approval();
                self.cfg.set_approval(next);
                let _ = self.cfg.save();
                self.flash(format!("approval: {next} — {}", approval_help(next)));
            }
            KeyCode::Char('k') if ctrl => { self.input.kill_to_end(); self.refresh_popup(); }
            KeyCode::Char('u') if ctrl => { self.input.kill_to_start(); self.refresh_popup(); }
            KeyCode::Char('w') if ctrl => { self.input.kill_word(); self.refresh_popup(); }
            KeyCode::Char('b') if ctrl => { self.input.cursor = self.input.cursor.saturating_sub(1); self.refresh_popup(); }
            KeyCode::Char('f') if ctrl => { self.input.cursor = (self.input.cursor + 1).min(self.input.chars.len()); self.refresh_popup(); }
            KeyCode::Char('p') if ctrl => self.history_move(true),
            KeyCode::Char('n') if ctrl => self.history_move(false),
            KeyCode::Char('j') if ctrl => { self.input.insert('\n'); }
            KeyCode::Esc => {
                if self.running { self.cancel(); }
                else if !self.input.is_empty() {
                    if self.last_esc.is_some_and(|t| t.elapsed() < Duration::from_millis(900)) { self.input.clear(); self.refresh_popup(); } else { self.flash("Esc again to clear the prompt"); }
                    self.last_esc = Some(Instant::now());
                }
            }
            KeyCode::BackTab => {
                self.cfg.mode = match self.cfg.mode.as_str() { "eco" => "balanced", "balanced" => "max", _ => "eco" }.to_owned();
                let _ = self.cfg.save();
                self.flash(format!("mode: {}", self.cfg.mode));
                self.flare(Color::White);
            }
            KeyCode::Enter => {
                if alt || shift { self.input.insert('\n'); }
                else if self.input.chars.last() == Some(&'\\') { self.input.backspace(); self.input.insert('\n'); }
                else { self.submit(); }
            }
            KeyCode::Tab => {}
            KeyCode::Up => { if self.input.on_first_line() { self.history_move(true) } else { self.input.up() } }
            KeyCode::Down => { if self.input.on_last_line() { if self.history_pos.is_some() { self.history_move(false) } } else { self.input.down() } }
            KeyCode::Left => { self.input.cursor = if ctrl || alt { self.input.word_left() } else { self.input.cursor.saturating_sub(1) }; self.refresh_popup(); }
            KeyCode::Right => { self.input.cursor = if ctrl || alt { self.input.word_right() } else { (self.input.cursor + 1).min(self.input.chars.len()) }; self.refresh_popup(); }
            KeyCode::Home => { self.input.cursor = self.input.line_start(); self.refresh_popup(); }
            KeyCode::End => { self.input.cursor = self.input.line_end(); self.refresh_popup(); }
            KeyCode::Backspace => { self.input.backspace(); self.refresh_popup(); }
            KeyCode::Delete => { self.input.delete(); self.refresh_popup(); }
            KeyCode::PageUp => self.scroll = self.scroll.saturating_add(10),
            KeyCode::PageDown => self.scroll = self.scroll.saturating_sub(10),
            KeyCode::Char('?') if self.input.is_empty() => self.help(),
            KeyCode::Char(c) if !ctrl => { self.history_pos = None; self.input.insert(c); self.refresh_popup(); }
            _ => {}
        }
    }

    // ───────────────────────── drawing

    fn run_lines(&self, run: &Run, w: usize, out: &mut Vec<Line<'static>>) {
        let th = &self.theme;
        let dim = Style::default().fg(th.dim);
        let text = Style::default().fg(th.text);
        if let Some((score, level, why)) = &run.assessed {
            out.push(Line::from(vec![
                Span::styled("◆ ", Style::default().fg(th.accent)),
                Span::styled(format!("difficulty {score} → {}", level.name()), Style::default().fg(th.level(level.number())).add_modifier(Modifier::BOLD)),
                Span::styled(format!("  {}", truncate(why, w.saturating_sub(30))), dim),
            ]));
        }
        if let Some(memory) = &run.memory {
            out.push(Line::from(vec![Span::styled("  ⎿ ", dim), Span::styled("memory  ", Style::default().fg(th.ok)), Span::styled(truncate(memory, w.saturating_sub(14)), dim)]));
        }
        if run.plan.len() > 1 {
            out.push(Line::from(Span::styled(format!("  plan: {} subtasks", run.plan.len()), dim)));
            for (id, task, level) in &run.plan {
                out.push(Line::from(vec![Span::styled(format!("   ▸ {id} "), Style::default().fg(th.level(*level))), Span::styled(truncate(task, w.saturating_sub(12)), dim)]));
            }
        }
        for note in &run.notes {
            out.push(Line::from(Span::styled(format!("  ! {note}"), Style::default().fg(th.warn))));
        }
        for a in &run.agents {
            let (icon, color) = match a.state {
                AgentState::Running => (SPINNER[self.frame % SPINNER.len()], th.accent),
                AgentState::Done => ("✓", th.ok),
                AgentState::Failed => ("✗", th.bad),
            };
            let elapsed = a.ended.unwrap_or_else(Instant::now).duration_since(a.started).as_secs_f32();
            let dots = format!("{}{}", "▰".repeat(a.level as usize), "▱".repeat(4usize.saturating_sub(a.level as usize)));
            out.push(Line::from(vec![
                Span::styled(format!("  {icon} "), Style::default().fg(color)),
                Span::styled(format!("{:<8}", truncate(&a.id, 8)), text.add_modifier(Modifier::BOLD)),
                Span::styled(format!("{:<14}", truncate(&a.model, 14)), Style::default().fg(self.model_color(&a.model))),
                Span::styled(format!("{dots} "), Style::default().fg(th.level(a.level))),
                Span::styled(if a.cached { "cached".to_owned() } else { format!("{} tok", compact(a.tin + a.tout)) }, text),
                Span::styled(format!("  {elapsed:.1}s"), dim),
            ]));
            let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
            for (kind, _) in a.acts.iter().filter(|(k, _)| !matches!(k.as_str(), "think" | "usage")) { *counts.entry(kind.as_str()).or_default() += 1; }
            let shown: Vec<&(String, String)> = if self.verbose || a.state == AgentState::Running { a.acts.iter().filter(|(k, _)| k != "think").collect() } else { vec![] };
            let skip = if self.verbose { 0 } else { shown.len().saturating_sub(3) };
            for (kind, detail) in shown.into_iter().skip(skip) {
                out.push(Line::from(vec![Span::styled("      ⎿ ", dim), Span::styled(format!("{kind:<7}"), Style::default().fg(th.kind(kind))), Span::styled(truncate(detail, w.saturating_sub(18)), text)]));
            }
            if a.state != AgentState::Running && !self.verbose && !counts.is_empty() {
                let summary = counts.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join(" · ");
                out.push(Line::from(vec![Span::styled("      ⎿ ", dim), Span::styled(summary, dim)]));
            }
            if self.verbose && a.state != AgentState::Running && !a.text.is_empty() {
                for line in a.text.lines().take(14) { out.push(Line::from(Span::styled(format!("      │ {}", truncate(line, w.saturating_sub(10))), dim))); }
            }
        }
        if let Some((ok, result)) = &run.result {
            out.push(Line::default());
            if *ok { out.extend(markdown(result, th, w, "  ")); } else { out.extend(markdown(result, &Theme { text: th.bad, ..*th }, w, "  ")); }
        }
        if let Some(footer) = &run.footer {
            out.push(Line::from(Span::styled(format!("  {footer}"), dim)));
        }
    }

    fn transcript(&self, width: usize) -> Vec<Line<'static>> {
        let th = &self.theme;
        let dim = Style::default().fg(th.dim);
        let w = width.saturating_sub(2).max(20);
        let mut out: Vec<Line<'static>> = Vec::new();
        for item in &self.items {
            match item {
                Item::Welcome => {
                    let t = self.seconds();
                    let animate = self.animated() && t < 3.0;
                    let shown = |k: f32| !animate || t >= k;
                    out.push(Line::raw(""));
                    if !self.animated() { out.push(Line::from(Span::styled("cortex", Style::default().add_modifier(Modifier::BOLD)))); }
                    else if w >= fx::LOGO_WIDTH + 1 { out.extend(fx::logo(t, th.brand[0], th.text, animate, false)); }
                    else if w >= fx::SMALL_WIDTH + 1 { out.extend(fx::logo(t, th.brand[0], th.text, animate, true)); }
                    else { out.push(Line::from(fx::wordmark(t, &th.brand, animate))); }
                    out.push(Line::from(Span::styled("many models, one memory, the least usage", dim)));
                    out.push(Line::raw(""));
                    let row = |k: &str, v: Vec<Span<'static>>| { let mut spans = vec![Span::styled(format!("{k:<8}"), dim)]; spans.extend(v); Line::from(spans) };
                    if shown(0.7) {
                        let mut models: Vec<Span<'static>> = Vec::new();
                        for m in self.cfg.models.iter().filter(|m| m.enabled) {
                            models.push(Span::styled(m.id.clone(), Style::default().fg(self.model_color(&m.id))));
                            models.push(Span::styled(format!(" L{}-{}  ", m.min_level, m.max_level), dim));
                        }
                        if models.is_empty() { models.push(Span::styled("none found: /login, then /models detect", Style::default().fg(th.warn))); }
                        out.push(row("models", models));
                    }
                    if shown(0.85) {
                        let mut place = vec![Span::styled(truncate(&self.cwd.display().to_string().replacen(&std::env::var("HOME").unwrap_or_default(), "~", 1), 48), Style::default().fg(th.text))];
                        if !self.branch.is_empty() { place.push(Span::styled(format!("  {}", self.branch), Style::default().fg(th.text))); }
                        out.push(row("folder", place));
                    }
                    if shown(1.0) {
                        let power = if self.cfg.power { "power on" } else { "power off" };
                        out.push(row("mode", vec![Span::styled(format!("{}  {}  ", self.cfg.mode, self.cfg.approval), Style::default().fg(th.text)), Span::styled(power, Style::default().fg(if self.cfg.power { th.warn } else { th.dim }))]));
                    }
                    if shown(1.15) {
                        out.push(row("today", vec![Span::styled(format!("${:.2}", self.day_spent), Style::default().fg(th.text)), Span::styled(self.cfg.budget_usd_day.map_or(String::new(), |b| format!(" of ${b:.2}")), dim), Span::styled(format!("   week {} tok", compact(self.week.iter().sum())), dim)]));
                    }
                    if shown(1.3) { out.push(row("keys", vec![Span::styled("/ commands   @ file   ! shell   # remember   ? help", dim)])); }
                    out.push(Line::raw(""));
                }
                Item::User(text) => {
                    for (i, line) in text.lines().enumerate() {
                        out.extend(wrap_spans(&[Span::styled(line.to_owned(), Style::default().fg(th.text).add_modifier(Modifier::BOLD))], w, if i == 0 { "› " } else { "  " }, "  ", Style::default().fg(th.accent)));
                    }
                }
                Item::Notice(text) => out.extend(wrap_spans(&[Span::styled(text.clone(), dim)], w, "  ", "  ", dim)),
                Item::Error(text) => out.extend(wrap_spans(&[Span::styled(text.clone(), Style::default().fg(th.bad))], w, "✗ ", "  ", Style::default().fg(th.bad))),
                Item::Text(text) => out.extend(markdown(text, th, w, "  ")),
                Item::Table(title, rows) => {
                    out.push(Line::from(Span::styled(format!("  {}", label(title)), Style::default().fg(th.accent).add_modifier(Modifier::BOLD))));
                    let key_w = rows.iter().map(|(k, _)| uw(k)).max().unwrap_or(0).min(34);
                    for (k, v) in rows {
                        let pad = " ".repeat(key_w.saturating_sub(uw(k)));
                        out.extend(wrap_spans(&[Span::styled(v.clone(), dim)], w, &format!("  {k}{pad}  "), &format!("  {}  ", " ".repeat(key_w)), Style::default().fg(th.text)));
                    }
                }
                Item::Shell { cmd, out: output, running } => {
                    out.push(Line::from(vec![Span::styled("! ", Style::default().fg(th.ok)), Span::styled(cmd.clone(), Style::default().fg(th.text))]));
                    if *running { out.push(Line::from(Span::styled("  running…", dim))); }
                    for line in output.lines().take(60) { out.push(Line::from(Span::styled(format!("  {}", truncate(line, w.saturating_sub(2))), dim))); }
                    if output.lines().count() > 60 { out.push(Line::from(Span::styled(format!("  … {} more lines", output.lines().count() - 60), dim))); }
                }
                Item::Run(run) => self.run_lines(run, w, &mut out),
            }
            out.push(Line::default());
        }
        out
    }

    fn draw(&self, frame: &mut Frame) {
        let th = &self.theme;
        let area = frame.area();
        if th.name != "mono" { frame.render_widget(Block::default().style(Style::default().bg(th.bg)), area); }
        let dim = Style::default().fg(th.dim);
        let (rows, cursor_row, cursor_col) = self.input.layout((area.width as usize).saturating_sub(6));
        let shown = rows.len().clamp(1, 6);
        let layout = Layout::default().direction(Direction::Vertical).constraints([Constraint::Min(3), Constraint::Length(shown as u16 + 2), Constraint::Length(1)]).split(area);
        let wide = area.width >= 100;
        let show_dash = wide && match self.dash { Dash::On => true, Dash::Auto => self.running, Dash::Off => false };
        let (body, side) = if show_dash {
            let parts = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Min(50), Constraint::Length(46)]).split(layout[0]);
            (parts[0], Some(parts[1]))
        } else { (layout[0], None) };

        // transcript
        let lines = self.transcript(body.width as usize);
        let height = body.height as usize;
        let max_scroll = lines.len().saturating_sub(height);
        let scroll = self.scroll.min(max_scroll);
        let start = lines.len().saturating_sub(height + scroll);
        let visible: Vec<Line> = lines.into_iter().skip(start).take(height).collect();
        frame.render_widget(Paragraph::new(visible), body);
        if scroll > 0 {
            let tag = format!(" ↓ {scroll} lines below · PgDn ");
            let rect = Rect { x: body.x + body.width.saturating_sub(tag.chars().count() as u16 + 1), y: body.y + body.height.saturating_sub(1), width: tag.chars().count() as u16, height: 1 };
            frame.render_widget(Paragraph::new(Span::styled(tag, Style::default().fg(th.accent).bg(th.sel))), rect);
        }
        if let Some(side) = side {
            let block = Block::default().borders(Borders::LEFT).border_style(dim);
            let inner = block.inner(side);
            frame.render_widget(block, side);
            frame.render_widget(Paragraph::new(self.dashboard_lines(inner.width as usize)), inner);
        }

        // prompt
        let t = self.seconds();
        let border = if self.running && self.animated() { fx::lerp(th.dim, th.text, fx::breathe(t, 0.5)) } else if self.running { th.dim } else if !self.input.is_empty() { th.text } else { th.dim };
        let took = self.run_started.map_or(String::new(), |at| format!(" {}", fx::elapsed(at.elapsed().as_secs())));
        let title: Vec<Span> = if self.running { let mut v = vec![Span::raw(" ")]; v.extend(if self.animated() { fx::shimmer(&format!("working{took}"), t, th.dim, th.text) } else { vec![Span::styled(format!("working{took}"), dim)] }); v.push(Span::styled("  esc stops, type to queue ", dim)); v } else { vec![] };
        let block = Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(Style::default().fg(border)).title(Line::from(title));
        let top = cursor_row.saturating_sub(shown - 1);
        let mut prompt_lines: Vec<Line> = Vec::new();
        for (i, row) in rows.iter().enumerate().skip(top).take(shown) {
            prompt_lines.push(Line::from(vec![Span::styled(if i == 0 { "› " } else { "  " }, Style::default().fg(th.text).add_modifier(Modifier::BOLD)), Span::styled(row.clone(), Style::default().fg(th.text))]));
        }
        if self.input.is_empty() {
            prompt_lines = vec![Line::from(vec![Span::styled("› ", Style::default().fg(th.text).add_modifier(Modifier::BOLD)), Span::styled(if self.running { "queue another task…" } else { "ask anything · / commands · @file · !shell" }, dim)])];
        }
        frame.render_widget(Paragraph::new(prompt_lines).block(block), layout[1]);
        // The cursor is drawn as a reversed cell. The terminal's own cursor stays hidden: moving it
        // through every changed cell on each animated frame made it flash.
        if self.agents_view.is_none()
            && let Some(cell) = frame.buffer_mut().cell_mut((layout[1].x + 3 + cursor_col as u16, layout[1].y + 1 + (cursor_row - top) as u16))
        {
            cell.modifier.insert(Modifier::REVERSED);
        }

        // popup
        if let Some(popup) = &self.popup {
            let visible_count = popup.items.len().min(8);
            let height = visible_count as u16 + 2;
            let width = area.width.saturating_sub(2).min(78);
            let y = layout[1].y.saturating_sub(height);
            let rect = Rect { x: area.x + 1, y, width, height };
            let first = self.popup_sel.saturating_sub(visible_count.saturating_sub(1)).min(popup.items.len().saturating_sub(visible_count));
            let label_w = popup.items.iter().map(|e| uw(&e.label)).max().unwrap_or(8).min(24) + 2;
            let rows: Vec<Line> = popup.items.iter().enumerate().skip(first).take(visible_count).map(|(i, e)| {
                let selected = i == self.popup_sel;
                let style = if selected { Style::default().bg(th.sel) } else { Style::default().bg(th.overlay) };
                Line::from(vec![
                    Span::styled(format!(" {:<w$}", truncate(&e.label, label_w - 1), w = label_w - 1), style.fg(if selected { th.accent } else { th.text }).add_modifier(if selected { Modifier::BOLD } else { Modifier::empty() })),
                    Span::styled(truncate(&e.desc, (width as usize).saturating_sub(label_w + 4)), style.fg(th.dim)),
                ])
            }).collect();
            frame.render_widget(Clear, rect);
            frame.render_widget(Paragraph::new(rows).block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(dim).style(Style::default().bg(th.overlay))), rect);
        }

        self.draw_agents(frame, layout[0]);

        // status line: words, not widgets. Colour carries the state.
        let mode_color = match self.cfg.mode.as_str() { "eco" => th.ok, "max" => th.warn, _ => th.text };
        let runs: Vec<&Run> = self.items.iter().filter_map(|i| if let Item::Run(r) = i { Some(&**r) } else { None }).collect();
        let live: u64 = runs.iter().map(|r| r.totals.map_or_else(|| r.agents.iter().map(|a| a.tin + a.tout).sum(), |t| t.2)).sum();
        let saved: f64 = 0.0 + runs.iter().map(|r| r.totals.map_or_else(|| r.agents.iter().map(|a| (a.baseline - a.cost).max(0.0)).sum(), |t| (t.1 - t.0).max(0.0))).sum::<f64>();
        let flash = |base: Color| match self.pulse { Some((at, c)) if at.elapsed() < Duration::from_millis(700) => fx::lerp(c, base, at.elapsed().as_secs_f32() / 0.7), _ => base };
        let sep = || Span::styled("  ", dim);
        let mut left = vec![Span::raw(" "), Span::styled(self.cfg.mode.clone(), Style::default().fg(flash(mode_color)).add_modifier(Modifier::BOLD))];
        let approval_color = match self.cfg.approval.as_str() { "plan" => th.warn, "ask" => th.brand[2], "auto" => th.ok, _ => th.dim };
        left.push(sep());
        left.push(Span::styled(self.cfg.approval.clone(), Style::default().fg(approval_color)));
        if self.cfg.power { left.push(sep()); left.push(Span::styled("power", Style::default().fg(th.warn))); }
        if let Some(pinned) = &self.cfg.pinned { left.push(sep()); left.push(Span::styled(format!("pinned {pinned}"), Style::default().fg(th.warn))); }
        if !self.held_files.is_empty() { left.push(sep()); left.push(Span::styled(format!("{} held", self.held_files.len()), Style::default().fg(th.warn))); }
        left.push(sep());
        left.push(Span::styled(self.cwd.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()), dim));
        if !self.branch.is_empty() { left.push(Span::styled(format!(" {}", self.branch), Style::default().fg(th.text))); }
        left.push(sep());
        left.push(Span::styled(format!("{} tok", compact(live)), Style::default().fg(th.text)));
        left.push(sep());
        left.push(Span::styled(format!("saved ${saved:.2}"), Style::default().fg(th.ok)));
        if !self.queue.is_empty() { left.push(sep()); left.push(Span::styled(format!("{} queued", self.queue.len()), Style::default().fg(th.warn))); }
        let right = if let Some((text, at)) = &self.notice.as_ref().filter(|(_, at)| at.elapsed() < Duration::from_secs(3)) { let _ = at; text.clone() } else if let Some(note) = &self.update_note { note.clone() } else if self.input.is_empty() && !self.running { "? help".to_owned() } else { String::new() };
        let used: usize = left.iter().map(|s| uw(&s.content)).sum();
        // The hint goes first when the line is full.
        let right = if used + uw(&right) + 2 > area.width as usize { String::new() } else { right };
        let pad = (area.width as usize).saturating_sub(used + uw(&right) + 1);
        left.push(Span::raw(" ".repeat(pad)));
        left.push(Span::styled(right, if self.notice.as_ref().is_some_and(|(_, at)| at.elapsed() < Duration::from_secs(3)) { Style::default().fg(th.accent) } else { dim }));
        frame.render_widget(Paragraph::new(Line::from(left)), layout[2]);
    }
}

pub fn run(config: Config) -> Result<(), Box<dyn Error>> {
    let record = Arc::new(crate::open_record()?);
    let history_path = Config::path().ok().and_then(|p| p.parent().map(|d| d.join("cortex-cli-history")));
    let history: Vec<String> = history_path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| t.lines().filter_map(|l| serde_json::from_str::<String>(l).ok()).rev().take(500).collect::<Vec<_>>().into_iter().rev().collect()).unwrap_or_default();
    let (bg_tx, bg_rx) = channel();
    let mut app = App {
        cfg: config, cwd: std::env::current_dir()?, record, theme: Theme::dark(), items: vec![Item::Welcome], input: Input::default(), popup: None, popup_sel: 0,
        history, history_pos: None, history_draft: String::new(), history_path, scroll: 0, running: false, rx: None, bg_tx, bg_rx, queue: VecDeque::new(),
        verbose: false, dash: Dash::Auto, session_context: true, last_exchange: None, attached: vec![], skills: vec![], runs: vec![], held_files: vec![], popup_token: String::new(), agents_view: None, feed: VecDeque::new(),
        week: vec![], day_spent: 0.0, frame: 0, branch: String::new(), born: Instant::now(), anim_until: Instant::now() + Duration::from_millis(2600), pulse: None, run_started: None, dirty: true, quit: false, last_ctrl_c: None, last_esc: None, notice: None, update_note: None, setup: None,
    };
    app.branch = cortexos::cortex::gate::git(&app.cwd, &["rev-parse", "--abbrev-ref", "HEAD"]).trim().to_owned();
    if !app.cfg.setup_done {
        app.start_setup();
    }
    app.refresh_stats();
    app.refresh_skills();
    // Check for a newer release in the background, at most once a day.
    if app.cfg.auto_update != "off" {
        let (tx, mode) = (app.bg_tx.clone(), app.cfg.auto_update.clone());
        std::thread::spawn(move || {
            if let Some(result) = cortexos::update::auto(&mode) {
                let _ = tx.send(Bg::Update(result.map(|o| o.describe())));
            }
        });
    }
    {
        let config = app.cfg.clone();
        std::thread::spawn(move || cortexos::cortex::router::warm(&config));
    }
    let mut terminal = ratatui::init();
    let _ = ratatui::crossterm::execute!(std::io::stdout(), EnableBracketedPaste);
    let enhanced = ratatui::crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false);
    if enhanced {
        let _ = ratatui::crossterm::execute!(std::io::stdout(), PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES));
    }
    let outcome = event_loop(&mut terminal, &mut app);
    if enhanced {
        let _ = ratatui::crossterm::execute!(std::io::stdout(), PopKeyboardEnhancementFlags);
    }
    let _ = ratatui::crossterm::execute!(std::io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    outcome
}

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App) -> Result<(), Box<dyn Error>> {
    while !app.quit {
        if app.dirty {
            terminal.draw(|frame| app.draw(frame))?;
            app.dirty = false;
        }
        // Wake for a spinner tick only while agents run; otherwise sleep until something arrives.
        let wait = if app.animating() { Duration::from_millis(70) } else { Duration::from_millis(500) };
        if event::poll(wait)? {
            match event::read()? {
                Key::Key(key) if key.kind != KeyEventKind::Release => app.on_key(key),
                Key::Paste(text) => { app.input.insert_str(&text); app.refresh_popup(); app.dirty = true; }
                Key::Resize(..) => app.dirty = true,
                _ => {}
            }
        }
        if app.agents_view.as_mut().is_some_and(|v| v.refresh()) {
            app.dirty = true;
        }
        if app.animating() {
            app.frame = app.frame.wrapping_add(1);
            app.dirty = true;
        }
        let events: Vec<Event> = app.rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for event in events { app.apply(event); }
        while let Ok(message) = app.bg_rx.try_recv() {
            app.dirty = true;
            match message {
                Bg::Shell(index, out) => if let Some(Item::Shell { out: slot, running, .. }) = app.items.get_mut(index) { *slot = out; *running = false; },
                Bg::Update(Ok(text)) => { app.update_note = Some(text.clone()); app.notice(text); }
                Bg::Update(Err(error)) => app.error(format!("update: {error}")),
            }
        }
        if app.notice.as_ref().is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(3)) { app.notice = None; app.dirty = true; }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_editor_moves_and_wraps() {
        let mut input = Input::default();
        input.insert_str("hello world\nsecond");
        assert_eq!(input.cursor, 18);
        input.up();
        assert_eq!(input.cursor, 6, "column kept on the shorter line above");
        input.down();
        assert_eq!(input.cursor, 18);
        input.kill_word();
        assert_eq!(input.text(), "hello world\n");
        input.backspace();
        input.kill_to_start();
        assert_eq!(input.text(), "");
        input.insert_str("abcdefghij");
        let (rows, row, col) = input.layout(4);
        assert_eq!(rows, vec!["abcd", "efgh", "ij"]);
        assert_eq!((row, col), (2, 2));
        input.cursor = 4;
        assert_eq!(input.layout(4).1, 1, "a boundary belongs to the next row");
    }
}

fn approval_help(mode: &str) -> &'static str {
    match mode {
        "plan" => "read-only: agents look but never edit",
        "ask" => "changes wait in a branch; you approve the diff (/held, /approve, /reject)",
        "auto" => "edits are applied and committed when tests pass (undo: git revert HEAD)",
        _ => "agents edit your files; you see the diff afterwards",
    }
}
