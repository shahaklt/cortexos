//! Game sessions: which games were played, when and for how long, on every linked device.
//!
//! A game is an app that ran from a game store's install folder (Steam, Epic, Riot, Xbox, GOG,
//! EA, Ubisoft, Battle.net, or a `Games` folder), or a Steam window class on Linux
//! (`steam_app_<id>`). Capture notes detected games in `app_kinds`; the user can mark any app as a
//! game or not, and their choice always wins. Sessions come from the five-minute moments, so they
//! cost nothing extra to record and need no screen capture.

use crate::Record;
use rusqlite::{Result, params};
use std::collections::BTreeMap;

/// Moments this far apart (a short break, a loading screen) still belong to one session.
const SESSION_GAP: i64 = 600;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct GameSession {
    pub app: String,
    /// The linked device it was played on; None for this device.
    pub device: Option<String>,
    pub start: i64,
    pub end: i64,
    /// Active foreground seconds within the session.
    pub seconds: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct GameSummary {
    pub sessions: Vec<GameSession>,
    /// Total seconds per game, most played first.
    pub games: Vec<(String, i64)>,
    pub total_seconds: i64,
    pub longest_session_seconds: i64,
}

/// Whether an executable path (or a window class) looks like a game.
pub fn looks_like_game(app: &str, path: Option<&str>) -> bool {
    if app.to_ascii_lowercase().starts_with("steam_app_") {
        return true;
    }
    let Some(path) = path else { return false };
    let path = path.to_ascii_lowercase().replace('\\', "/");
    [
        "/steamapps/common/",
        "/epic games/",
        "/riot games/",
        "/xboxgames/",
        "/gog galaxy/games/",
        "/gog games/",
        "/ea games/",
        "/ubisoft game launcher/games/",
        "/battle.net/",
        "/games/",
    ]
    .iter()
    .any(|folder| path.contains(folder))
        // Launchers and their helpers live in those folders too; they aren't games.
        && ![
            "/steam.exe", "/steamwebhelper", "/epicgameslauncher", "/riotclientservices",
            "/riot client/", "/battle.net.exe", "/battle.net launcher", "/crashreport", "/unitycrashhandler",
        ]
        .iter()
        .any(|helper| path.contains(helper))
}

/// The executable a process runs from, where the platform can tell without elevation.
pub fn executable_path(pid: u32) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_link(format!("/proc/{pid}/exe")).ok().map(|path| path.display().to_string())
    }
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn proc_pidpath(pid: i32, buffer: *mut std::ffi::c_void, size: u32) -> i32;
        }
        let mut buffer = vec![0u8; 4096];
        let length = unsafe { proc_pidpath(i32::try_from(pid).ok()?, buffer.as_mut_ptr().cast(), 4096) };
        (length > 0).then(|| String::from_utf8_lossy(&buffer[..length as usize]).into_owned())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        None
    }
}

/// Notes each focused app as a game at most once per run, so the check costs one path lookup per
/// app, not one per sample. Used by the Linux and macOS focus loops; Windows checks the path it
/// already reads for every focus change.
#[derive(Default)]
pub struct GameWatch {
    checked: std::collections::HashSet<String>,
}

impl GameWatch {
    pub fn observe(&mut self, record: &Record, app: &str, pid: Option<u32>) -> Result<()> {
        if self.checked.len() < 4096 && self.checked.insert(app.to_owned()) {
            let path = pid.and_then(executable_path);
            if looks_like_game(app, path.as_deref()) {
                record.note_game(app)?;
            }
        }
        Ok(())
    }
}

impl Record {
    /// Remembers an app capture saw running from a game folder. A choice the user made wins.
    pub fn note_game(&self, app: &str) -> Result<()> {
        self.writer
            .lock()
            .unwrap()
            .execute("INSERT OR IGNORE INTO app_kinds (app, kind, detected) VALUES (?1, 'game', 1)", [app])?;
        Ok(())
    }

    /// Marks an app as a game or not a game (`kind` None clears the user's choice).
    pub fn set_app_kind(&self, app: &str, kind: Option<&str>) -> Result<()> {
        let writer = self.writer.lock().unwrap();
        match kind {
            Some(kind) => writer.execute(
                "INSERT INTO app_kinds (app, kind, detected) VALUES (?1, ?2, 0)
                 ON CONFLICT(app) DO UPDATE SET kind = excluded.kind, detected = 0",
                params![app, kind],
            )?,
            None => writer.execute("DELETE FROM app_kinds WHERE app = ?1", [app])?,
        };
        Ok(())
    }

    /// Game sessions between `start` and `end`, oldest first, with per-game totals.
    pub fn game_sessions(&self, start: i64, end: i64) -> Result<GameSummary> {
        let rows: Vec<(String, Option<String>, i64, i64)> = self.read(|db| {
            let mut statement = db.prepare_cached(
                "WITH usage(app, device, seconds, at) AS (
                     SELECT a.app, NULL, a.seconds, a.moment_start FROM moment_apps a
                     WHERE a.moment_start >= ?1 AND a.moment_start < ?2
                     UNION ALL
                     SELECT m.dominant_app, NULL, 300 - m.idle_seconds, m.start FROM moments m
                     WHERE m.start >= ?1 AND m.start < ?2 AND m.idle_seconds < 300 AND m.dominant_app != ''
                       AND NOT EXISTS (SELECT 1 FROM moment_apps a WHERE a.moment_start = m.start)
                     UNION ALL
                     SELECT j.value ->> 0, d.device, j.value ->> 1, d.start FROM device_moments d, json_each(d.apps_json) j
                     WHERE d.start >= ?1 AND d.start < ?2
                 )
                 SELECT u.app, u.device, u.seconds, u.at FROM usage u
                 LEFT JOIN app_kinds k ON k.app = u.app
                 WHERE u.seconds > 0
                   AND (k.kind = 'game' OR (k.kind IS NULL AND lower(u.app) LIKE 'steam\\_app\\_%' ESCAPE '\\'))
                 ORDER BY u.device, u.app, u.at",
            )?;
            statement
                .query_map(params![start, end], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?
                .collect()
        })?;
        let mut sessions: Vec<GameSession> = Vec::new();
        for (app, device, seconds, at) in rows {
            match sessions.last_mut() {
                Some(last) if last.app == app && last.device == device && at - last.end <= SESSION_GAP => {
                    last.end = at + 300;
                    last.seconds += seconds;
                }
                _ => sessions.push(GameSession { app, device, start: at, end: at + 300, seconds }),
            }
        }
        sessions.sort_by_key(|session| (session.start, session.app.clone()));
        let mut totals: BTreeMap<String, i64> = BTreeMap::new();
        for session in &sessions {
            *totals.entry(session.app.clone()).or_default() += session.seconds;
        }
        let mut games: Vec<_> = totals.into_iter().collect();
        games.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Ok(GameSummary {
            total_seconds: games.iter().map(|(_, seconds)| seconds).sum(),
            longest_session_seconds: sessions.iter().map(|session| session.seconds).max().unwrap_or(0),
            games,
            sessions,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribution, Moment};

    fn moment(record: &Record, start: i64, apps: &[(&str, i64)]) {
        record
            .write_moment(&Moment {
                start,
                dominant_app: apps[0].0,
                dominant_title: "",
                titles: &[],
                clipboard_digest: None,
                screenshot_ids: &[],
                keystrokes: 0,
                idle_seconds: 0,
                apps,
                attribution: Attribution::default(),
            })
            .unwrap();
    }

    #[test]
    fn recognises_games_by_install_folder_but_not_launchers() {
        assert!(looks_like_game("eldenring", Some(r"D:\SteamLibrary\steamapps\common\ELDEN RING\Game\eldenring.exe")));
        assert!(looks_like_game("VALORANT-Win64-Shipping", Some(r"C:\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe")));
        assert!(looks_like_game("steam_app_1245620", None));
        assert!(!looks_like_game("steam", Some(r"C:\Program Files (x86)\Steam\steam.exe")));
        assert!(!looks_like_game("RiotClientServices", Some(r"C:\Riot Games\Riot Client\RiotClientServices.exe")));
        assert!(!looks_like_game("Code", Some(r"C:\Users\me\AppData\Local\Programs\Microsoft VS Code\Code.exe")));
    }

    #[test]
    fn sessions_join_short_breaks_and_the_users_choice_wins() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        record.note_game("eldenring").unwrap();
        // 20:00-20:15 playing, a 5-minute break, 20:20-20:30 playing; then a separate session at 23:00.
        let evening = 1_796_500_800;
        for slot in [0, 1, 2, 4, 5] {
            moment(&record, evening + slot * 300, &[("eldenring", 280), ("discord", 20)]);
        }
        moment(&record, evening + 3 * 300, &[("discord", 120)]);
        moment(&record, evening + 36 * 300, &[("eldenring", 300)]);
        let summary = record.game_sessions(evening - 3600, evening + 86_400).unwrap();
        assert_eq!(summary.sessions.len(), 2, "{summary:?}");
        assert_eq!((summary.sessions[0].start, summary.sessions[0].end, summary.sessions[0].seconds), (evening, evening + 1800, 1400));
        assert_eq!(summary.games, [("eldenring".to_string(), 1700)]);
        assert_eq!(summary.longest_session_seconds, 1400);
        // Discord is never a game, and marking Elden Ring "not a game" removes it.
        record.set_app_kind("eldenring", Some("not-game")).unwrap();
        record.note_game("eldenring").unwrap();
        assert!(record.game_sessions(evening - 3600, evening + 86_400).unwrap().sessions.is_empty());
    }
}

#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
    #[test]
    fn reads_this_processes_executable() {
        let path = super::executable_path(std::process::id()).expect("/proc/self/exe");
        assert!(std::path::Path::new(&path).is_file(), "{path}");
    }
}
