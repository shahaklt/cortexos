//! The TUI. It redraws only when something changed (a key, an agent event, or a spinner tick
//! while agents run) and sleeps in `poll` otherwise, so an idle cortex-cli costs no CPU.

use cortexos::Record;
use cortexos::cortex::difficulty::{Signals, assess};
use cortexos::cortex::models::Config;
use cortexos::cortex::orchestrate::{self, Event};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event as Key, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph, Wrap};
use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const ACCENT: Color = Color::Rgb(138, 180, 248);
const OK: Color = Color::Rgb(134, 214, 157);
const WARN: Color = Color::Rgb(240, 198, 116);
const BAD: Color = Color::Rgb(240, 128, 128);
const DIM: Color = Color::Rgb(112, 120, 134);
const TEXT: Color = Color::Rgb(214, 219, 228);
const SPINNER: [&str; 8] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧"];

#[derive(PartialEq, Clone, Copy)]
enum State {
    Running,
    Done,
    Failed,
}

struct Agent {
    id: String,
    role: String,
    model: String,
    level: u8,
    task: String,
    state: State,
    text: String,
    tokens: u64,
    cost: f64,
    cached: bool,
    started: Instant,
    millis: u64,
}

struct App {
    config: Config,
    cwd: PathBuf,
    input: String,
    cursor: usize,
    agents: Vec<Agent>,
    /// 0 is the summary row; agents follow.
    selected: usize,
    scroll: u16,
    summary: Vec<Line<'static>>,
    running: bool,
    rx: Option<Receiver<Event>>,
    spent: f64,
    baseline: f64,
    tokens: u64,
    frame: usize,
    dirty: bool,
    quit: bool,
}

fn level_color(level: u8) -> Color {
    match level { 1 => OK, 2 => ACCENT, 3 => WARN, _ => BAD }
}

fn dim(text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), Style::default().fg(DIM))
}

impl App {
    fn note(&mut self, line: Line<'static>) {
        self.summary.push(line);
        self.dirty = true;
    }

    fn submit(&mut self, record: &Arc<Record>) {
        let text = std::mem::take(&mut self.input);
        self.cursor = 0;
        let text = text.trim().to_owned();
        if text.is_empty() || self.running {
            return;
        }
        if let Some(command) = text.strip_prefix('/') {
            return self.command(command);
        }
        self.agents.clear();
        self.selected = 0;
        self.summary.clear();
        self.note(Line::from(vec![Span::styled("› ", Style::default().fg(ACCENT)), Span::raw(text.clone())]));
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.running = true;
        let (record, config, cwd) = (Arc::clone(record), self.config.clone(), self.cwd.clone());
        std::thread::spawn(move || {
            if let Err(error) = orchestrate::run(&record, &config, &text, &cwd, &tx) {
                let _ = tx.send(Event::Note(format!("✗ {error}")));
                let _ = tx.send(Event::Finished { run: 0, ok: false, text: String::new(), cost: 0.0, baseline: 0.0, tokens: 0 });
            }
        });
    }

    fn command(&mut self, command: &str) {
        let mut words = command.split_whitespace();
        let rest: Vec<&str> = words.clone().skip(1).collect();
        match words.next().unwrap_or_default() {
            "quit" | "q" => self.quit = true,
            "clear" => {
                self.summary.clear();
                self.agents.clear();
            }
            "mode" => match rest.first().copied() {
                Some(mode @ ("eco" | "balanced" | "max")) => {
                    self.config.mode = mode.into();
                    let saved = self.config.save();
                    self.note(Line::from(format!("mode: {mode}{}", saved.err().map(|e| format!(" (not saved: {e})")).unwrap_or_default())));
                }
                _ => self.note(Line::from("/mode eco | balanced | max")),
            },
            "models" => {
                let rows: Vec<Line<'static>> = self.config.models.iter().map(|m| {
                    Line::from(vec![
                        Span::styled(if m.enabled { "● " } else { "○ " }, Style::default().fg(if m.enabled { OK } else { DIM })),
                        Span::raw(format!("{:<16}", m.id)),
                        dim(format!("levels {}-{}  ${:.2}/${:.2}", m.min_level, m.max_level, m.in_per_mtok, m.out_per_mtok)),
                    ])
                }).collect();
                if rows.is_empty() {
                    self.note(Line::from("No models found. Log in to claude, codex or gemini, or start Ollama."));
                }
                for row in rows { self.note(row); }
            }
            "why" => {
                let prompt = rest.join(" ");
                let a = assess(&prompt, &Signals::default(), self.config.bias);
                let worker = self.config.pick(a.level, &[]).map_or("none".into(), |m| m.id.clone());
                self.note(Line::from(vec![Span::styled(format!("difficulty {} → {}", a.score, a.level.name()), Style::default().fg(level_color(a.level.number()))), dim(format!("  worker {worker}"))]));
                for reason in a.reasons { self.note(Line::from(dim(format!("  {reason}")))); }
            }
            "harder" | "easier" => {
                self.config.bias += if command.starts_with("harder") { 5 } else { -5 };
                let _ = self.config.save();
                self.note(Line::from(format!("prompts now score {:+} from your corrections", self.config.bias)));
            }
            _ => self.note(Line::from(dim("/mode  /models  /why <prompt>  /harder  /easier  /clear  /quit"))),
        }
    }

    fn apply(&mut self, event: Event) {
        self.dirty = true;
        match event {
            Event::RunStarted { level, score, reasons, mode, .. } => {
                self.note(Line::from(vec![
                    Span::styled(format!("difficulty {score} → {}", level.name()), Style::default().fg(level_color(level.number())).add_modifier(Modifier::BOLD)),
                    dim(format!("  {mode}  {}", reasons.join("  "))),
                ]));
            }
            Event::Planned { subtasks } => {
                if subtasks.len() > 1 {
                    self.note(Line::from(dim(format!("plan: {} subtasks", subtasks.len()))));
                }
                for (id, task, level) in subtasks {
                    self.note(Line::from(vec![Span::styled(format!("  ▸ {id} "), Style::default().fg(level_color(level))), dim(task)]));
                }
            }
            Event::AgentStarted { agent, role, model, level, task } => {
                self.agents.push(Agent { id: agent, role, model, level, task, state: State::Running, text: String::new(), tokens: 0, cost: 0.0, cached: false, started: Instant::now(), millis: 0 });
            }
            Event::AgentDone { agent, ok, text, tokens_in, tokens_out, cost, millis, cached } => {
                // The last running agent of that name: a retry starts a second one.
                if let Some(a) = self.agents.iter_mut().rev().find(|a| a.id == agent && a.state == State::Running) {
                    a.state = if ok { State::Done } else { State::Failed };
                    a.text = text;
                    a.tokens = tokens_in + tokens_out;
                    a.cost = cost;
                    a.cached = cached;
                    a.millis = millis;
                }
            }
            Event::Note(note) => self.note(Line::from(Span::styled(format!("  ! {note}"), Style::default().fg(WARN)))),
            Event::Finished { ok, text, cost, baseline, tokens, .. } => {
                self.running = false;
                self.rx = None;
                self.spent += cost;
                self.baseline += baseline;
                self.tokens += tokens;
                if !text.is_empty() {
                    self.note(Line::from(""));
                    for line in text.lines() { self.note(Line::from(Span::styled(line.to_owned(), Style::default().fg(if ok { TEXT } else { BAD })))); }
                }
                self.note(Line::from(dim(format!("{tokens} tokens · API-equivalent ${cost:.3} · saved ${:.3}", (baseline - cost).max(0.0)))));
            }
        }
    }

    fn key(&mut self, code: KeyCode, modifiers: KeyModifiers, record: &Arc<Record>) {
        self.dirty = true;
        match code {
            KeyCode::Char('c') if modifiers.contains(KeyModifiers::CONTROL) => self.quit = true,
            KeyCode::Char('d') if modifiers.contains(KeyModifiers::CONTROL) && self.input.is_empty() => self.quit = true,
            KeyCode::Char('u') if modifiers.contains(KeyModifiers::CONTROL) => { self.input.clear(); self.cursor = 0; }
            KeyCode::Enter => self.submit(record),
            KeyCode::Tab | KeyCode::Down if self.input.is_empty() || code == KeyCode::Tab => {
                self.selected = (self.selected + 1) % (self.agents.len() + 1);
                self.scroll = 0;
            }
            KeyCode::BackTab | KeyCode::Up if self.input.is_empty() || code == KeyCode::BackTab => {
                self.selected = (self.selected + self.agents.len()) % (self.agents.len() + 1);
                self.scroll = 0;
            }
            KeyCode::PageDown => self.scroll = self.scroll.saturating_add(8),
            KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(8),
            KeyCode::Backspace if self.cursor > 0 => {
                let at = self.input.char_indices().nth(self.cursor - 1).map_or(0, |(i, _)| i);
                self.input.remove(at);
                self.cursor -= 1;
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.input.chars().count()),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.input.chars().count(),
            KeyCode::Char(c) if !modifiers.contains(KeyModifiers::CONTROL) => {
                let at = self.input.char_indices().nth(self.cursor).map_or(self.input.len(), |(i, _)| i);
                self.input.insert(at, c);
                self.cursor += 1;
            }
            _ => {}
        }
    }

    fn draw(&self, frame: &mut ratatui::Frame) {
        let area = frame.area();
        let rows = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(1), Constraint::Min(5), Constraint::Length(3), Constraint::Length(1)]).split(area);
        // Header
        let orchestrator = self.config.models.iter().filter(|m| m.enabled && m.orchestrator).map(|m| m.id.as_str()).collect::<Vec<_>>().join("/");
        let saved = (self.baseline - self.spent).max(0.0);
        let header = Line::from(vec![
            Span::styled(" ◆ cortex ", Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)),
            dim(format!("  {}  ", self.cwd.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()))),
            Span::styled(self.config.mode.clone(), Style::default().fg(WARN)),
            dim(format!("  orchestrators {}  ", if orchestrator.is_empty() { "none".into() } else { orchestrator })),
            Span::styled(format!("{} tok", compact(self.tokens)), Style::default().fg(TEXT)),
            dim("  saved "),
            Span::styled(format!("${saved:.2}"), Style::default().fg(OK)),
            dim(self.config.budget_usd_day.map_or(String::new(), |b| format!("  budget ${:.2}/${b:.2}", self.spent))),
        ]);
        frame.render_widget(Paragraph::new(header), rows[0]);
        // Body
        let body = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Length(38.min(area.width / 3)), Constraint::Min(20)]).split(rows[1]);
        self.draw_agents(frame, body[0]);
        self.draw_output(frame, body[1]);
        // Input
        let block = Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(Style::default().fg(if self.running { DIM } else { ACCENT }))
            .title(Span::styled(if self.running { " working… " } else { " ask " }, Style::default().fg(DIM)));
        frame.render_widget(Paragraph::new(Line::from(vec![Span::styled("› ", Style::default().fg(ACCENT)), Span::raw(self.input.clone())])).block(block), rows[2]);
        if !self.running {
            frame.set_cursor_position((rows[2].x + 3 + self.cursor as u16, rows[2].y + 1));
        }
        // Footer
        frame.render_widget(Paragraph::new(dim(" enter run · tab agent · pgup/pgdn scroll · /mode /models /why /harder /easier · ctrl+c quit")), rows[3]);
    }

    fn draw_agents(&self, frame: &mut ratatui::Frame, area: Rect) {
        let spinner = SPINNER[self.frame % SPINNER.len()];
        let mut items = vec![ListItem::new(Line::from(vec![Span::styled("◆ ", Style::default().fg(ACCENT)), Span::raw("summary")]))];
        for a in &self.agents {
            let (icon, color) = match a.state {
                State::Running => (spinner, ACCENT),
                State::Done => ("✓", OK),
                State::Failed => ("✗", BAD),
            };
            let usage = match a.state {
                State::Running => format!("{}s", a.started.elapsed().as_secs()),
                _ if a.cached => "cached".into(),
                _ => format!("{} tok", compact(a.tokens)),
            };
            items.push(ListItem::new(vec![
                Line::from(vec![
                    Span::styled(format!("{icon} "), Style::default().fg(color)),
                    Span::styled(format!("{:<8}", truncate(&a.id, 8)), Style::default().fg(TEXT)),
                    Span::styled(format!(" L{} ", a.level), Style::default().fg(level_color(a.level))),
                    dim(truncate(&a.model, 14)),
                ]),
                Line::from(dim(format!("    {} · {}", a.role, usage))),
            ]));
        }
        let mut state = ListState::default().with_selected(Some(self.selected));
        let list = List::new(items)
            .block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(Style::default().fg(DIM)).title(Span::styled(" agents ", Style::default().fg(DIM))))
            .highlight_style(Style::default().bg(Color::Rgb(34, 40, 52)));
        frame.render_stateful_widget(list, area, &mut state);
    }

    fn draw_output(&self, frame: &mut ratatui::Frame, area: Rect) {
        let (title, lines): (String, Vec<Line>) = match self.selected.checked_sub(1).and_then(|i| self.agents.get(i)) {
            None => (" summary ".into(), if self.summary.is_empty() { vec![Line::from(dim("Ask for anything. Easy tasks go straight to one cheap agent; hard ones are planned and split across your models."))] } else { self.summary.clone() }),
            Some(a) => {
                let mut lines = vec![Line::from(vec![dim("task  "), Span::raw(a.task.clone())]), Line::from(dim(format!("model {}  level {}  {} ms  ${:.4}", a.model, a.level, a.millis, a.cost))), Line::from("")];
                lines.extend(match a.state {
                    State::Running => vec![Line::from(dim("working…"))],
                    _ => a.text.lines().map(|l| Line::from(Span::styled(l.to_owned(), Style::default().fg(if a.state == State::Failed { BAD } else { TEXT })))).collect(),
                });
                (format!(" {} ", a.id), lines)
            }
        };
        let block = Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(Style::default().fg(DIM)).title(Span::styled(title, Style::default().fg(DIM)));
        // Follow the bottom of the summary as it grows, unless the user scrolled.
        let height = area.height.saturating_sub(2);
        let scroll = if self.scroll == 0 { (lines.len() as u16).saturating_sub(height) } else { self.scroll.saturating_sub(1) };
        frame.render_widget(Paragraph::new(lines).block(block).wrap(Wrap { trim: false }).scroll((scroll, 0)), area);
    }
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max { text.to_owned() } else { format!("{}…", text.chars().take(max.saturating_sub(1)).collect::<String>()) }
}

fn compact(n: u64) -> String {
    if n >= 1_000_000 { format!("{:.1}M", n as f64 / 1e6) } else if n >= 1000 { format!("{:.1}k", n as f64 / 1e3) } else { n.to_string() }
}

pub fn run(config: Config) -> Result<(), Box<dyn Error>> {
    let record = Arc::new(crate::open_record()?);
    let mut app = App {
        config, cwd: std::env::current_dir()?, input: String::new(), cursor: 0, agents: vec![], selected: 0, scroll: 0, summary: vec![],
        running: false, rx: None, spent: 0.0, baseline: 0.0, tokens: 0, frame: 0, dirty: true, quit: false,
    };
    let mut terminal = ratatui::init();
    let outcome = event_loop(&mut terminal, &mut app, &record);
    ratatui::restore();
    outcome
}

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App, record: &Arc<Record>) -> Result<(), Box<dyn Error>> {
    while !app.quit {
        if app.dirty {
            terminal.draw(|frame| app.draw(frame))?;
            app.dirty = false;
        }
        // Wake for a spinner tick only while agents run; otherwise sleep until a key arrives.
        let wait = if app.running { Duration::from_millis(120) } else { Duration::from_millis(1000) };
        if event::poll(wait)? {
            match event::read()? {
                Key::Key(key) if key.kind == KeyEventKind::Press => app.key(key.code, key.modifiers, record),
                Key::Resize(..) => app.dirty = true,
                _ => {}
            }
        }
        if app.running {
            app.frame = app.frame.wrapping_add(1);
            app.dirty = true;
        }
        let events: Vec<Event> = app.rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for e in events { app.apply(e); }
    }
    Ok(())
}
