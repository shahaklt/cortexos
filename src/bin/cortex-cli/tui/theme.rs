use ratatui::style::Color;

#[derive(Clone, Copy)]
pub struct Theme {
    pub name: &'static str,
    pub accent: Color,
    pub ok: Color,
    pub warn: Color,
    pub bad: Color,
    pub info: Color,
    pub dim: Color,
    pub text: Color,
    pub sel: Color,
    pub code: Color,
    /// One colour per model, in config order, so a model looks the same everywhere.
    pub models: [Color; 6],
}

impl Theme {
    /// mindcorpus.org: pure black, white type, hairline rules, colour only as particle dots.
    pub fn dark() -> Theme {
        let c = |r, g, b| Color::Rgb(r, g, b);
        Theme {
            name: "dark", accent: c(255, 255, 255), ok: c(124, 255, 107), warn: c(255, 225, 77),
            bad: c(255, 90, 95), info: c(46, 230, 214), dim: c(120, 120, 120), text: c(236, 236, 236),
            sel: c(34, 34, 34), code: c(155, 123, 255),
            models: [c(255, 159, 28), c(124, 255, 107), c(46, 230, 214), c(77, 163, 255), c(155, 123, 255), c(255, 107, 214)],
        }
    }
    pub fn light() -> Theme {
        Theme {
            name: "light", accent: Color::Rgb(36, 98, 214), ok: Color::Rgb(24, 140, 70), warn: Color::Rgb(176, 112, 0),
            bad: Color::Rgb(200, 40, 40), info: Color::Rgb(0, 130, 150), dim: Color::Rgb(120, 128, 140), text: Color::Rgb(40, 44, 52),
            sel: Color::Rgb(222, 228, 240), code: Color::Rgb(150, 60, 150),
            models: [Color::Rgb(36, 98, 214), Color::Rgb(24, 140, 70), Color::Rgb(176, 112, 0), Color::Rgb(150, 60, 150), Color::Rgb(0, 130, 150), Color::Rgb(200, 90, 40)],
        }
    }
    pub fn mono() -> Theme {
        Theme {
            name: "mono", accent: Color::White, ok: Color::White, warn: Color::White, bad: Color::White, info: Color::White,
            dim: Color::DarkGray, text: Color::Reset, sel: Color::DarkGray, code: Color::Gray, models: [Color::White; 6],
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
}
