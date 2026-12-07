//! Windows ambient capture: foreground window and title, idle, clipboard and screenshots, rolled
//! into the same five-minute moments as the Linux sources. No elevation is needed.
//!
//! - Focus comes from a WinEvent hook on EVENT_SYSTEM_FOREGROUND (so a window change is seen the
//!   moment it happens) plus a one-second sample of GetForegroundWindow.
//! - Idle is GetLastInputInfo, 60 seconds without input.
//! - The clipboard is read only when its sequence number changes, only as plain text under 4 KB,
//!   never when the owner marks it ExcludeClipboardContentFromMonitorProcessing (password
//!   managers do), and it is secret-screened before its digest is kept.
//! - Screenshots use PrintWindow on the foreground window every 60 seconds (300 on battery) or on
//!   a window change, and are stored only after OCR secret screening.

use crate::Record;
use crate::ambient::AmbientMoments;
use crate::clipboard_capture::ClipboardDigest;
use crate::screenshot_capture;
use crate::source::{Health, Source, SourceResult};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GetDC, GetDIBits, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromWindow, ReleaseDC, SelectObject,
};
use windows_sys::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows_sys::Win32::System::DataExchange::{
    GetClipboardSequenceNumber, IsClipboardFormatAvailable, RegisterClipboardFormatW,
};
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EVENT_SYSTEM_FOREGROUND, GetClassNameW, GetForegroundWindow, GetMessageW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, MSG, TranslateMessage,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = 2;
const MAX_EDGE: i32 = 1920;

#[derive(Clone)]
pub(crate) struct Focus {
    pub(crate) window: HWND,
    pub(crate) app: String,
    pub(crate) title: String,
    /// Covers its whole monitor (a game, video or presentation): capture backs off.
    fullscreen: bool,
    /// Runs from a game store's install folder.
    game: bool,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(crate) fn foreground() -> Option<Focus> {
    // SAFETY: plain Win32 queries on the current foreground window; buffers are sized from the
    // lengths Windows reports and the process handle is closed before returning.
    unsafe {
        let window = GetForegroundWindow();
        if window.is_null() || IsIconic(window) != 0 {
            return None;
        }
        let length = GetWindowTextLengthW(window).clamp(0, 1024);
        let mut title = vec![0u16; length as usize + 1];
        let copied = GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32);
        let title = String::from_utf16_lossy(&title[..copied.max(0) as usize]);
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, &mut pid);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        let mut app = String::new();
        let mut game = false;
        if !process.is_null() {
            let mut path = vec![0u16; 1024];
            let mut size = path.len() as u32;
            if QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut size) != 0 {
                let path = String::from_utf16_lossy(&path[..size as usize]);
                app = std::path::Path::new(&path)
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default();
                game = crate::games::looks_like_game(&app, Some(&path));
            }
            CloseHandle(process);
        }
        if app.is_empty() || !crate::ambient::focus_allowed(&app, &title) {
            return None;
        }
        let fullscreen = fullscreen(window);
        Some(Focus { window, app, title, fullscreen, game })
    }
}

/// # Safety
/// `window` must be a window handle from GetForegroundWindow.
unsafe fn fullscreen(window: HWND) -> bool {
    // SAFETY: caller-owned structs sized as Windows expects; the class buffer is bounded.
    unsafe {
        let mut class = [0u16; 64];
        let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        if crate::low_load::is_shell_window(&String::from_utf16_lossy(&class[..length])) {
            return false;
        }
        let mut rect: RECT = std::mem::zeroed();
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..std::mem::zeroed() };
        if monitor.is_null() || GetWindowRect(window, &mut rect) == 0 || GetMonitorInfoW(monitor, &mut info) == 0 {
            return false;
        }
        let area = info.rcMonitor;
        crate::low_load::covers_monitor(
            (rect.left, rect.top, rect.right, rect.bottom),
            (area.left, area.top, area.right, area.bottom),
        )
    }
}

fn idle() -> bool {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: GetLastInputInfo fills a caller-owned struct whose size is set above.
    unsafe {
        GetLastInputInfo(&mut info) != 0 && GetTickCount().wrapping_sub(info.dwTime) >= 60_000
    }
}

pub(crate) fn on_battery() -> bool {
    // SAFETY: fills a caller-owned struct.
    unsafe {
        let mut status: SYSTEM_POWER_STATUS = std::mem::zeroed();
        GetSystemPowerStatus(&mut status) != 0 && status.ACLineStatus == 0
    }
}

/// True when the clipboard owner asked monitors to skip this content (password managers do).
fn clipboard_excluded() -> bool {
    // SAFETY: registering a named format is idempotent; IsClipboardFormatAvailable needs no lock.
    unsafe {
        ["ExcludeClipboardContentFromMonitorProcessing", "Clipboard Viewer Ignore"]
            .iter()
            .any(|name| {
                let format = RegisterClipboardFormatW(wide(name).as_ptr());
                format != 0 && IsClipboardFormatAvailable(format) != 0
            })
    }
}

/// Render one window to PNG with PrintWindow, downscaled to at most 1920 px on its long edge.
pub(crate) fn capture_png(window: HWND) -> Option<Vec<u8>> {
    // SAFETY: GDI objects are created, selected, read and released in order on this thread; the
    // DIB buffer is sized from the bitmap header we pass in.
    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        if GetWindowRect(window, &mut rect) == 0 {
            return None;
        }
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        if width <= 0 || height <= 0 || width > 16384 || height > 16384 {
            return None;
        }
        let screen = GetDC(std::ptr::null_mut());
        let memory = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let previous = SelectObject(memory, bitmap);
        let printed = PrintWindow(window, memory, PW_RENDERFULLCONTENT) != 0;
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // top-down rows
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        let rows = GetDIBits(memory, bitmap, 0, height as u32, pixels.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
        SelectObject(memory, previous);
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(std::ptr::null_mut(), screen);
        if !printed || rows != height {
            return None;
        }
        encode_png(&pixels, width as u32, height as u32)
    }
}

/// BGRA rows to an RGB PNG, nearest-neighbour downscaled so the long edge is at most MAX_EDGE.
fn encode_png(bgra: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let scale = (MAX_EDGE as f64 / width.max(height) as f64).min(1.0);
    let (out_w, out_h) = (((width as f64) * scale).max(1.0) as u32, ((height as f64) * scale).max(1.0) as u32);
    let mut rgb = Vec::with_capacity((out_w * out_h * 3) as usize);
    for y in 0..out_h {
        let source_y = ((y as f64 / scale) as u32).min(height - 1);
        for x in 0..out_w {
            let source_x = ((x as f64 / scale) as u32).min(width - 1);
            let at = ((source_y * width + source_x) * 4) as usize;
            rgb.extend_from_slice(&[bgra[at + 2], bgra[at + 1], bgra[at]]);
        }
    }
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, out_w, out_h);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgb).ok()?;
    }
    Some(png)
}

static FOREGROUND_EVENTS: OnceLock<Mutex<Option<Sender<()>>>> = OnceLock::new();

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    if let Some(sender) = FOREGROUND_EVENTS.get().and_then(|slot| slot.lock().ok()).and_then(|slot| slot.clone()) {
        let _ = sender.send(());
    }
}

/// Start the WinEvent hook on its own thread with a message loop, once per process.
fn foreground_events() -> Receiver<()> {
    let (sender, receiver) = mpsc::channel();
    let slot = FOREGROUND_EVENTS.get_or_init(|| Mutex::new(None));
    let first = slot.lock().map(|mut current| current.replace(sender).is_none()).unwrap_or(false);
    if first {
        std::thread::spawn(|| {
            // SAFETY: the hook and the message loop live on this thread for the process lifetime.
            unsafe {
                let hook = SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    std::ptr::null_mut(),
                    Some(on_foreground),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );
                if hook.is_null() {
                    return;
                }
                let mut message: MSG = std::mem::zeroed();
                while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        });
    }
    receiver
}

#[derive(Default)]
pub struct WindowsFocus {
    enabled: bool,
    events: Option<Receiver<()>>,
    moments: AmbientMoments,
    clipboard: Option<(arboard::Clipboard, ClipboardDigest)>,
    clipboard_enabled: bool,
    clipboard_sequence: u32,
    previous: Option<(i64, Option<Focus>, bool)>,
    screenshots_enabled: bool,
    last_screenshot: Option<i64>,
    /// Seconds between samples: 1, or 5 while a full-screen app is in front.
    interval: u64,
    /// Games already noted in the record this run.
    games_noted: std::collections::HashSet<String>,
    triggers: crate::triggers::TriggerEngine,
    captured: u64,
    last_capture: Option<i64>,
}

// HWND is a raw pointer; the source is only ever driven from the thread that created it.
unsafe impl Send for WindowsFocus {}

impl WindowsFocus {
    pub fn with_clipboard(mut self) -> Self {
        self.clipboard_enabled = true;
        self
    }

    pub fn with_screenshots(mut self) -> Self {
        self.screenshots_enabled = true;
        self
    }

    /// The copied text, when the clipboard changed to new plain text while a window had focus.
    fn sample_clipboard(&mut self, now: i64, focused: bool) -> Option<String> {
        let Some((clipboard, digest)) = &mut self.clipboard else {
            return None;
        };
        // SAFETY: a read-only counter.
        let sequence = unsafe { GetClipboardSequenceNumber() };
        if sequence == self.clipboard_sequence {
            return None;
        }
        self.clipboard_sequence = sequence;
        if clipboard_excluded() {
            return None;
        }
        let text = clipboard.get_text().ok()?;
        // ClipboardDigest drops empty, >= 4 KB and secret-looking text.
        let value = digest.observe(&text).filter(|_| focused)?;
        self.moments.clipboard(now, value);
        Some(text)
    }
}

impl Source for WindowsFocus {
    fn probe(&self) -> SourceResult<bool> {
        Ok(true)
    }

    fn enable(&mut self) -> SourceResult<()> {
        // Window rectangles and PrintWindow use physical pixels.
        // SAFETY: process-wide setting; failure (already set) is harmless.
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        if self.screenshots_enabled && !screenshot_capture::ocr_available() {
            return Err("Screenshot capture needs Tesseract OCR on PATH for secret screening".into());
        }
        if self.clipboard_enabled {
            self.clipboard = Some((
                arboard::Clipboard::new()?,
                ClipboardDigest::new().map_err(std::io::Error::other)?,
            ));
            // SAFETY: a read-only counter. Starting from the current value skips what was already there.
            self.clipboard_sequence = unsafe { GetClipboardSequenceNumber() };
        }
        self.events = Some(foreground_events());
        self.previous = None;
        self.enabled = true;
        Ok(())
    }

    fn pause(&mut self) -> SourceResult<()> {
        self.enabled = false;
        self.events = None;
        self.clipboard = None;
        self.previous = None;
        self.last_screenshot = None;
        Ok(())
    }

    fn backfill(&mut self, _: &Record) -> SourceResult<u64> {
        if !self.enabled {
            return Err("Windows focus capture is paused".into());
        }
        Ok(0)
    }

    fn live(&mut self, record: &Record) -> SourceResult<u64> {
        if !self.enabled {
            return Err("Windows focus capture is paused".into());
        }
        if record.source_paused("ambient")? {
            self.previous = None;
            self.moments = AmbientMoments::default();
            std::thread::sleep(Duration::from_secs(1));
            return Ok(0);
        }
        // Wait up to a second (five behind a full-screen app), waking early when the foreground
        // window changes.
        let interval = self.interval.max(1);
        let switched = match self.events.as_ref().map(|events| events.recv_timeout(Duration::from_secs(interval))) {
            Some(Ok(())) => {
                // Collapse a burst of switch events into one sample.
                if let Some(events) = &self.events {
                    while events.try_recv().is_ok() {}
                }
                true
            }
            Some(Err(RecvTimeoutError::Timeout)) | None => false,
            Some(Err(RecvTimeoutError::Disconnected)) => false,
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
        let current = (now, foreground(), idle());
        self.triggers.tick(record, now, current.1.as_ref().map(|focus| (focus.app.as_str(), focus.title.as_str())), current.2)?;
        let battery = on_battery();
        // A full-screen app (usually a game) gets no screenshots and no clipboard reads, and
        // sampling slows to every five seconds. Focus and app time are still kept.
        let fullscreen = current.1.as_ref().is_some_and(|focus| focus.fullscreen);
        if let Some(focus) = current.1.as_ref().filter(|focus| focus.game)
            && self.games_noted.insert(focus.app.clone())
        {
            record.note_game(&focus.app)?;
        }
        self.interval = if fullscreen { 5 } else { 1 };
        // Battery pauses the clipboard and slows screenshots, as on Linux.
        if !battery && !fullscreen {
            if let Some(text) = self.sample_clipboard(now, current.1.is_some())
                && let Some(focus) = current.1.as_ref()
            {
                record.note_copy(now, &text, &focus.app, &focus.title)?;
            }
        }
        let interval = if battery { 300 } else { 60 };
        let due = self.last_screenshot.is_none_or(|last| now.saturating_sub(last) >= interval);
        if self.screenshots_enabled && !fullscreen && !current.2 && (due || (switched && !battery)) {
            if let Some(focus) = &current.1 {
                if !record.source_paused("screenshots")? {
                    self.last_screenshot = Some(now);
                    if let Some(image) = capture_png(focus.window) {
                        if let Some(id) = screenshot_capture::store_screened_png(record, image, now, &focus.title)? {
                            self.moments.screenshot(now, id);
                        }
                    }
                }
            }
        }
        if let Some((start, focus, idle)) = self.previous.replace(current) {
            if let Some(focus) = focus {
                // A sample stands for the interval after it, plus a second of slack.
                self.moments.focus(start, now.min(start + interval as i64 + 1), &focus.app, &focus.title, idle);
            }
        }
        let count = self.moments.flush_before(record, now)? as u64;
        self.captured += count;
        if count > 0 {
            self.last_capture = Some(now);
        }
        Ok(count)
    }

    fn health(&self) -> Health {
        Health {
            enabled: self.enabled,
            captured: self.captured,
            last_capture: self.last_capture,
            detail: Some(if self.interval >= 5 {
                "Windows foreground window; full-screen app in front, so no screenshots or clipboard".into()
            } else {
                "Windows foreground window, idle, clipboard and screenshots".into()
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_encoding_downscales_and_keeps_colour() {
        // 4x2 BGRA: a red pixel then white.
        let mut bgra = Vec::new();
        for index in 0..8 {
            if index == 0 {
                bgra.extend_from_slice(&[0, 0, 255, 255]);
            } else {
                bgra.extend_from_slice(&[255, 255, 255, 255]);
            }
        }
        let png = encode_png(&bgra, 4, 2).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let decoder = png::Decoder::new(std::io::Cursor::new(png));
        let mut reader = decoder.read_info().unwrap();
        let mut buffer = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buffer).unwrap();
        assert_eq!((info.width, info.height), (4, 2));
        assert_eq!(&buffer[..3], &[255, 0, 0]);
    }

    #[test]
    fn focus_rules_skip_password_managers_and_private_windows() {
        assert!(!crate::ambient::focus_allowed("KeePassXC", "Database"));
        assert!(!crate::ambient::focus_allowed("1Password", "Vault"));
        assert!(!crate::ambient::focus_allowed("msedge", "New InPrivate tab - Microsoft Edge"));
        assert!(crate::ambient::focus_allowed("Code", "thesis.md - Visual Studio Code"));
    }

    #[test]
    #[ignore = "needs an interactive desktop session"]
    fn live_desktop_sample() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let mut source = WindowsFocus::default().with_clipboard();
        source.enable().unwrap();
        source.live(&record).unwrap();
        source.live(&record).unwrap();
        assert!(source.previous.is_some());
    }
}
