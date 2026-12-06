//! macOS focus, idle and clipboard capture through CoreGraphics' C API (no new dependencies).
//!
//! The frontmost app is the owner of the first normal-layer window in the on-screen list, which
//! CoreGraphics returns front to back. Window titles need the Screen Recording permission; without
//! it macOS leaves them out and the app name stands in. Idle is the time since the last input
//! event. Nothing here needs Accessibility access or elevation.

use crate::Record;
use crate::ambient::AmbientMoments;
use crate::clipboard_capture::ClipboardDigest;
use crate::source::{Health, Source, SourceResult};
use std::ffi::{c_char, c_void};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFArrayRef = *const c_void;
type CFDictionaryRef = *const c_void;

const ON_SCREEN_ONLY: u32 = 1 << 0;
const EXCLUDE_DESKTOP_ELEMENTS: u32 = 1 << 4;
const CF_NUMBER_SINT32: i32 = 3;
const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const COMBINED_SESSION_STATE: i32 = 0;
const ANY_INPUT_EVENT: u32 = !0;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGWindowOwnerName: CFStringRef;
    static kCGWindowName: CFStringRef;
    static kCGWindowLayer: CFStringRef;
    static kCGWindowOwnerPID: CFStringRef;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CFArrayRef;
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFArrayGetCount(array: CFArrayRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CFArrayRef, index: isize) -> CFTypeRef;
    fn CFDictionaryGetValue(dictionary: CFDictionaryRef, key: CFTypeRef) -> CFTypeRef;
    fn CFNumberGetValue(number: CFTypeRef, kind: i32, value: *mut c_void) -> bool;
    fn CFStringGetLength(string: CFStringRef) -> isize;
    fn CFStringGetCString(string: CFStringRef, buffer: *mut c_char, size: isize, encoding: u32) -> bool;
    fn CFRelease(value: CFTypeRef);
}

fn string(value: CFTypeRef) -> Option<String> {
    if value.is_null() {
        return None;
    }
    // UTF-8 needs at most 4 bytes per UTF-16 unit, plus the terminator.
    let size = unsafe { CFStringGetLength(value) } * 4 + 1;
    let mut buffer = vec![0u8; usize::try_from(size).ok()?];
    let ok = unsafe { CFStringGetCString(value, buffer.as_mut_ptr().cast(), size, CF_STRING_ENCODING_UTF8) };
    if !ok {
        return None;
    }
    let end = buffer.iter().position(|byte| *byte == 0).unwrap_or(buffer.len());
    buffer.truncate(end);
    String::from_utf8(buffer).ok()
}

/// The frontmost app, its window title and its process id, if a normal window is on screen.
fn frontmost() -> Option<(String, String, Option<u32>)> {
    unsafe {
        let windows = CGWindowListCopyWindowInfo(ON_SCREEN_ONLY | EXCLUDE_DESKTOP_ELEMENTS, 0);
        if windows.is_null() {
            return None;
        }
        let mut found = None;
        for index in 0..CFArrayGetCount(windows) {
            let window = CFArrayGetValueAtIndex(windows, index);
            let mut layer = -1i32;
            let layer_value = CFDictionaryGetValue(window, kCGWindowLayer);
            if layer_value.is_null()
                || !CFNumberGetValue(layer_value, CF_NUMBER_SINT32, (&raw mut layer).cast())
                || layer != 0
            {
                continue;
            }
            let Some(app) = string(CFDictionaryGetValue(window, kCGWindowOwnerName)) else { continue };
            if matches!(app.as_str(), "Window Server" | "Dock" | "SystemUIServer" | "Control Center") {
                continue;
            }
            let title = string(CFDictionaryGetValue(window, kCGWindowName)).filter(|title| !title.is_empty());
            let mut pid = 0i32;
            let pid_value = CFDictionaryGetValue(window, kCGWindowOwnerPID);
            let pid = (!pid_value.is_null() && CFNumberGetValue(pid_value, CF_NUMBER_SINT32, (&raw mut pid).cast()))
                .then(|| u32::try_from(pid).ok())
                .flatten();
            found = Some((app.clone(), title.unwrap_or(app), pid));
            break;
        }
        CFRelease(windows);
        found
    }
}

fn idle() -> bool {
    unsafe { CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION_STATE, ANY_INPUT_EVENT) >= 60.0 }
}

#[derive(Default)]
pub struct MacFocus {
    enabled: bool,
    moments: AmbientMoments,
    clipboard: Option<(arboard::Clipboard, ClipboardDigest)>,
    clipboard_enabled: bool,
    previous: Option<(i64, Option<(String, String)>, bool)>,
    games: crate::games::GameWatch,
    triggers: crate::triggers::TriggerEngine,
    captured: u64,
    last_capture: Option<i64>,
}

impl MacFocus {
    pub fn with_clipboard(mut self) -> Self {
        self.clipboard_enabled = true;
        self
    }
}

impl Source for MacFocus {
    fn probe(&self) -> SourceResult<bool> {
        Ok(true)
    }

    fn enable(&mut self) -> SourceResult<()> {
        if self.clipboard_enabled {
            self.clipboard = Some((
                arboard::Clipboard::new()?,
                ClipboardDigest::new().map_err(std::io::Error::other)?,
            ));
        }
        self.enabled = true;
        self.previous = None;
        Ok(())
    }

    fn pause(&mut self) -> SourceResult<()> {
        self.enabled = false;
        self.clipboard = None;
        self.previous = None;
        Ok(())
    }

    fn backfill(&mut self, _: &Record) -> SourceResult<u64> {
        if !self.enabled {
            return Err("macOS focus capture is paused".into());
        }
        Ok(0)
    }

    fn live(&mut self, record: &Record) -> SourceResult<u64> {
        if !self.enabled {
            return Err("macOS focus capture is paused".into());
        }
        if record.source_paused("ambient")? {
            self.previous = None;
            self.moments = AmbientMoments::default();
            std::thread::sleep(Duration::from_secs(1));
            return Ok(0);
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
        let focus = frontmost().filter(|(app, title, _)| crate::ambient::focus_allowed(app, title));
        if let Some((app, _, pid)) = &focus {
            self.games.observe(record, app, *pid)?;
        }
        let focus = focus.map(|(app, title, _)| (app, title));
        let current = (now, focus, idle());
        self.triggers.tick(record, now, current.1.as_ref().map(|(app, title)| (app.as_str(), title.as_str())), current.2)?;
        if let Some((clipboard, digest)) = &mut self.clipboard
            && current.1.is_some()
            && let Ok(text) = clipboard.get_text()
            && let Some(value) = digest.observe(&text)
        {
            self.moments.clipboard(now, value);
            if let Some((app, title)) = &current.1 {
                record.note_copy(now, &text, app, title)?;
            }
        }
        if let Some((start, Some((app, title)), idle)) = self.previous.replace(current) {
            self.moments.focus(start, now.min(start + 2), &app, &title, idle);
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
            enabled: self.enabled,
            captured: self.captured,
            last_capture: self.last_capture,
            detail: Some("macOS focus and idle".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_focus_and_idle_without_crashing() {
        // CI runners have a window server but may have no normal window on screen.
        let focus = super::frontmost();
        if let Some((app, title, _pid)) = focus {
            assert!(!app.is_empty() && !title.is_empty());
        }
        let _ = super::idle();
    }
}
