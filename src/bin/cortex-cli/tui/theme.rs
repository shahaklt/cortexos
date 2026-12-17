//! Colours. One accent, a neutral ramp for hierarchy (text, dim, faint) and three depth layers
//! instead of borders. Everything is picked so body text clears 7:1 on the page colour and dim
//! text clears 4.5:1; `mono` uses no colour at all and leans on bold, dim and reverse video.

use ratatui::style::Color;

#[derive(Clone, Copy)]
pub struct Theme {
    pub name: &'static str,
    /// The only hue: prompt glyph, selection, running state, links.
    pub accent: Color,
    pub ok: Color,
    pub warn: Color,
    pub bad: Color,
    pub info: Color,
    /// Secondary text.
    pub dim: Color,
    /// Hairlines and the quietest labels.
    pub faint: Color,
    pub text: Color,
    pub sel: Color,
    pub code: Color,
    /// Three depth layers instead of borders: page, panels, overlays.
    pub bg: Color,
    pub surface: Color,
    pub overlay: Color,
    /// One colour per model, in config order, so a model looks the same everywhere.
    pub models: [Color; 6],
}

fn c(r: u8, g: u8, b: u8) -> Color {
    Color::Rgb(r, g, b)
}

impl Theme {
    pub fn dark() -> Theme {
        Theme {
            name: "dark", accent: c(130, 170, 255), ok: c(126, 205, 146), warn: c(232, 192, 104),
            bad: c(244, 112, 124), info: c(112, 204, 200), dim: c(138, 141, 150), faint: c(54, 56, 62), text: c(228, 230, 234),
            sel: c(32, 38, 52), code: c(224, 192, 142),
            bg: c(11, 12, 14), surface: c(20, 21, 25), overlay: c(26, 28, 33),
            models: [c(240, 160, 80), c(130, 214, 120), c(96, 208, 200), c(120, 170, 250), c(176, 150, 250), c(240, 130, 200)],
        }
    }
    pub fn light() -> Theme {
        Theme {
            name: "light", accent: c(36, 92, 214), ok: c(26, 126, 64), warn: c(150, 96, 0),
            bad: c(196, 38, 48), info: c(0, 118, 138), dim: c(88, 94, 108), faint: c(214, 218, 226), text: c(28, 30, 36),
            sel: c(222, 232, 250), code: c(140, 76, 18),
            bg: c(252, 252, 253), surface: c(240, 243, 248), overlay: c(232, 236, 244),
            models: [c(36, 98, 214), c(26, 126, 64), c(150, 96, 0), c(140, 56, 140), c(0, 118, 138), c(196, 84, 36)],
        }
    }
    pub fn mono() -> Theme {
        Theme {
            name: "mono", accent: Color::White, ok: Color::White, warn: Color::White, bad: Color::White, info: Color::White,
            dim: Color::DarkGray, faint: Color::DarkGray, text: Color::Reset, sel: Color::DarkGray, code: Color::Gray, models: [Color::White; 6],
            bg: Color::Reset, surface: Color::Reset, overlay: Color::Reset,
        }
    }
    pub fn named(name: &str) -> Option<Theme> {
        match name {
            "dark" => Some(Theme::dark()),
            "light" => Some(Theme::light()),
            "mono" => Some(Theme::mono()),
            _ => None,
        }
    }

    /// The theme to start in: `NO_COLOR` (or a dumb terminal) means mono, `CORTEX_THEME` picks one,
    /// `COLORFGBG` (set by many terminals) says whether the background is light, otherwise dark.
    pub fn detect() -> Theme {
        let var = |name: &str| std::env::var(name).ok();
        Theme::pick(var("NO_COLOR").as_deref(), var("TERM").as_deref(), var("CORTEX_THEME").as_deref(), var("COLORFGBG").as_deref())
    }

    pub fn pick(no_color: Option<&str>, term: Option<&str>, forced: Option<&str>, fgbg: Option<&str>) -> Theme {
        if no_color.is_some_and(|v| !v.is_empty()) || term == Some("dumb") {
            return Theme::mono();
        }
        if let Some(theme) = forced.and_then(Theme::named) {
            return theme;
        }
        let light = fgbg.and_then(|v| v.rsplit(';').next()).and_then(|v| v.parse::<u8>().ok()).is_some_and(|bg| bg == 7 || bg >= 9);
        if light { Theme::light() } else { Theme::dark() }
    }

    pub fn level(&self, level: u8) -> Color {
        match level { 1 => self.info, 2 => self.ok, 3 => self.warn, _ => self.bad }
    }
    pub fn kind(&self, kind: &str) -> Color {
        match kind {
            "read" | "agent" => self.models[3],
            "search" => self.code,
            "web" => self.info,
            "shell" | "memory" | "cache" => self.ok,
            "edit" => self.warn,
            _ => self.dim,
        }
    }
    /// True when the theme paints its own page colour.
    pub fn paints(&self) -> bool {
        self.bg != Color::Reset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(c: Color) -> f64 {
        let Color::Rgb(r, g, b) = c else { return 0.0 };
        let f = |v: u8| { let v = v as f64 / 255.0; if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } };
        0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
    }
    fn ratio(a: Color, b: Color) -> f64 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn text_has_real_contrast_in_both_themes() {
        for theme in [Theme::dark(), Theme::light()] {
            for layer in [theme.bg, theme.surface, theme.overlay] {
                assert!(ratio(theme.text, layer) >= 7.0, "{} text on {layer:?}", theme.name);
                assert!(ratio(theme.dim, layer) >= 4.5, "{} dim on {layer:?}: {:.2}", theme.name, ratio(theme.dim, layer));
                assert!(ratio(theme.accent, layer) >= 4.5, "{} accent on {layer:?}", theme.name);
                assert!(ratio(theme.code, layer) >= 4.5, "{} code on {layer:?}", theme.name);
            }
        }
    }

    #[test]
    fn no_color_and_terminal_hints_pick_the_theme() {
        assert_eq!(Theme::pick(Some("1"), None, None, None).name, "mono");
        assert_eq!(Theme::pick(None, Some("dumb"), None, None).name, "mono");
        assert_eq!(Theme::pick(Some(""), None, None, None).name, "dark", "an empty NO_COLOR does not count");
        assert_eq!(Theme::pick(None, None, Some("light"), Some("15;0")).name, "light", "the override wins");
        assert_eq!(Theme::pick(None, None, None, Some("0;15")).name, "light");
        assert_eq!(Theme::pick(None, None, None, Some("15;0")).name, "dark");
        assert_eq!(Theme::pick(None, None, None, None).name, "dark");
    }
}
