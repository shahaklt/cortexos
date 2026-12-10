//! Small visual effects: colour blends, a gradient wordmark, a drifting-particle rule and a
//! level meter. Everything here is a pure function of time so it can be tested; the colours only
//! animate on truecolor themes (the mono theme stays still).

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

pub fn rgb(c: Color) -> Option<(u8, u8, u8)> {
    if let Color::Rgb(r, g, b) = c { Some((r, g, b)) } else { None }
}

/// `a` to `b` by `t` in 0..=1. Colours that are not RGB switch at the halfway point.
pub fn lerp(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    match (rgb(a), rgb(b)) {
        (Some((r1, g1, b1)), Some((r2, g2, b2))) => {
            let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
            Color::Rgb(m(r1, r2), m(g1, g2), m(b1, b2))
        }
        _ => if t < 0.5 { a } else { b },
    }
}

/// 0..=1, a smooth swell over time, `speed` cycles per second.
pub fn breathe(seconds: f32, speed: f32) -> f32 {
    ((seconds * speed * std::f32::consts::TAU).sin() + 1.0) / 2.0
}

const GLYPHS: [[&str; 3]; 6] = [
    ["█▀▀", "█  ", "▀▀▀"],
    ["█▀█", "█ █", "▀▀▀"],
    ["█▀▄", "█▀▄", "▀ ▀"],
    ["▀█▀", " █ ", " █ "],
    ["█▀▀", "█▀▀", "▀▀▀"],
    ["█ █", " █ ", "█ █"],
];

pub const LOGO_WIDTH: usize = 6 * 4 - 1;

/// The three rows of the big "cortex" wordmark. A bright band sweeps left to right once per
/// `period` seconds; before `reveal` seconds have passed only part of the word is drawn.
pub fn logo(seconds: f32, base: Color, bright: Color, accent: Color, animate: bool) -> Vec<Line<'static>> {
    let shown = if animate { ((seconds / 0.55).clamp(0.0, 1.0) * LOGO_WIDTH as f32).ceil() as usize } else { LOGO_WIDTH };
    let sweep = if animate { (seconds * 14.0) % 60.0 - 8.0 } else { -99.0 };
    (0..3).map(|row| {
        let mut spans = Vec::new();
        let mut col = 0;
        for (i, glyph) in GLYPHS.iter().enumerate() {
            for ch in glyph[row].chars() {
                let near = 1.0 - ((col as f32 - sweep).abs() / 5.0).min(1.0);
                let fresh = if animate && col < shown && col + 3 >= shown { 1.0 } else { 0.0 };
                let color = lerp(lerp(base, bright, 0.35 + near * 0.65), accent, fresh);
                spans.push(Span::styled(if col < shown { ch.to_string() } else { " ".into() }, Style::default().fg(color).add_modifier(Modifier::BOLD)));
                col += 1;
            }
            if i < 5 { spans.push(Span::raw(" ")); col += 1; }
        }
        Line::from(spans)
    }).collect()
}

/// A hairline of `width` cells with a few coloured dots drifting along it. `grow` (0..=1) draws it in.
pub fn rule(width: usize, seconds: f32, grow: f32, dim: Color, dots: &[Color]) -> Line<'static> {
    let len = (width as f32 * grow.clamp(0.0, 1.0)).round() as usize;
    let mut cells: Vec<(char, Color)> = vec![('─', dim); len];
    if len > 0 {
        for (i, c) in dots.iter().enumerate() {
            let pos = ((seconds * (3.0 + i as f32 * 1.3) + i as f32 * 9.0) as usize) % len;
            cells[pos] = ('•', *c);
        }
    }
    Line::from(cells.into_iter().map(|(ch, c)| Span::styled(ch.to_string(), Style::default().fg(c))).collect::<Vec<_>>())
}

const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// A moving wave of `width` bars, used while agents work.
pub fn wave(width: usize, seconds: f32, low: Color, high: Color) -> Vec<Span<'static>> {
    (0..width).map(|i| {
        let h = ((seconds * 2.6 - i as f32 * 0.55).sin() + 1.0) / 2.0;
        Span::styled(BARS[((h * 7.0).round() as usize).min(7)].to_string(), Style::default().fg(lerp(low, high, h)))
    }).collect()
}

/// Seconds as `1m05s` / `42s`.
pub fn elapsed(secs: u64) -> String {
    if secs >= 60 { format!("{}m{:02}s", secs / 60, secs % 60) } else { format!("{secs}s") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_blend_and_clamp() {
        let (a, b) = (Color::Rgb(0, 0, 0), Color::Rgb(200, 100, 50));
        assert_eq!(lerp(a, b, 0.5), Color::Rgb(100, 50, 25));
        assert_eq!(lerp(a, b, 9.0), b);
        assert_eq!(lerp(Color::White, Color::Black, 0.2), Color::White, "named colours switch, never blend");
    }

    #[test]
    fn the_wordmark_draws_in_and_is_fixed_width() {
        let text = |lines: &[Line]| lines.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect::<String>()).collect::<Vec<_>>();
        let done = text(&logo(9.0, Color::Gray, Color::White, Color::Cyan, true));
        assert_eq!(done.len(), 3);
        assert!(done.iter().all(|r| r.chars().count() == LOGO_WIDTH), "{done:?}");
        assert_eq!(done[0].chars().next(), Some('█'));
        let early = text(&logo(0.05, Color::Gray, Color::White, Color::Cyan, true));
        assert!(early[0].trim_end().chars().count() < 6, "{early:?}");
        assert_eq!(text(&logo(0.0, Color::Gray, Color::White, Color::Cyan, false)), done, "no animation shows it whole");
    }

    #[test]
    fn rule_grows_and_waves_and_times_format() {
        assert_eq!(rule(40, 1.0, 0.5, Color::Gray, &[Color::Red]).spans.len(), 20);
        assert_eq!(rule(40, 1.0, 0.0, Color::Gray, &[Color::Red]).spans.len(), 0);
        assert_eq!(wave(10, 1.0, Color::Gray, Color::White).len(), 10);
        assert!((0.0..=1.0).contains(&breathe(0.37, 1.0)));
        assert_eq!((elapsed(5), elapsed(65)), ("5s".to_owned(), "1m05s".to_owned()));
    }
}
