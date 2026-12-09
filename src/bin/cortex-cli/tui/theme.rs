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
    pub fn dark() -> Theme {
        Theme {
            name: "dark", accent: Color::Rgb(138, 180, 248), ok: Color::Rgb(134, 214, 157), warn: Color::Rgb(240, 198, 116),
            bad: Color::Rgb(240, 128, 128), info: Color::Rgb(125, 207, 218), dim: Color::Rgb(112, 120, 134), text: Color::Rgb(214, 219, 228),
            sel: Color::Rgb(38, 46, 62), code: Color::Rgb(199, 160, 235),
            models: [Color::Rgb(138, 180, 248), Color::Rgb(134, 214, 157), Color::Rgb(240, 198, 116), Color::Rgb(199, 160, 235), Color::Rgb(125, 207, 218), Color::Rgb(240, 150, 120)],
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
        match level { 1 => self.ok, 2 => self.accent, 3 => self.warn, _ => self.bad }
    }
    pub fn kind(&self, kind: &str) -> Color {
        match kind {
            "read" | "agent" => self.accent,
            "search" => self.code,
            "web" => self.info,
            "shell" | "memory" | "cache" => self.ok,
            "edit" => self.warn,
            _ => self.dim,
        }
    }
}
