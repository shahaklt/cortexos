//! On-demand screen text: press a hotkey (Ctrl+Alt+G by default) and the text of the window in
//! front is read and kept. Nothing is read until you press it, so it costs nothing in between.
//!
//! The grab goes through the same checks as screenshots: never from password managers or private
//! browser windows, saved blur regions are pixelated before OCR, text that looks like a password,
//! code or key screen is refused (with a nudge saying why), secrets are masked, and private mode or
//! a discard window stops it. Only the text is kept (no image): in full in `screen_grabs`, and its
//! first 2 KB as a searchable activity entry. A short system sound confirms a grab.
//!
//! OCR is the built-in Windows engine; the hotkey is Windows-only for now.

use crate::Record;
use crate::source::SourceResult;
use rusqlite::params;
use serde::Serialize;

pub const HOTKEY_SETTING: &str = "grab.hotkey";
pub const DEFAULT_HOTKEY: &str = "ctrl+alt+g";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Grab {
    pub id: i64,
    pub at: i64,
    pub app: String,
    pub title: String,
    pub words: usize,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "outcome", content = "detail")]
pub enum GrabOutcome {
    Kept(i64),
    /// Why it wasn't kept, in plain words.
    Refused(String),
}

/// (modifiers, virtual key) for "ctrl+alt+g", "ctrl+shift+f9", "win+alt+t". Needs a modifier.
pub fn parse_hotkey(text: &str) -> Option<(u32, u32)> {
    let (mut modifiers, mut key) = (0u32, None);
    for part in text.to_lowercase().split('+').map(str::trim) {
        match part {
            "ctrl" | "control" => modifiers |= 0x2,
            "alt" => modifiers |= 0x1,
            "shift" => modifiers |= 0x4,
            "win" | "super" | "meta" => modifiers |= 0x8,
            single if single.len() == 1 && single.chars().all(|c| c.is_ascii_alphanumeric()) => {
                key = Some(single.to_ascii_uppercase().as_bytes()[0] as u32);
            }
            function if function.starts_with('f') => {
                let n: u32 = function[1..].parse().ok().filter(|n| (1..=24).contains(n))?;
                key = Some(0x70 + n - 1);
            }
            _ => return None,
        }
    }
    // Shift alone would steal ordinary typing.
    (modifiers & !0x4 != 0).then_some(())?;
    key.map(|key| (modifiers, key))
}

impl Record {
    pub fn grab_hotkey(&self) -> Option<String> {
        match self.setting(HOTKEY_SETTING).ok().flatten() {
            Some(value) if value == "off" => None,
            Some(value) => Some(value),
            None => Some(DEFAULT_HOTKEY.to_owned()),
        }
    }

    pub fn set_grab_hotkey(&self, combo: &str) -> SourceResult<()> {
        if combo != "off" && parse_hotkey(combo).is_none() {
            return Err("Expected something like ctrl+alt+g, ctrl+shift+f9, or off".into());
        }
        self.set_setting(HOTKEY_SETTING, &combo.to_lowercase())
    }

    /// Keeps the text read from a window, after the privacy checks. Never errors for a refusal.
    pub fn store_grab(&self, at: i64, app: &str, title: &str, text: &str) -> SourceResult<GrabOutcome> {
        if !crate::ambient::focus_allowed(app, title) {
            return Ok(GrabOutcome::Refused("Password managers and private windows are never read.".into()));
        }
        if crate::screenshot_capture::looks_sensitive(text) {
            return Ok(GrabOutcome::Refused("It looked like a password, code or key screen, so nothing was kept.".into()));
        }
        let text = crate::secret_screen::mask(text.trim()).into_owned();
        let words = text.split_whitespace().count();
        if words < 3 {
            return Ok(GrabOutcome::Refused("No readable text in that window.".into()));
        }
        let id = {
            let mut writer = self.writer.lock().unwrap();
            let transaction = writer.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if crate::source::capture_paused(&transaction)? || crate::source::capture_discarded(&transaction, at)? {
                return Ok(GrabOutcome::Refused("Private mode is on.".into()));
            }
            let id: i64 = transaction.query_row(
                "INSERT INTO screen_grabs (at, app, title, text) VALUES (?1, ?2, ?3, ?4) RETURNING id",
                params![at, app, title, text],
                |row| row.get(0),
            )?;
            transaction.commit()?;
            id
        };
        let reference = format!("grab:{id}");
        let content = format!("{title}\n\n{text}");
        self.import(&[crate::Entry {
            source: "grab",
            source_ref: &reference,
            kind: "screen-grab",
            default_tier: crate::Tier::Activity,
            attribution: crate::Attribution::default(),
            occurred_at: at,
            content: &content,
        }])?;
        Ok(GrabOutcome::Kept(id))
    }

    /// Grabs, newest first, optionally only those containing all of `words` (case-insensitive).
    pub fn screen_grabs(&self, since: i64, words: &str, limit: u32) -> SourceResult<Vec<Grab>> {
        let wanted: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        let grabs: Vec<Grab> = self.read(|db| {
            let mut statement = db.prepare("SELECT id, at, app, title, text FROM screen_grabs WHERE at >= ?1 ORDER BY at DESC, id DESC")?;
            statement
                .query_map([since], |row| {
                    let text: String = row.get(4)?;
                    Ok(Grab { id: row.get(0)?, at: row.get(1)?, app: row.get(2)?, title: row.get(3)?, words: text.split_whitespace().count(), text })
                })?
                .collect()
        })?;
        Ok(grabs
            .into_iter()
            .filter(|grab| {
                let haystack = format!("{}\n{}", grab.title, grab.text).to_lowercase();
                wanted.iter().all(|word| haystack.contains(word.as_str()))
            })
            .take(limit as usize)
            .collect())
    }
}

/// Grabs the window in front now: capture, blur, OCR, checks, keep. Windows only.
#[cfg(windows)]
pub fn grab_foreground(record: &Record, at: i64) -> SourceResult<GrabOutcome> {
    let Some(focus) = crate::windows_capture::foreground() else {
        return Ok(GrabOutcome::Refused("No window in front, or it's one cortexOS never reads.".into()));
    };
    let Some(image) = crate::windows_capture::capture_png(focus.window) else {
        return Ok(GrabOutcome::Refused("That window couldn't be captured.".into()));
    };
    let regions = record.blur_regions_for(&focus.title)?;
    let Some(image) = crate::region_blur::apply(&image, &regions) else {
        return Ok(GrabOutcome::Refused("That window couldn't be captured.".into()));
    };
    let Some(text) = crate::windows_ocr::recognise_png(&image) else {
        return Ok(GrabOutcome::Refused("Windows has no text recognition for your languages.".into()));
    };
    record.store_grab(at, &focus.app, &focus.title, &text)
}

/// Listens for the hotkey for the life of the process (the background recorder runs this).
#[cfg(windows)]
pub fn hotkey_loop(record: &Record) {
    use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MB_ICONEXCLAMATION, MB_OK, MSG, WM_HOTKEY};

    let Some(combo) = record.grab_hotkey() else {
        return;
    };
    let Some((modifiers, key)) = parse_hotkey(&combo) else {
        eprintln!("Screen grab: can't read hotkey {combo}");
        return;
    };
    // SAFETY: the hotkey belongs to this thread's message queue (no window); the loop below is
    // the only consumer and lives as long as the process.
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if RegisterHotKey(std::ptr::null_mut(), 1, modifiers | MOD_NOREPEAT, key) == 0 {
            eprintln!("Screen grab: {combo} is taken by another app; choose another with cortexos grab hotkey <keys>");
            return;
        }
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            if message.message != WM_HOTKEY {
                continue;
            }
            let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default();
            match grab_foreground(record, at) {
                Ok(GrabOutcome::Kept(_)) => {
                    MessageBeep(MB_OK);
                }
                Ok(GrabOutcome::Refused(why)) => {
                    MessageBeep(MB_ICONEXCLAMATION);
                    let _ = record.add_nudge(at, None, "Screen text not kept", &[why]);
                }
                Err(error) => {
                    MessageBeep(MB_ICONEXCLAMATION);
                    eprintln!("Screen grab: {error}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hotkeys() {
        assert_eq!(parse_hotkey("ctrl+alt+g"), Some((0x3, b'G' as u32)));
        assert_eq!(parse_hotkey("Ctrl + Shift + F9"), Some((0x6, 0x78)));
        assert_eq!(parse_hotkey("win+alt+1"), Some((0x9, b'1' as u32)));
        assert_eq!(parse_hotkey("shift+g"), None, "shift alone is typing");
        assert_eq!(parse_hotkey("g"), None);
        assert_eq!(parse_hotkey("ctrl+alt+f25"), None);
        assert_eq!(parse_hotkey("ctrl+alt+enter"), None);
    }

    #[test]
    fn keeps_screened_text_and_refuses_the_rest() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        assert_eq!(record.grab_hotkey().as_deref(), Some(DEFAULT_HOTKEY));
        assert!(record.set_grab_hotkey("shift+x").is_err());
        record.set_grab_hotkey("off").unwrap();
        assert_eq!(record.grab_hotkey(), None);

        let at = 1_800_000_000;
        let kept = record.store_grab(at, "WINWORD", "Thesis draft - Word", "Chapter two argues that ferry timetables drift with the tides.").unwrap();
        let GrabOutcome::Kept(id) = kept else { panic!("{kept:?}") };
        assert!(matches!(record.store_grab(at, "KeePassXC", "Vault", "lots of words here to read").unwrap(), GrabOutcome::Refused(_)));
        assert!(matches!(record.store_grab(at, "chrome", "Sign in", "Enter your password to continue please").unwrap(), GrabOutcome::Refused(_)));
        assert!(matches!(record.store_grab(at, "notepad", "x", "hi").unwrap(), GrabOutcome::Refused(_)));
        let masked = record.store_grab(at + 1, "notepad", "keys.txt", "my token is ghp_abcdefghijklmnopqrstuvwxyz0123456789 ok then").unwrap();
        if let GrabOutcome::Kept(masked) = masked {
            let grab = record.screen_grabs(0, "", 10).unwrap().into_iter().find(|grab| grab.id == masked).unwrap();
            assert!(!grab.text.contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"), "secrets are masked");
        }

        let found = record.screen_grabs(0, "FERRY tides", 10).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, id);
        assert_eq!(found[0].app, "WINWORD");
        assert!(!record.search("timetables", 10).unwrap().is_empty(), "searchable as an entry");

        record.set_capture_paused(true).unwrap();
        assert!(matches!(record.store_grab(at + 2, "notepad", "notes", "some more words to keep here").unwrap(), GrabOutcome::Refused(_)));
    }
}
