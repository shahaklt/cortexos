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

/// Colour along a list of stops, `t` from 0 to 1.
pub fn gradient(stops: &[Color], t: f32) -> Color {
    if stops.len() < 2 { return stops.first().copied().unwrap_or(Color::Reset); }
    let x = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
    let i = (x.floor() as usize).min(stops.len() - 2);
    lerp(stops[i], stops[i + 1], x - i as f32)
}

const BIG: [&str; 6] = [
    " ██████╗ ██████╗ ██████╗ ████████╗███████╗██╗  ██╗",
    "██╔════╝██╔═══██╗██╔══██╗╚══██╔══╝██╔════╝╚██╗██╔╝",
    "██║     ██║   ██║██████╔╝   ██║   █████╗   ╚███╔╝ ",
    "██║     ██║   ██║██╔══██╗   ██║   ██╔══╝   ██╔██╗ ",
    "╚██████╗╚██████╔╝██║  ██║   ██║   ███████╗██╔╝ ██╗",
    " ╚═════╝ ╚═════╝ ╚═╝  ╚═╝   ╚═╝   ╚══════╝╚═╝  ╚═╝",
];
const SMALL: [&str; 3] = [
    "░█▀▀░█▀█░█▀▄░▀█▀░█▀▀░█░█",
    "░█░░░█░█░█▀▄░░█░░█▀▀░▄▀▄",
    "░▀▀▀░▀▀▀░▀░▀░░▀░░▀▀▀░▀░▀",
];
pub const LOGO_WIDTH: usize = 50;
pub const SMALL_WIDTH: usize = 24;

/// The logo in `pop`, with one bright band sweeping across while `animate` is on and the shape
/// drawn in from the left first. Narrow windows get the three-row cut.
pub fn logo(seconds: f32, pop: Color, shine: Color, animate: bool, small: bool) -> Vec<Line<'static>> {
    let rows: Vec<&str> = if small { SMALL.to_vec() } else { BIG.to_vec() };
    let width = if small { SMALL_WIDTH } else { LOGO_WIDTH };
    let shown = if animate { ((seconds / 0.8).clamp(0.0, 1.0) * width as f32).ceil() as usize } else { width };
    let sweep = if animate { (seconds - 0.5) * 34.0 - 10.0 } else { -99.0 };
    let mut lines: Vec<Line<'static>> = rows.iter().enumerate().map(|(row, text)| {
        Line::from(text.chars().enumerate().map(|(col, ch)| {
            if col >= shown || ch == ' ' { return Span::raw(" "); }
            let glow = 1.0 - (((col as f32 + row as f32 * 1.5) - sweep).abs() / 6.0).min(1.0);
            // The letters are the face (white); the figlet's shading characters are the shadow (the pop colour).
            let colour = if matches!(ch, '█' | '▀' | '▄' | '▌' | '▐') { lerp(shine, pop, glow * 0.9) } else { lerp(lerp(pop, Color::Black, 0.35), pop, 0.6 + glow * 0.4) };
            Span::styled(ch.to_string(), Style::default().fg(colour))
        }).collect::<Vec<_>>())
    }).collect();
    // A thin scan line under the word: a short bright segment keeps travelling along it.
    let head = if animate { ((seconds * 26.0) as usize) % (width + 12) } else { 0 };
    lines.push(Line::from((0..width).map(|col| {
        let on = if animate { col + 12 > head && col <= head } else { col < 12 };
        if on { Span::styled("━", Style::default().fg(pop)) } else { Span::styled("─", Style::default().fg(lerp(pop, Color::Black, 0.8))) }
    }).collect::<Vec<_>>()));
    lines
}

/// The wordmark: "cortex" in the brand gradient. The colours drift slowly while `animate` is on and
/// the letters arrive one by one at the start.
pub fn wordmark(seconds: f32, brand: &[Color; 4], animate: bool) -> Vec<Span<'static>> {
    let word: Vec<char> = "cortex".chars().collect();
    let visible = if animate { (seconds / 0.09) as usize } else { word.len() };
    word.iter().enumerate().map(|(i, ch)| {
        if i >= visible { return Span::raw(" "); }
        let phase = if animate { (seconds * 0.22).fract() } else { 0.0 };
        let pos = (i as f32 / word.len() as f32 + phase).fract();
        // Ping-pong so the gradient never jumps from pink back to teal.
        let t = if pos < 0.5 { pos * 2.0 } else { (1.0 - pos) * 2.0 };
        Span::styled(ch.to_string(), Style::default().fg(gradient(brand, t)).add_modifier(Modifier::BOLD))
    }).collect()
}

/// Text with a soft highlight travelling through it, for "working" states.
pub fn shimmer(text: &str, seconds: f32, base: Color, bright: Color) -> Vec<Span<'static>> {
    let n = text.chars().count().max(1) as f32;
    let at = (seconds * 0.9).fract() * (n + 8.0) - 4.0;
    text.chars().enumerate().map(|(i, ch)| {
        let glow = 1.0 - ((i as f32 - at).abs() / 4.0).min(1.0);
        Span::styled(ch.to_string(), Style::default().fg(lerp(base, bright, glow)))
    }).collect()
}

/// Text with the brand gradient across it.
pub fn gradient_text(text: &str, brand: &[Color; 4], bold: bool) -> Vec<Span<'static>> {
    let n = text.chars().count().max(1);
    text.chars().enumerate().map(|(i, ch)| {
        let mut st = Style::default().fg(gradient(brand, i as f32 / n as f32));
        if bold { st = st.add_modifier(Modifier::BOLD); }
        Span::styled(ch.to_string(), st)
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
    fn the_logo_draws_in_and_keeps_its_width() {
        let text = |lines: &[Line]| lines.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect::<String>()).collect::<Vec<_>>();
        let done = text(&logo(9.0, Color::Cyan, Color::White, true, false));
        assert_eq!(done.len(), 7);
        assert!(done.iter().all(|r| r.chars().count() == LOGO_WIDTH), "{done:?}");
        assert!(text(&logo(0.1, Color::Cyan, Color::White, true, false))[0].trim().chars().count() < 10);
        assert_eq!(text(&logo(0.0, Color::Cyan, Color::White, false, false))[..6], done[..6], "the letters match; only the scan line moves");
        let small = text(&logo(9.0, Color::Cyan, Color::White, true, true));
        assert!(small.len() == 4 && small.iter().all(|r| r.chars().count() == SMALL_WIDTH));
    }

    #[test]
    fn the_wordmark_arrives_letter_by_letter_and_gradients_hit_their_ends() {
        let brand = [Color::Rgb(0, 255, 255), Color::Rgb(0, 0, 255), Color::Rgb(255, 0, 255), Color::Rgb(255, 0, 0)];
        let text = |spans: &[Span]| spans.iter().map(|s| s.content.as_ref()).collect::<String>();
        assert_eq!(text(&wordmark(5.0, &brand, true)), "cortex");
        assert_eq!(text(&wordmark(0.2, &brand, true)).trim(), "co");
        assert_eq!((gradient(&brand, 0.0), gradient(&brand, 1.0)), (brand[0], brand[3]));
        assert_eq!(text(&shimmer("working", 0.3, Color::Gray, Color::White)), "working");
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
