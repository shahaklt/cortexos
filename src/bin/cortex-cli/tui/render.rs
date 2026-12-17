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
                    let (head, tail) = split_at_width(&piece, width.saturating_sub(w));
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

/// Inline markdown: `code`, **bold**, *italic* and [links](url) (the text only, underlined).
/// Markers that never close are shown as typed.
pub fn inline(text: &str, base: Style, th: &Theme) -> Vec<Span<'static>> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Span<'static>> = Vec::new();
    let mut plain = String::new();
    let flush = |plain: &mut String, out: &mut Vec<Span<'static>>| {
        if !plain.is_empty() {
            out.push(Span::styled(std::mem::take(plain), base));
        }
    };
    let find = |from: usize, pat: &[char]| (from..chars.len().saturating_sub(pat.len() - 1)).find(|&i| chars[i..i + pat.len()] == *pat);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '`' {
            if let Some(end) = find(i + 1, &['`']).filter(|&e| e > i + 1) {
                flush(&mut plain, &mut out);
                out.push(Span::styled(chars[i + 1..end].iter().collect::<String>(), Style::default().fg(th.code)));
                i = end + 1;
                continue;
            }
        } else if c == '*' && chars.get(i + 1) == Some(&'*') {
            if let Some(end) = find(i + 2, &['*', '*']).filter(|&e| e > i + 2) {
                flush(&mut plain, &mut out);
                out.push(Span::styled(chars[i + 2..end].iter().collect::<String>(), base.add_modifier(Modifier::BOLD)));
                i = end + 2;
                continue;
            }
        } else if c == '*' && chars.get(i + 1).is_some_and(|n| !n.is_whitespace() && *n != '*') {
            if let Some(end) = find(i + 1, &['*']).filter(|&e| !chars[e - 1].is_whitespace() && chars.get(e + 1) != Some(&'*')) {
                flush(&mut plain, &mut out);
                out.push(Span::styled(chars[i + 1..end].iter().collect::<String>(), base.add_modifier(Modifier::ITALIC)));
                i = end + 1;
                continue;
            }
        } else if c == '['
            && let Some(close) = find(i + 1, &[']', '('])
            && let Some(end) = find(close + 2, &[')'])
            && close > i + 1
        {
            flush(&mut plain, &mut out);
            out.push(Span::styled(chars[i + 1..close].iter().collect::<String>(), Style::default().fg(th.accent).add_modifier(Modifier::UNDERLINED)));
            i = end + 1;
            continue;
        }
        plain.push(c);
        i += 1;
    }
    flush(&mut plain, &mut out);
    out
}

fn plain_text(text: &str) -> String {
    inline(text, Style::default(), &Theme::mono()).iter().map(|s| s.content.as_ref()).collect()
}

fn table_cells(line: &str) -> Vec<String> {
    line.trim().trim_matches('|').split('|').map(|c| c.trim().to_owned()).collect()
}

fn is_table_row(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|') && t.ends_with('|') && t.len() > 2
}

fn is_table_rule(line: &str) -> bool {
    is_table_row(line) && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

/// A pipe table as aligned columns: bold header, a hairline under it, cells cut to fit `width`.
fn table(rows: &[Vec<String>], th: &Theme, width: usize, margin: &str) -> Vec<Line<'static>> {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let cells: Vec<Vec<String>> = rows.iter().map(|r| (0..cols).map(|i| plain_text(r.get(i).map_or("", String::as_str))).collect()).collect();
    let mut widths: Vec<usize> = (0..cols).map(|i| cells.iter().map(|r| uw(&r[i])).max().unwrap_or(1).max(1)).collect();
    let room = width.saturating_sub(uw(margin));
    while widths.iter().sum::<usize>() + 3 * cols.saturating_sub(1) > room {
        let Some(widest) = (0..cols).max_by_key(|&i| widths[i]).filter(|&i| widths[i] > 6) else { break };
        widths[widest] -= 1;
    }
    let (faint, text) = (Style::default().fg(th.faint), Style::default().fg(th.text));
    let mut out = Vec::new();
    for (n, row) in cells.iter().enumerate() {
        let mut spans = vec![Span::raw(margin.to_owned())];
        for (i, cell) in row.iter().enumerate() {
            let shown = super::truncate(cell, widths[i]);
            let pad = widths[i].saturating_sub(uw(&shown));
            spans.push(Span::styled(shown, if n == 0 { text.add_modifier(Modifier::BOLD) } else { text }));
            if i + 1 < cols {
                spans.push(Span::styled(format!("{} │ ", " ".repeat(pad)), faint));
            }
        }
        out.push(Line::from(spans));
        if n == 0 {
            let rule: Vec<String> = widths.iter().map(|w| "─".repeat(*w)).collect();
            out.push(Line::from(vec![Span::raw(margin.to_owned()), Span::styled(rule.join("─┼─"), faint)]));
        }
    }
    out
}

/// Headings, lists, quotes, tables, fenced code and inline styles, wrapped to `width`.
/// Hierarchy comes from weight and dimness, not from colour.
pub fn markdown(text: &str, th: &Theme, width: usize, margin: &str) -> Vec<Line<'static>> {
    let base = Style::default().fg(th.text);
    let dim = Style::default().fg(th.dim);
    let faint = Style::default().fg(th.faint);
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<Line<'static>> = Vec::new();
    let mut in_code = false;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim_end();
        i += 1;
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            let label = line.trim_start().trim_start_matches('`').trim();
            if in_code && !label.is_empty() {
                out.push(code_row(label, dim, th, width, margin));
            }
            continue;
        }
        if in_code {
            let room = width.saturating_sub(uw(margin) + 2).max(8);
            for part in wrap_hard(&line.replace('\t', "    "), room) {
                out.push(code_row(&part, Style::default().fg(th.text), th, width, margin));
            }
            continue;
        }
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if is_table_row(trimmed) {
            let mut rows = vec![table_cells(trimmed)];
            while i < lines.len() && is_table_row(lines[i]) {
                if !is_table_rule(lines[i]) { rows.push(table_cells(lines[i])); }
                i += 1;
            }
            out.extend(table(&rows, th, width, margin));
        } else if trimmed.is_empty() {
            out.push(Line::from(""));
        } else if trimmed.starts_with('#') {
            let level = trimmed.chars().take_while(|c| *c == '#').count();
            let heading = trimmed.trim_start_matches('#').trim();
            let style = if level <= 2 { base.add_modifier(Modifier::BOLD) } else { dim.add_modifier(Modifier::BOLD) };
            out.extend(wrap_spans(&inline(heading, style, th), width, margin, margin, dim));
        } else if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            let pad = " ".repeat(indent);
            let bullet = if indent >= 2 { "◦" } else { "•" };
            out.extend(wrap_spans(&inline(item, base, th), width, &format!("{margin}{pad}{bullet} "), &format!("{margin}{pad}  "), dim));
        } else if let Some((number, item)) = trimmed.split_once(". ").filter(|(n, _)| !n.is_empty() && n.len() < 4 && n.chars().all(|c| c.is_ascii_digit())) {
            let pad = " ".repeat(indent);
            out.extend(wrap_spans(&inline(item, base, th), width, &format!("{margin}{pad}{number}. "), &format!("{margin}{pad}{}", " ".repeat(number.len() + 2)), dim));
        } else if let Some(quote) = trimmed.strip_prefix("> ") {
            out.extend(wrap_spans(&inline(quote, dim.add_modifier(Modifier::ITALIC), th), width, &format!("{margin}▎ "), &format!("{margin}▎ "), faint));
        } else if trimmed.len() >= 3 && trimmed.chars().all(|c| c == '-' || c == '─') {
            out.push(Line::from(Span::styled(format!("{margin}{}", "─".repeat(width.saturating_sub(uw(margin)).min(60))), faint)));
        } else {
            out.extend(wrap_spans(&inline(line, base, th), width, margin, margin, dim));
        }
    }
    out
}

/// One row of a code block: a tinted band across the width (a bar on the left in `mono`).
fn code_row(text: &str, style: Style, th: &Theme, width: usize, margin: &str) -> Line<'static> {
    let fill = width.saturating_sub(uw(margin) + 2 + uw(text));
    if th.paints() {
        Line::from(vec![Span::raw(margin.to_owned()), Span::styled(format!("  {text}{}", " ".repeat(fill)), style.bg(th.surface))])
    } else {
        Line::from(vec![Span::raw(margin.to_owned()), Span::styled("│ ", Style::default().fg(th.faint)), Span::styled(text.to_owned(), style)])
    }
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
        assert!(text.iter().any(|l| l.trim() == "rust"), "the language label gets its own row: {text:?}");
        assert!(text.iter().any(|l| l.trim_end() == "    let x = 1;"), "{text:?}");
        assert!(text.iter().any(|l| l.contains("use code here")));
        let mono = plain(&markdown("```\nlet x = 1;\n```", &Theme::mono(), 40, ""));
        assert_eq!(mono, vec!["│ let x = 1;"], "mono has no tint, so it gets a bar");
    }

    #[test]
    fn code_bands_fill_the_width_so_the_tint_is_a_clean_block() {
        let th = Theme::dark();
        for row in plain(&markdown("```\nshort\nmuch longer line of code\n```", &th, 30, "  ")) {
            assert_eq!(uw(&row), 30, "{row:?}");
        }
    }

    #[test]
    fn inline_styles_nest_and_unclosed_markers_stay_literal() {
        let th = Theme::dark();
        let text = |s: &str| inline(s, Style::default(), &th).iter().map(|x| x.content.to_string()).collect::<String>();
        assert_eq!(text("a **b** `c` *d* [e](http://x)"), "a b c d e");
        assert_eq!(text("2 * 3 * 4"), "2 * 3 * 4", "spaced stars are arithmetic, not italics");
        assert_eq!(text("snake_case and `open"), "snake_case and `open");
        assert_eq!(text("**never closed"), "**never closed");
        let spans = inline("**b** and *i*", Style::default(), &th);
        assert!(spans[0].style.add_modifier.contains(Modifier::BOLD));
        assert!(spans[2].style.add_modifier.contains(Modifier::ITALIC));
    }

    #[test]
    fn pipe_tables_become_aligned_columns_that_fit() {
        let th = Theme::dark();
        let src = "| file | change |\n|---|---|\n| src/store.rs | hash by content |\n| a | b |";
        let rows = plain(&markdown(src, &th, 60, "  "));
        assert_eq!(rows.len(), 4, "header, rule, two rows: {rows:?}");
        assert!(rows[0].contains("file") && rows[0].contains("│") && rows[1].contains("─┼─"), "{rows:?}");
        let bars = |r: &str| r.chars().position(|c| c == '│');
        assert_eq!(bars(&rows[0]), bars(&rows[2]), "columns line up: {rows:?}");
        let narrow = plain(&markdown("| aaaaaaaaaaaaaaaaaaaa | bbbbbbbbbbbbbbbbbbbbbbb |\n|-|-|\n| x | y |", &th, 24, ""));
        assert!(narrow.iter().all(|r| uw(r) <= 24), "{narrow:?}");
    }
}
