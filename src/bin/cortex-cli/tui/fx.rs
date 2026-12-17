//! Small colour helpers: blending, a soft highlight that travels through "working" text, and
//! elapsed time. Colours only animate on truecolor themes (the mono theme stays still).

use ratatui::style::{Color, Style};
use ratatui::text::Span;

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

/// Text with a soft highlight travelling through it, for "working" states.
pub fn shimmer(text: &str, seconds: f32, base: Color, bright: Color) -> Vec<Span<'static>> {
    let n = text.chars().count().max(1) as f32;
    let at = (seconds * 0.9).fract() * (n + 8.0) - 4.0;
    text.chars().enumerate().map(|(i, ch)| {
        let glow = 1.0 - ((i as f32 - at).abs() / 4.0).min(1.0);
        Span::styled(ch.to_string(), Style::default().fg(lerp(base, bright, glow)))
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
    fn shimmer_keeps_its_text_and_times_format() {
        let text = |spans: &[Span]| spans.iter().map(|s| s.content.as_ref()).collect::<String>();
        assert_eq!(text(&shimmer("working", 0.3, Color::Gray, Color::White)), "working");
        assert_eq!((elapsed(5), elapsed(65)), ("5s".to_owned(), "1m05s".to_owned()));
    }
}
