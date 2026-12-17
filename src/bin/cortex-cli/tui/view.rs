//! Drawing. The screen is four stacked parts: the transcript, one hairline that doubles as the
//! activity line, the prompt, and a one-line status bar. Hierarchy comes from weight and dimness;
//! the single accent marks the prompt, the selection and running work.
//!
//! Patterns borrowed on purpose: Claude Code's collapsed `⎿` tool lines and quiet transcript,
//! Codex's borderless prompt with a glyph, helix's one-line status bar with the mode in bold,
//! lazygit's dim key hints, gitui's single selection colour.
//!
//! The transcript is cached per item and width (`LineCache`): finished items are wrapped and
//! parsed once, and a frame only clones the lines that are on screen.

use super::render::{markdown, uw, wrap_spans};
use super::*;
use std::cell::RefCell;
use std::rc::Rc;

/// Wrapped lines per transcript item, valid for one width, theme, verbosity and model list.
#[derive(Default)]
pub(super) struct LineCache {
    key: (usize, &'static str, bool, u64),
    pub lines: Vec<Option<Rc<[Line<'static>]>>>,
    pub hits: usize,
    pub misses: usize,
}

impl LineCache {
    pub(super) fn clear(&mut self) {
        self.lines.clear();
    }
}

pub(super) type SharedCache = RefCell<LineCache>;

/// `4.1s`, `21s`, `1m05s`.
fn took(secs: f32) -> String {
    if secs < 10.0 { format!("{secs:.1}s") } else { fx::elapsed(secs as u64) }
}

fn put(spans: &mut Vec<Span<'static>>, text: impl Into<String>, style: Style) {
    spans.push(Span::styled(text.into(), style));
}

impl App {
    fn models_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for model in &self.cfg.models {
            model.id.hash(&mut hasher);
            model.enabled.hash(&mut hasher);
        }
        hasher.finish()
    }

    fn cacheable(item: &Item) -> bool {
        match item {
            Item::Welcome => false,
            Item::Shell { running, .. } => !running,
            Item::Run(run) => run.ended.is_some(),
            _ => true,
        }
    }

    fn item_lines_rc(&self, index: usize, width: usize) -> Rc<[Line<'static>]> {
        let item = &self.items[index];
        let cacheable = Self::cacheable(item);
        if cacheable {
            let mut cache = self.cache.borrow_mut();
            if let Some(Some(hit)) = cache.lines.get(index) {
                let hit = Rc::clone(hit);
                cache.hits += 1;
                return hit;
            }
        }
        let mut lines = Vec::new();
        self.item_lines(item, width, &mut lines);
        lines.push(Line::default());
        let lines: Rc<[Line<'static>]> = lines.into();
        if cacheable {
            let mut cache = self.cache.borrow_mut();
            cache.misses += 1;
            if cache.lines.len() <= index {
                cache.lines.resize(index + 1, None);
            }
            cache.lines[index] = Some(Rc::clone(&lines));
        }
        lines
    }

    /// The rows of the transcript that fit `height` when scrolled `scroll` rows up from the end,
    /// and the scroll that was actually used (it cannot pass the top).
    pub(super) fn visible_lines(&self, width: usize, height: usize, scroll: usize) -> (Vec<Line<'static>>, usize) {
        {
            let mut cache = self.cache.borrow_mut();
            let key = (width, self.theme.name, self.verbose, self.models_fingerprint());
            if cache.key != key {
                cache.key = key;
                cache.clear();
            }
        }
        let parts: Vec<Rc<[Line<'static>]>> = (0..self.items.len()).map(|i| self.item_lines_rc(i, width)).collect();
        let total: usize = parts.iter().map(|p| p.len()).sum();
        let scroll = scroll.min(total.saturating_sub(height));
        let start = total.saturating_sub(height + scroll);
        let mut out = Vec::with_capacity(height);
        let mut offset = 0;
        for part in &parts {
            let end = offset + part.len();
            if end > start && offset < start + height {
                let from = start.saturating_sub(offset);
                let to = part.len().min(start + height - offset);
                out.extend(part[from..to].iter().cloned());
            }
            offset = end;
            if offset >= start + height {
                break;
            }
        }
        (out, scroll)
    }

    /// Every transcript line, uncached. Used by tests and the plain-text export.
    #[cfg(test)]
    pub(super) fn transcript(&self, width: usize) -> Vec<Line<'static>> {
        let mut out = Vec::new();
        for item in &self.items {
            self.item_lines(item, width, &mut out);
            out.push(Line::default());
        }
        out
    }

    fn welcome_lines(&self, w: usize, out: &mut Vec<Line<'static>>) {
        let th = &self.theme;
        let dim = Style::default().fg(th.dim);
        let text = Style::default().fg(th.text);
        out.push(Line::default());
        out.push(Line::from(vec![
            Span::styled("cortex", text.add_modifier(Modifier::BOLD)),
            Span::styled(format!("  {}", env!("CARGO_PKG_VERSION")), dim),
        ]));
        out.push(Line::from(Span::styled("many models, one memory, the least usage", dim)));
        out.push(Line::default());
        const KEY: usize = 8;
        let row = |k: &str, v: Vec<Span<'static>>| -> Vec<Line<'static>> {
            let blank = " ".repeat(KEY);
            wrap_spans(&v, w, &format!("{k:<KEY$}"), &blank, dim)
        };
        let mut models: Vec<Span<'static>> = Vec::new();
        for m in self.cfg.models.iter().filter(|m| m.enabled) {
            if !models.is_empty() {
                put(&mut models, "   ", dim);
            }
            put(&mut models, m.id.clone(), Style::default().fg(self.model_color(&m.id)));
            put(&mut models, format!(" L{}-{}", m.min_level, m.max_level), dim);
        }
        if models.is_empty() {
            put(&mut models, "none found: /login, then /models detect", Style::default().fg(th.warn));
        }
        out.extend(row("models", models));
        let home = std::env::var("HOME").unwrap_or_default();
        let folder = self.cwd.display().to_string();
        let folder = if home.is_empty() { folder } else { folder.replacen(&home, "~", 1) };
        let mut place = vec![Span::styled(truncate(&folder, 48.min(w.saturating_sub(KEY + 1)).max(8)), text)];
        if !self.branch.is_empty() {
            put(&mut place, format!("  {}", self.branch), dim);
        }
        out.extend(row("folder", place));
        let mut mode = vec![Span::styled(format!("{} · {}", self.cfg.mode, self.cfg.approval), text)];
        if self.cfg.power {
            put(&mut mode, " · power on", Style::default().fg(th.warn));
        }
        out.extend(row("mode", mode));
        if self.stats_loaded {
            out.extend(row("today", vec![
                Span::styled(format!("${:.2}", self.day_spent), text),
                Span::styled(self.cfg.budget_usd_day.map_or(String::new(), |b| format!(" of ${b:.2}")), dim),
                Span::styled(format!("  ·  week {} tok", compact(self.week.iter().sum())), dim),
            ]));
        }
        out.push(Line::default());
        out.push(Line::from(vec![
            Span::styled("/", text), Span::styled(" commands   ", dim),
            Span::styled("@", text), Span::styled(" file   ", dim),
            Span::styled("!", text), Span::styled(" shell   ", dim),
            Span::styled("#", text), Span::styled(" remember   ", dim),
            Span::styled("?", text), Span::styled(" help", dim),
        ]));
    }

    fn item_lines(&self, item: &Item, w: usize, out: &mut Vec<Line<'static>>) {
        let th = &self.theme;
        let dim = Style::default().fg(th.dim);
        let text = Style::default().fg(th.text);
        match item {
            Item::Welcome => self.welcome_lines(w, out),
            Item::User(body) => {
                for (i, line) in body.lines().enumerate() {
                    out.extend(wrap_spans(&[Span::styled(line.to_owned(), text.add_modifier(Modifier::BOLD))], w, if i == 0 { "› " } else { "  " }, "  ", Style::default().fg(th.accent)));
                }
            }
            Item::Notice(body) => out.extend(wrap_spans(&[Span::styled(body.clone(), dim)], w, "  ", "  ", dim)),
            Item::Error(body) => out.extend(wrap_spans(&[Span::styled(body.clone(), Style::default().fg(th.bad))], w, "✗ ", "  ", Style::default().fg(th.bad))),
            Item::Text(body) => out.extend(markdown(body, th, w, "  ")),
            Item::Table(title, rows) => {
                out.push(Line::from(Span::styled(format!("  {title}"), text.add_modifier(Modifier::BOLD))));
                let key_w = rows.iter().map(|(k, _)| uw(k)).max().unwrap_or(0).min(34).min(w / 3);
                for (k, v) in rows {
                    let pad = " ".repeat(key_w.saturating_sub(uw(k)));
                    out.extend(wrap_spans(&[Span::styled(v.clone(), dim)], w, &format!("  {k}{pad}  "), &format!("  {}  ", " ".repeat(key_w)), text));
                }
            }
            Item::Shell { cmd, out: output, running } => {
                out.extend(wrap_spans(&[Span::styled(cmd.clone(), text)], w, "! ", "  ", Style::default().fg(th.ok)));
                if *running {
                    out.push(Line::from(Span::styled("  running…", dim)));
                }
                for line in output.lines().take(60) {
                    out.push(Line::from(Span::styled(format!("  {}", truncate(line, w.saturating_sub(2))), dim)));
                }
                if output.lines().count() > 60 {
                    out.push(Line::from(Span::styled(format!("  … {} more lines", output.lines().count() - 60), dim)));
                }
            }
            Item::Run(run) => self.run_lines(run, w, out),
        }
    }

    /// The `⎿` line under an agent: what it is doing now (or, verbose, everything it did).
    fn activity_line(&self, kind: &str, detail: &str, w: usize) -> Line<'static> {
        let th = &self.theme;
        Line::from(vec![
            Span::styled("    ⎿ ", Style::default().fg(th.faint)),
            Span::styled(format!("{kind:<7}"), Style::default().fg(th.kind(kind))),
            Span::styled(truncate(detail, w.saturating_sub(14)), Style::default().fg(th.text)),
        ])
    }

    /// One line for one agent: state, model, level, what it is for, then tokens and time.
    fn agent_line(&self, a: &Agent, w: usize) -> Line<'static> {
        let th = &self.theme;
        let dim = Style::default().fg(th.dim);
        let (icon, color) = match a.state {
            AgentState::Running => (SPINNER[self.frame % SPINNER.len()], th.accent),
            AgentState::Done => ("✓", th.ok),
            AgentState::Failed => ("✗", th.bad),
        };
        let elapsed = a.ended.unwrap_or_else(Instant::now).duration_since(a.started).as_secs_f32();
        let stats = if a.cached { format!("cached  {}", took(elapsed)) } else { format!("{} tok  {}", compact(a.tin + a.tout), took(elapsed)) };
        let mut spans = vec![
            Span::styled(format!("  {icon} "), Style::default().fg(color)),
            Span::styled(format!("{:<12}", truncate(&a.model, 12)), Style::default().fg(self.model_color(&a.model))),
            Span::styled(format!(" L{} ", a.level), Style::default().fg(th.level(a.level))),
        ];
        let left: usize = spans.iter().map(|s| uw(&s.content)).sum();
        let room = w.saturating_sub(left + uw(&stats) + 3);
        let label = if a.task.trim().is_empty() { a.id.as_str() } else { a.task.trim() };
        let mut used = 0;
        if room >= 8 {
            let shown = truncate(label, room);
            used = uw(&shown);
            put(&mut spans, shown, if a.state == AgentState::Failed { Style::default().fg(th.bad) } else { Style::default().fg(th.text) });
            if a.state != AgentState::Running && !self.verbose {
                let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
                for (kind, _) in a.acts.iter().filter(|(k, _)| !matches!(k.as_str(), "think" | "usage")) {
                    *counts.entry(kind.as_str()).or_default() += 1;
                }
                let summary = counts.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join(" · ");
                if !summary.is_empty() && room > used + 6 {
                    let shown = truncate(&format!("  {summary}"), room - used);
                    used += uw(&shown);
                    put(&mut spans, shown, dim);
                }
            }
        }
        put(&mut spans, " ".repeat((room + 2).saturating_sub(used).max(2)), dim);
        put(&mut spans, stats, dim);
        Line::from(spans)
    }

    fn run_lines(&self, run: &Run, w: usize, out: &mut Vec<Line<'static>>) {
        let th = &self.theme;
        let dim = Style::default().fg(th.dim);
        if let Some((score, level, why)) = &run.assessed {
            out.push(Line::from(vec![
                Span::styled("  routed ", dim),
                Span::styled(level.name(), Style::default().fg(th.level(level.number())).add_modifier(Modifier::BOLD)),
                Span::styled(truncate(&format!(" · score {score} · {}", why.replace("  ", " · ")), w.saturating_sub(18)), dim),
            ]));
        }
        if let Some(memory) = &run.memory {
            out.push(Line::from(vec![Span::styled("  memory ", Style::default().fg(th.ok)), Span::styled(truncate(memory, w.saturating_sub(12)), dim)]));
        }
        // Subtasks that have no agent yet are waiting for a free slot.
        for (id, task, level) in run.plan.iter().filter(|(id, _, _)| run.plan.len() > 1 && !run.agents.iter().any(|a| &a.id == id)) {
            out.push(Line::from(vec![Span::styled("  ○ ", dim), Span::styled(format!("{id:<4}"), Style::default().fg(th.level(*level))), Span::styled(truncate(task, w.saturating_sub(10)), dim)]));
        }
        for note in &run.notes {
            out.push(Line::from(Span::styled(format!("  ! {note}"), Style::default().fg(th.warn))));
        }
        // Finished agents collapse into one line once there are more than three of them.
        let finished: Vec<usize> = run.agents.iter().enumerate().filter(|(_, a)| a.state == AgentState::Done).map(|(i, _)| i).collect();
        let fold: Vec<usize> = if self.verbose || finished.len() <= 3 { vec![] } else { finished[..finished.len() - 2].to_vec() };
        for (index, a) in run.agents.iter().enumerate() {
            if fold.contains(&index) {
                if fold[0] == index {
                    let (tokens, secs) = fold.iter().map(|i| &run.agents[*i]).fold((0, 0.0f32), |(t, s), a| (t + a.tin + a.tout, s + a.ended.unwrap_or_else(Instant::now).duration_since(a.started).as_secs_f32()));
                    out.push(Line::from(vec![
                        Span::styled("  ✓ ", Style::default().fg(th.ok)),
                        Span::styled(format!("{} agents done", fold.len()), dim),
                        Span::styled(format!("  {} tok  {}", compact(tokens), took(secs)), dim),
                    ]));
                }
                continue;
            }
            out.push(self.agent_line(a, w));
            let shown: Vec<&(String, String)> = a.acts.iter().filter(|(k, _)| !matches!(k.as_str(), "think" | "usage")).collect();
            if self.verbose {
                for (kind, detail) in &shown {
                    out.push(self.activity_line(kind, detail, w));
                }
                if a.state != AgentState::Running {
                    for line in a.text.lines().take(14) {
                        out.push(Line::from(Span::styled(format!("      │ {}", truncate(line, w.saturating_sub(10))), dim)));
                    }
                }
            } else if a.state == AgentState::Running
                && let Some((kind, detail)) = shown.last()
            {
                out.push(self.activity_line(kind, detail, w));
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

    /// The hairline above the prompt. While agents run it carries the activity: spinner, time, keys.
    fn rule_line(&self, width: usize, scrolled: usize) -> Line<'static> {
        let th = &self.theme;
        let (faint, dim) = (Style::default().fg(th.faint), Style::default().fg(th.dim));
        let mut spans: Vec<Span<'static>> = Vec::new();
        if self.running {
            let label = format!("working {}", self.run_started.map_or(String::new(), |at| fx::elapsed(at.elapsed().as_secs())));
            put(&mut spans, "─ ", faint);
            put(&mut spans, SPINNER[self.frame % SPINNER.len()], Style::default().fg(th.accent));
            put(&mut spans, " ", faint);
            if self.animated() {
                spans.extend(fx::shimmer(&label, self.seconds(), th.dim, th.text));
            } else {
                put(&mut spans, label, dim);
            }
            put(&mut spans, "  esc stops · type to queue ", dim);
        }
        let tag = if scrolled > 0 { format!(" ↓ {scrolled} lines below · PgDn ") } else { String::new() };
        let used: usize = spans.iter().map(|s| uw(&s.content)).sum();
        let fill = width.saturating_sub(used + uw(&tag));
        put(&mut spans, "─".repeat(fill), faint);
        if !tag.is_empty() {
            put(&mut spans, tag, Style::default().fg(th.accent));
        }
        Line::from(spans)
    }

    fn status_line(&self, width: usize) -> Line<'static> {
        let th = &self.theme;
        let dim = Style::default().fg(th.dim);
        let sep = || Span::styled(" · ", Style::default().fg(th.faint));
        let runs: Vec<&Run> = self.items.iter().filter_map(|i| if let Item::Run(r) = i { Some(&**r) } else { None }).collect();
        let saved: f64 = runs.iter().map(|r| r.totals.map_or_else(|| r.agents.iter().map(|a| (a.baseline - a.cost).max(0.0)).sum(), |t| (t.1 - t.0).max(0.0))).sum();
        let flash = |base: Color| match self.pulse { Some((at, c)) if at.elapsed() < Duration::from_millis(700) => fx::lerp(c, base, at.elapsed().as_secs_f32() / 0.7), _ => base };
        let mode_color = match self.cfg.mode.as_str() { "eco" => th.ok, "max" => th.warn, _ => th.text };
        let approval_color = match self.cfg.approval.as_str() { "plan" => th.warn, "ask" => th.info, "auto" => th.ok, _ => th.dim };

        // Each segment has a rank: when the line is too narrow the highest rank goes first.
        let mut left: Vec<(u8, Vec<Span<'static>>)> = vec![
            (0, vec![Span::styled(self.cfg.mode.clone(), Style::default().fg(flash(mode_color)).add_modifier(Modifier::BOLD))]),
            (0, vec![Span::styled(self.cfg.approval.clone(), Style::default().fg(approval_color))]),
            (2, vec![Span::styled(self.cfg.pinned.clone().unwrap_or_else(|| "auto-routed".to_owned()), dim)]),
        ];
        if self.cfg.power { left.push((1, vec![Span::styled("power", Style::default().fg(th.warn))])); }
        if !self.held_files.is_empty() { left.push((0, vec![Span::styled(format!("{} held", self.held_files.len()), Style::default().fg(th.warn))])); }
        if !self.queue.is_empty() { left.push((0, vec![Span::styled(format!("{} queued", self.queue.len()), Style::default().fg(th.warn))])); }
        if !self.branch.is_empty() { left.push((3, vec![Span::styled(self.branch.clone(), Style::default().fg(th.text))])); }

        let mut right: Vec<Span<'static>> = Vec::new();
        let notice = self.notice.as_ref().filter(|(_, at)| at.elapsed() < Duration::from_secs(3)).map(|(t, _)| t.clone());
        if let Some(text) = notice {
            put(&mut right, text, Style::default().fg(th.accent));
        } else if let Some(note) = &self.update_note {
            put(&mut right, note.clone(), dim);
        } else {
            let spent = match self.cfg.budget_usd_day {
                Some(limit) => format!("${:.2} of ${limit:.2} today", self.day_spent),
                None => format!("${:.2} today", self.day_spent),
            };
            let over = self.cfg.budget_usd_day.is_some_and(|l| self.day_spent > l * 0.8);
            if self.stats_loaded {
                put(&mut right, spent, if over { Style::default().fg(th.bad) } else { dim });
            }
            if saved > 0.0 {
                put(&mut right, format!("  saved ${saved:.2}"), Style::default().fg(th.ok));
            }
            if self.input.is_empty() && !self.running {
                put(&mut right, "  ? help", dim);
            }
        }

        let join = |segments: &[(u8, Vec<Span<'static>>)]| -> Vec<Span<'static>> {
            let mut out = vec![Span::raw(" ")];
            for (i, (_, segment)) in segments.iter().enumerate() {
                if i > 0 { out.push(sep()); }
                out.extend(segment.iter().cloned());
            }
            out
        };
        let width_of = |spans: &[Span<'static>]| spans.iter().map(|s| uw(&s.content)).sum::<usize>();
        let right_w = width_of(&right);
        let mut shown = left;
        while width_of(&join(&shown)) + right_w + 2 > width {
            let Some(drop) = shown.iter().enumerate().filter(|(_, s)| s.0 > 0).max_by_key(|(_, s)| s.0).map(|(i, _)| i) else { break };
            shown.remove(drop);
        }
        let mut spans = join(&shown);
        let used = width_of(&spans);
        if used + right_w + 2 > width {
            return Line::from(spans);
        }
        put(&mut spans, " ".repeat(width - used - right_w - 1), dim);
        spans.extend(right);
        Line::from(spans)
    }

    pub(super) fn draw(&self, frame: &mut Frame) {
        let th = &self.theme;
        let area = frame.area();
        if th.paints() {
            frame.render_widget(Block::default().style(Style::default().bg(th.bg)), area);
        }
        let dim = Style::default().fg(th.dim);
        let (rows, cursor_row, cursor_col) = self.input.layout((area.width as usize).saturating_sub(4));
        let shown = rows.len().clamp(1, 6);
        let layout = Layout::default().direction(Direction::Vertical).constraints([Constraint::Min(3), Constraint::Length(1), Constraint::Length(shown as u16), Constraint::Length(1)]).split(area);
        let wide = area.width >= 100;
        let show_dash = wide && match self.dash { Dash::On => true, Dash::Auto => self.running, Dash::Off => false };
        let (body, side) = if show_dash {
            let parts = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Min(50), Constraint::Length(44)]).split(layout[0]);
            (parts[0], Some(parts[1]))
        } else { (layout[0], None) };

        // transcript
        let (visible, scroll) = self.visible_lines(body.width.saturating_sub(2).max(20) as usize, body.height as usize, self.scroll);
        frame.render_widget(Paragraph::new(visible), body);
        if let Some(side) = side {
            let block = Block::default().borders(Borders::LEFT).border_style(Style::default().fg(th.faint));
            let inner = block.inner(side);
            frame.render_widget(block, side);
            frame.render_widget(Paragraph::new(self.dashboard_lines(inner.width as usize)), inner);
        }

        // hairline, prompt
        frame.render_widget(Paragraph::new(self.rule_line(area.width as usize, scroll)), layout[1]);
        let glyph = Style::default().fg(if self.running { th.dim } else { th.accent }).add_modifier(Modifier::BOLD);
        let top = cursor_row.saturating_sub(shown - 1);
        let mut prompt_lines: Vec<Line> = Vec::new();
        for (i, row) in rows.iter().enumerate().skip(top).take(shown) {
            prompt_lines.push(Line::from(vec![Span::styled(if i == 0 { "› " } else { "  " }, glyph), Span::styled(row.clone(), Style::default().fg(th.text))]));
        }
        if self.input.is_empty() {
            let hint = if self.running { "queue another task…" } else { "ask anything · / commands · @file · !shell" };
            prompt_lines = vec![Line::from(vec![Span::styled("› ", glyph), Span::styled(hint, dim)])];
        }
        frame.render_widget(Paragraph::new(prompt_lines), layout[2]);
        // The cursor is drawn as a reversed cell. The terminal's own cursor stays hidden: moving it
        // through every changed cell on each animated frame made it flash.
        if self.agents_view.is_none()
            && let Some(cell) = frame.buffer_mut().cell_mut((layout[2].x + 2 + cursor_col as u16, layout[2].y + (cursor_row - top) as u16))
        {
            cell.modifier.insert(Modifier::REVERSED);
        }

        self.draw_popup(frame, area, layout[1]);
        self.draw_agents(frame, layout[0]);
        frame.render_widget(Paragraph::new(self.status_line(area.width as usize)), layout[3]);
    }

    /// Completion list above the prompt: no border, just a raised band; the selection is the accent.
    fn draw_popup(&self, frame: &mut Frame, area: Rect, above: Rect) {
        let Some(popup) = &self.popup else { return };
        let th = &self.theme;
        let count = popup.items.len().min(8);
        let width = area.width.min(80);
        let rect = Rect { x: area.x, y: above.y.saturating_sub(count as u16), width, height: count as u16 };
        let first = self.popup_sel.saturating_sub(count.saturating_sub(1)).min(popup.items.len().saturating_sub(count));
        let label_w = popup.items.iter().map(|e| uw(&e.label)).max().unwrap_or(8).min(26) + 2;
        let rows: Vec<Line> = popup.items.iter().enumerate().skip(first).take(count).map(|(i, e)| {
            let selected = i == self.popup_sel;
            let band = if selected { Style::default().bg(th.sel) } else { Style::default().bg(th.overlay) };
            let band = if selected && !th.paints() { band.add_modifier(Modifier::REVERSED) } else { band };
            let label = format!("{}{:<w$}", if selected { "› " } else { "  " }, truncate(&e.label, label_w - 1), w = label_w - 1);
            let desc = truncate(&e.desc, (width as usize).saturating_sub(label_w + 4));
            let pad = (width as usize).saturating_sub(uw(&label) + uw(&desc) + 1);
            Line::from(vec![
                Span::styled(label, band.fg(if selected { th.accent } else { th.text }).add_modifier(if selected { Modifier::BOLD } else { Modifier::empty() })),
                Span::styled(format!("{desc}{}", " ".repeat(pad)), band.fg(th.dim)),
            ])
        }).collect();
        frame.render_widget(Clear, rect);
        frame.render_widget(Paragraph::new(rows), rect);
    }
}
