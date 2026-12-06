use crate::Record;
use crate::ambient::AmbientMoments;
use crate::clipboard_capture::ClipboardDigest;
use crate::screenshot_capture;
use crate::source::{Health, Source, SourceResult};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use x11rb::connection::Connection;
use x11rb::protocol::screensaver::ConnectionExt as _;
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt, Window};
use x11rb::rust_connection::RustConnection;

struct Focus {
    window: Window,
    app: String,
    title: String,
    pid: Option<u32>,
}

struct Desktop {
    connection: RustConnection,
    root: Window,
    active_window: Atom,
    window_name: Atom,
    window_pid: Atom,
}

impl Desktop {
    fn connect() -> SourceResult<Self> {
        let (connection, screen) = x11rb::connect(None)?;
        let root = connection.setup().roots[screen].root;
        let active_window = connection
            .intern_atom(false, b"_NET_ACTIVE_WINDOW")?
            .reply()?
            .atom;
        let window_name = connection
            .intern_atom(false, b"_NET_WM_NAME")?
            .reply()?
            .atom;
        let window_pid = connection
            .intern_atom(false, b"_NET_WM_PID")?
            .reply()?
            .atom;
        Ok(Self {
            connection,
            root,
            active_window,
            window_name,
            window_pid,
        })
    }

    fn focus(&self) -> SourceResult<Option<Focus>> {
        let reply = self
            .connection
            .get_property(false, self.root, self.active_window, AtomEnum::WINDOW, 0, 1)?
            .reply()?;
        let Some(window) = reply
            .value32()
            .and_then(|mut values| values.next())
            .filter(|id| *id != 0)
        else {
            return Ok(None);
        };
        let class = self
            .connection
            .get_property(false, window, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 128)?
            .reply();
        // A window can close between reading its ID and querying its properties.
        let Ok(class) = class else {
            return Ok(None);
        };
        let name = String::from_utf8_lossy(&class.value);
        let Some(app) = name
            .split('\0')
            .filter(|field| !field.is_empty())
            .next_back()
        else {
            return Ok(None);
        };
        let title = self
            .connection
            .get_property(false, window, self.window_name, AtomEnum::ANY, 0, 256)?
            .reply()
            .ok()
            .map(|reply| {
                String::from_utf8_lossy(&reply.value)
                    .trim_matches('\0')
                    .to_owned()
            })
            .unwrap_or_default();
        if !crate::ambient::focus_allowed(app, &title) {
            return Ok(None);
        }
        let pid = self
            .connection
            .get_property(false, window, self.window_pid, AtomEnum::CARDINAL, 0, 1)?
            .reply()
            .ok()
            .and_then(|reply| reply.value32().and_then(|mut values| values.next()));
        Ok(Some(Focus {
            window,
            app: app.to_owned(),
            title,
            pid,
        }))
    }

    fn idle(&self) -> bool {
        self.connection
            .screensaver_query_info(self.root)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|value| value.ms_since_user_input >= 60_000)
    }
}

#[derive(Default)]
pub struct X11Focus {
    desktop: Option<Desktop>,
    moments: AmbientMoments,
    clipboard: Option<(arboard::Clipboard, ClipboardDigest)>,
    clipboard_enabled: bool,
    previous: Option<(i64, Option<Focus>, bool)>,
    games: crate::games::GameWatch,
    triggers: crate::triggers::TriggerEngine,
    screenshots_enabled: bool,
    last_screenshot: Option<i64>,
    captured: u64,
    last_capture: Option<i64>,
}

impl X11Focus {
    pub fn with_clipboard(mut self) -> Self {
        self.clipboard_enabled = true;
        self
    }

    pub fn with_screenshots(mut self) -> Self {
        self.screenshots_enabled = true;
        self
    }
}

impl Source for X11Focus {
    fn probe(&self) -> SourceResult<bool> {
        Ok(
            std::env::var_os("XDG_SESSION_TYPE").as_deref() != Some("wayland".as_ref())
                && Desktop::connect().is_ok(),
        )
    }

    fn enable(&mut self) -> SourceResult<()> {
        if std::env::var_os("XDG_SESSION_TYPE").as_deref() == Some("wayland".as_ref()) {
            return Err("Wayland sessions require a compositor-specific focus source".into());
        }
        let desktop = Desktop::connect()?;
        if self.screenshots_enabled {
            screenshot_capture::check_tools()?;
        }
        if self.clipboard_enabled {
            self.clipboard = Some((
                arboard::Clipboard::new()?,
                ClipboardDigest::new().map_err(std::io::Error::other)?,
            ));
        }
        self.desktop = Some(desktop);
        self.previous = None;
        Ok(())
    }

    fn pause(&mut self) -> SourceResult<()> {
        self.desktop = None;
        self.last_screenshot = None;
        self.clipboard = None;
        self.previous = None;
        Ok(())
    }

    fn backfill(&mut self, _: &Record) -> SourceResult<u64> {
        if self.desktop.is_none() {
            return Err("X11 focus capture is paused".into());
        }
        Ok(0)
    }

    fn live(&mut self, record: &Record) -> SourceResult<u64> {
        let desktop = self.desktop.as_ref().ok_or("X11 focus capture is paused")?;
        if record.source_paused("ambient")? {
            self.previous = None;
            self.moments = AmbientMoments::default();
            std::thread::sleep(Duration::from_secs(1));
            return Ok(0);
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
        let current = (now, desktop.focus()?, desktop.idle());
        self.triggers.tick(record, now, current.1.as_ref().map(|focus| (focus.app.as_str(), focus.title.as_str())), current.2)?;
        let on_battery = crate::ambient::on_battery();
        if !on_battery && let Some((clipboard, digest)) = &mut self.clipboard {
            if let Ok(text) = clipboard.get_text() {
                let changed = digest.observe(&text);
                if current.1.is_some() {
                    if let Some(value) = changed {
                        self.moments.clipboard(now, value);
                        if let Some(focus) = &current.1 {
                            record.note_copy(now, &text, &focus.app, &focus.title)?;
                        }
                    }
                }
            }
        }
        if self.screenshots_enabled
            && !current.2
            && self
                .last_screenshot
                .is_none_or(|last| now.saturating_sub(last) >= if on_battery { 300 } else { 60 })
        {
            if let Some(focus) = &current.1 {
                self.last_screenshot = Some(now);
                if let Some(id) = screenshot_capture::capture_x11(record, focus.window, &focus.title, now)? {
                    self.moments.screenshot(now, id);
                }
            }
        }
        if let Some(focus) = &current.1 {
            self.games.observe(record, &focus.app, focus.pid)?;
        }
        if let Some((start, focus, idle)) = self.previous.replace(current) {
            if let Some(focus) = focus {
                self.moments
                    .focus(start, now.min(start + 2), &focus.app, &focus.title, idle);
            }
        }
        let count = self.moments.flush_before(record, now)? as u64;
        self.captured += count;
        if count > 0 {
            self.last_capture = Some(now);
        }
        std::thread::sleep(Duration::from_secs(1));
        Ok(count)
    }

    fn health(&self) -> Health {
        Health {
            enabled: self.desktop.is_some(),
            captured: self.captured,
            last_capture: self.last_capture,
            detail: Some("X11 focus and idle".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x11rb::protocol::xproto::{CreateWindowAux, PropMode, WindowClass};
    use x11rb::{COPY_FROM_PARENT, wrapper::ConnectionExt as _};

    #[test]
    #[ignore = "requires an isolated Xvfb display with ImageMagick and Tesseract"]
    fn xvfb_focus_clipboard_and_screenshot() {
        assert_eq!(std::env::var("CORTEXOS_XVFB_TEST").as_deref(), Ok("1"));
        let desktop = Desktop::connect().unwrap();
        let connection = &desktop.connection;
        let window = connection.generate_id().unwrap();
        connection
            .create_window(
                COPY_FROM_PARENT as u8,
                window,
                desktop.root,
                0,
                0,
                320,
                180,
                0,
                WindowClass::INPUT_OUTPUT,
                COPY_FROM_PARENT,
                &CreateWindowAux::new().background_pixel(0xffffff),
            )
            .unwrap()
            .check()
            .unwrap();
        connection.map_window(window).unwrap().check().unwrap();
        connection
            .change_property8(
                PropMode::REPLACE,
                window,
                AtomEnum::WM_CLASS,
                AtomEnum::STRING,
                b"fixture\0FixtureEditor\0",
            )
            .unwrap()
            .check()
            .unwrap();
        connection
            .change_property8(
                PropMode::REPLACE,
                window,
                desktop.window_name,
                AtomEnum::STRING,
                b"Generated harbour notes",
            )
            .unwrap()
            .check()
            .unwrap();
        connection
            .change_property32(
                PropMode::REPLACE,
                desktop.root,
                desktop.active_window,
                AtomEnum::WINDOW,
                &[window],
            )
            .unwrap()
            .check()
            .unwrap();

        let mut clipboard = arboard::Clipboard::new().unwrap();
        clipboard.set_text("Generated clipboard fixture").unwrap();
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let mut source = X11Focus::default().with_clipboard().with_screenshots();
        source.enable().unwrap();
        let focus = desktop.focus().unwrap().unwrap();
        assert_eq!(focus.title, "Generated harbour notes");
        assert_eq!(focus.app, "FixtureEditor");
        assert_eq!(focus.window, window);
        source.live(&record).unwrap();
        source.live(&record).unwrap();
        let timestamp = source.previous.as_ref().unwrap().0;
        source
            .moments
            .flush_before(&record, timestamp + 300)
            .unwrap();
        let moment = record.moment_at(timestamp).unwrap().unwrap();
        assert_eq!(moment.dominant_app, "FixtureEditor");
        assert!(moment.had_clipboard_change);
        assert_eq!(moment.screenshot_ids.len(), 1);
        let screenshot = record
            .read(|db| {
                db.query_row(
                    "SELECT image FROM screenshots WHERE id = ?1",
                    [moment.screenshot_ids[0]],
                    |row| row.get::<_, Vec<u8>>(0),
                )
            })
            .unwrap();
        assert!(screenshot.starts_with(b"\x89PNG\r\n\x1a\n"));
        source.pause().unwrap();
        assert!(source.live(&record).is_err());
    }
}
