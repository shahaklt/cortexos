//! The live dashboard: what the agents are using, which models are busy, who is doing what over
//! time, and what each one is fetching right now. Everything is drawn from data the run already
//! reports, so showing it costs nothing extra.

use super::render::uw;
use super::{AgentState, App, Item};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::collections::BTreeMap;
use std::time::Instant;

const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

pub fn compact(n: u64) -> String {
    if n >= 1_000_000 { format!("{:.1}M", n as f64 / 1e6) } else if n >= 1000 { format!("{:.1}k", n as f64 / 1e3) } else { n.to_string() }
}

fn bar(fraction: f64, width: usize) -> (String, String) {
    let filled = ((fraction.clamp(0.0, 1.0) * width as f64).round() as usize).min(width);
    ("█".repeat(filled), "░".repeat(width - filled))
}

pub fn spark(values: &[u64]) -> String {
    let max = values.iter().copied().max().unwrap_or(0).max(1);
    values.iter().map(|v| if *v == 0 { '·' } else { BLOCKS[((*v as f64 / max as f64) * 7.0).round() as usize] }).collect()
}

impl App {
    /// A quiet label: small, dim, bold. Sections are separated by space, not rules.
    fn heading(&self, text: &str, _width: usize) -> Line<'static> {
        let (label, rest) = text.split_once(" · ").map_or((text, String::new()), |(a, b)| (a, format!(" · {b}")));
        Line::from(Span::styled(format!(" {}{rest}", label.to_uppercase()), Style::default().fg(self.theme.dim).add_modifier(Modifier::BOLD)))
    }

    /// Lines for the dashboard column, `width` columns wide.
    pub(super) fn dashboard_lines(&self, width: usize) -> Vec<Line<'static>> {
        let th = &self.theme;
        let dim = Style::default().fg(th.dim);
        let text = Style::default().fg(th.text);
        let inner = width.saturating_sub(2);
        let mut out: Vec<Line<'static>> = Vec::new();
        let runs: Vec<&super::Run> = self.items.iter().filter_map(|i| if let Item::Run(r) = i { Some(&**r) } else { None }).collect();
        let current = runs.last().copied();

        // ── usage
        out.push(self.heading("usage", width));
        let (mut tin, mut tout, mut cost, mut base, mut hits, mut failed) = (0u64, 0u64, 0f64, 0f64, 0usize, 0usize);
        for run in &runs {
            for a in &run.agents {
                if a.state != AgentState::Running {
                    tin += a.tin;
                    tout += a.tout;
                }
                hits += a.cached as usize;
                failed += (a.state == AgentState::Failed) as usize;
                if run.totals.is_none() {
                    cost += a.cost;
                    base += a.baseline;
                }
            }
            if let Some((spent, baseline, _)) = run.totals {
                cost += spent;
                base += baseline;
            }
        }
        out.push(Line::from(vec![Span::styled(" tokens ", dim), Span::styled(format!("{} in · {} out", compact(tin), compact(tout)), text)]));
        let saved = (base - cost).max(0.0);
        let pct = if base > 0.0 { saved / base } else { 0.0 };
        let (spent_bar, saved_bar) = bar(if base > 0.0 { cost / base } else { 0.0 }, inner.saturating_sub(2).min(40));
        out.push(Line::from(vec![Span::styled(" ", dim), Span::styled(spent_bar, Style::default().fg(th.accent)), Span::styled(saved_bar, Style::default().fg(th.ok))]));
        out.push(Line::from(vec![
            Span::styled(" spent ", dim), Span::styled(format!("${cost:.3}"), Style::default().fg(th.warn)),
            Span::styled("  saved ", dim), Span::styled(format!("${saved:.3} ({:.0}%)", pct * 100.0), Style::default().fg(th.ok)),
        ]));
        out.push(Line::from(Span::styled(format!(" vs ${base:.3} if everything ran on your strongest model"), dim)));
        if let Some(limit) = self.cfg.budget_usd_day {
            let used = self.day_spent;
            let (a, b) = bar(used / limit.max(0.000_001), 20);
            out.push(Line::from(vec![Span::styled(" budget ", dim), Span::styled(a, Style::default().fg(if used / limit > 0.8 { th.bad } else { th.accent })), Span::styled(b, dim), Span::styled(format!(" ${used:.2}/${limit:.2}"), dim)]));
        }
        out.push(Line::from(Span::styled(format!(" {hits} cached · {failed} failed · api-equivalent $"), dim)));
        if !self.week.is_empty() {
            out.push(Line::from(vec![Span::styled(" 7 days ", dim), Span::styled(spark(&self.week), Style::default().fg(th.accent)), Span::styled(format!("  {} tok", compact(self.week.iter().sum())), dim)]));
        }
        out.push(Line::default());

        // ── models
        out.push(self.heading("models", width));
        let mut by_model: BTreeMap<&str, (u64, usize, usize)> = BTreeMap::new();
        for run in &runs {
            for a in &run.agents {
                let entry = by_model.entry(a.model.as_str()).or_default();
                if a.state != AgentState::Running {
                    entry.0 += a.tin + a.tout;
                }
                entry.1 += 1;
                entry.2 += (a.state == AgentState::Running) as usize;
            }
        }
        let top = by_model.values().map(|v| v.0).max().unwrap_or(0).max(1);
        for (index, model) in self.cfg.models.iter().enumerate().filter(|(_, m)| m.enabled) {
            let (tokens, calls, running) = by_model.get(model.id.as_str()).copied().unwrap_or_default();
            let color = th.models[index % th.models.len()];
            let (a, b) = bar(tokens as f64 / top as f64, 10);
            let mut spans = vec![
                Span::styled(if running > 0 { " ● " } else { " ○ " }, Style::default().fg(if running > 0 { color } else { th.dim })),
                Span::styled(format!("{:<13}", super::truncate(&model.id, 13)), text),
                Span::styled(a, Style::default().fg(color)),
                Span::styled(b, dim),
                Span::styled(format!(" {:>5} {}c", compact(tokens), calls), dim),
            ];
            if running > 0 {
                spans.push(Span::styled(format!(" {running} busy"), Style::default().fg(color)));
            }
            out.push(Line::from(spans));
        }
        if self.cfg.models.iter().all(|m| !m.enabled) {
            out.push(Line::from(Span::styled(" no models enabled", dim)));
        }
        out.push(Line::default());

        // ── timeline of the current run
        if let Some(run) = current.filter(|r| !r.agents.is_empty()) {
            let total = run.ended.unwrap_or_else(Instant::now).duration_since(run.started).as_secs_f64().max(0.5);
            out.push(self.heading(&format!("timeline · {total:.0}s"), width));
            let cells = inner.saturating_sub(24).clamp(8, 24);
            for a in &run.agents {
                let from = a.started.duration_since(run.started).as_secs_f64() / total;
                let to = a.ended.unwrap_or_else(Instant::now).duration_since(run.started).as_secs_f64() / total;
                let (left, right) = ((from * cells as f64).floor() as usize, ((to * cells as f64).ceil() as usize).clamp(1, cells));
                let color = self.model_color(&a.model);
                let (icon, icon_color) = match a.state {
                    AgentState::Running => (super::SPINNER[self.frame % super::SPINNER.len()], th.accent),
                    AgentState::Done => ("✓", th.ok),
                    AgentState::Failed => ("✗", th.bad),
                };
                out.push(Line::from(vec![
                    Span::styled(format!(" {icon} "), Style::default().fg(icon_color)),
                    Span::styled(format!("{:<7}", super::truncate(&a.id, 7)), text),
                    Span::styled("░".repeat(left.min(cells)), dim),
                    Span::styled("█".repeat(right.saturating_sub(left).max(1).min(cells - left.min(cells - 1))), Style::default().fg(color)),
                    Span::styled(" ".repeat(cells.saturating_sub(right)), dim),
                    Span::styled(format!(" {}", super::truncate(&a.model, 10)), Style::default().fg(color)),
                ]));
            }
            out.push(Line::default());
        }

        // ── what each agent is fetching right now
        out.push(self.heading("fetching", width));
        if self.feed.is_empty() {
            out.push(Line::from(Span::styled(" nothing yet. reads, searches, web fetches,", dim)));
            out.push(Line::from(Span::styled(" shell commands and edits show here.", dim)));
        }
        for f in self.feed.iter().rev().take(10) {
            let color = th.kind(&f.kind);
            let room = inner.saturating_sub(18);
            out.push(Line::from(vec![
                Span::styled(format!(" {:<6}", super::truncate(&f.agent, 6)), Style::default().fg(self.model_color(&f.model))),
                Span::styled(format!("{:<7}", f.kind), Style::default().fg(color)),
                Span::styled(super::truncate(&f.detail, room), if matches!(f.kind.as_str(), "think" | "tool") { dim } else { text }),
            ]));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparklines_and_bars_scale() {
        assert_eq!(spark(&[0, 1, 4, 8]).chars().count(), 4);
        assert_eq!(spark(&[0, 8]).chars().last(), Some('█'));
        assert_eq!(spark(&[0, 0]), "··");
        assert_eq!(bar(0.5, 10), ("█████".to_owned(), "░░░░░".to_owned()));
        assert_eq!(bar(2.0, 4).0.chars().count(), 4);
        assert_eq!(compact(1_250), "1.2k");
        assert_eq!(compact(2_500_000), "2.5M");
    }
}
