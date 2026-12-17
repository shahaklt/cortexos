//! `/agents`: the agent view over the transcript. Up/down picks, Enter opens, o opens a window.

use super::App;
use cortexos::cortex::agents::{self, Agent, State};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use std::time::Instant;

pub(super) struct AgentsView {
    board: Vec<Agent>,
    selected: usize,
    /// The opened agent, and how far its story is scrolled up from the end.
    open: Option<(i64, String, usize)>,
    read: Instant,
}

impl AgentsView {
    pub(super) fn new() -> Self {
        Self { board: agents::board(8), selected: 0, open: None, read: Instant::now() }
    }

    /// Re-reads the logs once a second. True when it did.
    pub(super) fn refresh(&mut self) -> bool {
        if self.read.elapsed().as_millis() < 900 {
            return false;
        }
        let picked = self.board.get(self.selected).map(|a| (a.run, a.id.clone()));
        self.board = agents::board(8);
        self.selected = picked.and_then(|(run, id)| self.board.iter().position(|a| a.run == run && a.id == id)).unwrap_or(0);
        self.read = Instant::now();
        true
    }
}

impl App {
    pub(super) fn agents_key(&mut self, key: KeyEvent) {
        let Some(view) = self.agents_view.as_mut() else { return };
        let last = view.board.len().saturating_sub(1);
        match (key.code, view.open.as_mut()) {
            (KeyCode::Esc | KeyCode::Left, Some(_)) => view.open = None,
            (KeyCode::Esc | KeyCode::Char('q'), None) => self.agents_view = None,
            (KeyCode::Up, Some(open)) => open.2 += 1,
            (KeyCode::Down, Some(open)) => open.2 = open.2.saturating_sub(1),
            (KeyCode::Up, None) => view.selected = view.selected.saturating_sub(1),
            (KeyCode::Down, None) => view.selected = (view.selected + 1).min(last),
            (KeyCode::Enter | KeyCode::Right, None) => view.open = view.board.get(view.selected).map(|a| (a.run, a.id.clone(), 0)),
            (KeyCode::Char('o'), _) => {
                let target = view.open.as_ref().map(|o| (o.0, o.1.clone())).or_else(|| view.board.get(view.selected).map(|a| (a.run, a.id.clone())));
                if let Some((run, id)) = target {
                    match crate::agents_cmd::open_window(run, &id) {
                        Ok(()) => self.flash(format!("opened {id} in a new window")),
                        Err(e) => self.flash(e),
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn draw_agents(&self, frame: &mut ratatui::Frame, area: Rect) {
        let Some(view) = &self.agents_view else { return };
        let th = &self.theme;
        let dim = Style::default().fg(th.dim);
        let text = Style::default().fg(th.text);
        // A title row and a hairline on top; no frame around the rest.
        let width = area.width.saturating_sub(2) as usize;
        let height = area.height.saturating_sub(2) as usize;
        let opened = view.open.as_ref().and_then(|(run, id, up)| view.board.iter().find(|a| a.run == *run && &a.id == id).map(|a| (a, *up)));
        let (title, hint, lines): (&str, &str, Vec<Line>) = match opened {
            Some((agent, up)) => {
                let all: Vec<String> = agents::story(agent).iter().flat_map(|l| super::wrap_hard(l, width.max(10))).collect();
                let up = up.min(all.len().saturating_sub(height));
                let end = all.len() - up;
                ("agent", "↑↓ scroll · o new window · esc back", all[end.saturating_sub(height)..end].iter().map(|l| Line::from(Span::styled(l.clone(), text))).collect())
            }
            None => {
                let rows = agents::rows(&view.board, width);
                let at = rows.iter().position(|(i, _)| *i == Some(view.selected)).unwrap_or(0);
                let first = at.saturating_sub(height.saturating_sub(1));
                let mut lines: Vec<Line> = rows.into_iter().skip(first).take(height).map(|(index, line)| {
                    let style = match index.and_then(|i| view.board.get(i)).map(|a| &a.state) {
                        None => dim,
                        Some(State::Working) => text.add_modifier(Modifier::BOLD),
                        Some(State::Failed) => Style::default().fg(th.bad),
                        Some(State::Done) => text,
                        Some(State::Stopped) => dim,
                    };
                    let style = if index == Some(view.selected) { style.bg(th.sel).fg(th.accent) } else { style };
                    Line::from(Span::styled(line, style))
                }).collect();
                if lines.is_empty() {
                    lines.push(Line::from(Span::styled("no agent has run yet", dim)));
                }
                ("agents", "↑↓ pick · enter open · o new window · esc close", lines)
            }
        };
        frame.render_widget(Clear, area);
        if th.paints() {
            frame.render_widget(Paragraph::new("").style(Style::default().bg(th.bg)), area);
        }
        let head = Line::from(vec![Span::styled(format!(" {title}"), text.add_modifier(Modifier::BOLD)), Span::styled(format!("  {hint}"), dim)]);
        frame.render_widget(Paragraph::new(vec![head, Line::from(Span::styled("─".repeat(area.width as usize), Style::default().fg(th.faint)))]), area);
        let body = Rect { x: area.x + 1, y: area.y + 2, width: area.width.saturating_sub(2), height: area.height.saturating_sub(2) };
        frame.render_widget(Paragraph::new(lines), body);
    }
}
