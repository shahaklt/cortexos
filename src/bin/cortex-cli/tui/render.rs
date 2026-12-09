//! Wrapping and a small markdown renderer. Everything returns owned lines so the transcript can
//! be rebuilt at any width.

use super::theme::Theme;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub fn uw(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// Splits `text` so the head is at most `room` columns wide (at least one character).
fn split_at_width(text: &str, room: usize) -> (String, String) {
    let mut used = 0;
    for (index, c) in text.char_indices() {
        let w = UnicodeWidthChar::width(c).unwrap_or(0);
        if used + w > room && index > 0 {
            return (text[..index].to_owned(), text[index..].to_owned());
        }
        used += w;
    }
    (text.to_owned(), String::new())
}

/// Greedy word wrap over styled spans. `first` starts the first line and `rest` every later one.
pub fn wrap_spans(spans: &[Span<'static>], width: usize, first: &str, rest: &str, indent: Style) -> Vec<Line<'static>> {
    let width = width.max(10);
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut current: Vec<Span<'static>> = vec![Span::styled(first.to_owned(), indent)];
    let mut w = uw(first);
    let mut start = w;
    let newline = |lines: &mut Vec<Line<'static>>, current: &mut Vec<Span<'static>>, w: &mut usize, start: &mut usize| {
        lines.push(Line::from(std::mem::take(current)));
        current.push(Span::styled(rest.to_owned(), indent));
        *w = uw(rest);
        *start = *w;
    };
    for span in spans {
        for piece in span.content.split_inclusive(' ') {
            let mut piece = piece.to_owned();
            loop {
                let tw = uw(piece.trim_end());
                if w + tw > width && w > start {
                    newline(&mut lines, &mut current, &mut w, &mut start);
                    continue;
                }
                if w + tw > width {
                    let (head, tail) = split_at_width(&piece, width - w);
                    current.push(Span::styled(head, span.style));
                    newline(&mut lines, &mut current, &mut w, &mut start);
                    if tail.is_empty() {
                        break;
                    }
                    piece = tail;
                    continue;
                }
                w += uw(&piece);
                current.push(Span::styled(piece, span.style));
                break;
            }
        }
    }
    lines.push(Line::from(current));
    lines
}

/// Backtick code and **bold** inside one line of text.
pub fn inline(text: &str, base: Style, th: &Theme) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    for (i, part) in text.split('`').enumerate() {
        if i % 2 == 1 {
            out.push(Span::styled(part.to_owned(), Style::default().fg(th.code)));
            continue;
        }
        for (j, bit) in part.split("**").enumerate() {
            if !bit.is_empty() {
                out.push(Span::styled(bit.to_owned(), if j % 2 == 1 { base.add_modifier(Modifier::BOLD) } else { base }));
            }
        }
    }
    out
}

/// Headings, bullets, numbered lists, quotes, fenced code and inline styles, wrapped to `width`.
pub fn markdown(text: &str, th: &Theme, width: usize, margin: &str) -> Vec<Line<'static>> {
    let base = Style::default().fg(th.text);
    let dim = Style::default().fg(th.dim);
    let mut out = Vec::new();
    let mut in_code = false;
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            let label = line.trim_start().trim_start_matches('`').trim();
            if in_code && !label.is_empty() {
                out.push(Line::from(vec![Span::styled(format!("{margin}╭ {label}"), dim)]));
            }
            continue;
        }
        if in_code {
            let code = Style::default().fg(th.code);
            for part in wrap_hard(line, width.saturating_sub(uw(margin) + 2).max(8)) {
                out.push(Line::from(vec![Span::styled(format!("{margin}│ "), dim), Span::styled(part, code)]));
            }
            continue;
        }
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.is_empty() {
            out.push(Line::from(""));
        } else if let Some(heading) = trimmed.strip_prefix('#') {
            let heading = heading.trim_start_matches('#').trim();
            out.extend(wrap_spans(&[Span::styled(heading.to_owned(), Style::default().fg(th.accent).add_modifier(Modifier::BOLD))], width, margin, margin, dim));
        } else if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            let pad = " ".repeat(indent);
            out.extend(wrap_spans(&inline(item, base, th), width, &format!("{margin}{pad}• "), &format!("{margin}{pad}  "), dim));
        } else if let Some((number, item)) = trimmed.split_once(". ").filter(|(n, _)| !n.is_empty() && n.len() < 4 && n.chars().all(|c| c.is_ascii_digit())) {
            let pad = " ".repeat(indent);
            out.extend(wrap_spans(&inline(item, base, th), width, &format!("{margin}{pad}{number}. "), &format!("{margin}{pad}{}", " ".repeat(number.len() + 2)), dim));
        } else if let Some(quote) = trimmed.strip_prefix("> ") {
            out.extend(wrap_spans(&inline(quote, dim.add_modifier(Modifier::ITALIC), th), width, &format!("{margin}▎ "), &format!("{margin}▎ "), dim));
        } else if trimmed.chars().all(|c| c == '-' || c == '─') && trimmed.len() >= 3 {
            out.push(Line::from(Span::styled(format!("{margin}{}", "─".repeat(width.saturating_sub(uw(margin)).min(60))), dim)));
        } else {
            out.extend(wrap_spans(&inline(line, base, th), width, margin, margin, dim));
        }
    }
    out
}

/// Fixed-width wrap that keeps every space, for code and the prompt box.
pub fn wrap_hard(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut rows = Vec::new();
    let mut row = String::new();
    let mut w = 0;
    for c in text.chars() {
        let cw = UnicodeWidthChar::width(c).unwrap_or(0);
        if w + cw > width {
            rows.push(std::mem::take(&mut row));
            w = 0;
        }
        row.push(c);
        w += cw;
    }
    rows.push(row);
    rows
}

/// A rounded box around ready-made content lines, at most `width` wide.
/// `A B C` spaced and uppercase, like the site's small labels.
pub fn label(text: &str) -> String {
    text.to_uppercase()
}

pub fn boxed(title: &str, body: Vec<Vec<Span<'static>>>, width: usize, th: &Theme) -> Vec<Line<'static>> {
    let width = width.clamp(20, 78);
    let inner = width - 2;
    let edge = Style::default().fg(th.dim);
    let mut out = vec![Line::from(vec![
        Span::styled("┌─ ", edge),
        Span::styled(title.to_owned(), Style::default().fg(th.accent).add_modifier(Modifier::BOLD)),
        Span::styled(format!(" {}┐", "─".repeat(inner.saturating_sub(uw(title) + 3))), edge),
    ])];
    for row in body {
        let used: usize = row.iter().map(|s| uw(&s.content)).sum();
        let mut spans = vec![Span::styled("│", edge)];
        spans.extend(row);
        spans.push(Span::raw(" ".repeat(inner.saturating_sub(used))));
        spans.push(Span::styled("│", edge));
        out.push(Line::from(spans));
    }
    out.push(Line::from(Span::styled(format!("└{}┘", "─".repeat(inner)), edge)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(lines: &[Line]) -> Vec<String> {
        lines.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect()).collect()
    }

    #[test]
    fn wraps_words_and_hangs_the_indent() {
        let lines = wrap_spans(&[Span::raw("one two three four five six")], 14, "- ", "  ", Style::default());
        let text = plain(&lines);
        assert!(text.iter().all(|l| uw(l) <= 14), "{text:?}");
        assert!(text[0].starts_with("- ") && text[1].starts_with("  "), "{text:?}");
        assert_eq!(text.join(" ").split_whitespace().filter(|w| *w != "-").count(), 6);
        let long = plain(&wrap_spans(&[Span::raw("x".repeat(40))], 12, "", "", Style::default()));
        assert!(long.iter().all(|l| uw(l) <= 12) && long.len() >= 4, "{long:?}");
    }

    #[test]
    fn renders_markdown_blocks() {
        let th = Theme::dark();
        let text = plain(&markdown("# Title\n\n- a **bold** point\n1. first\n```rust\nlet x = 1;\n```\nuse `code` here", &th, 40, "  "));
        assert_eq!(text[0], "  Title");
        assert!(text.iter().any(|l| l.contains("• a bold point")), "{text:?}");
        assert!(text.iter().any(|l| l.contains("1. first")));
        assert!(text.iter().any(|l| l.contains("│ let x = 1;")));
        assert!(text.iter().any(|l| l.contains("use code here")));
    }

    #[test]
    fn boxes_keep_a_constant_width() {
        let th = Theme::dark();
        let lines = boxed("cortex", vec![vec![Span::raw("hello")], vec![Span::raw("a longer line here")]], 40, &th);
        let widths: Vec<usize> = plain(&lines).iter().map(|l| uw(l)).collect();
        assert!(widths.iter().all(|w| *w == widths[0]), "{widths:?}");
    }
}
