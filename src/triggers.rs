//! Your own triggers: "when X, do Y", run on what the recorder already sees.
//!
//! When (one of):
//! - `app:<name>`: an app whose name contains <name> comes to the front;
//! - `title:<words>`: a window whose title contains <words> comes to the front (an editor with
//!   a project folder open shows the folder's name, so this also covers "when I open Harbour");
//! - `game`: a game comes to the front (detected or marked as one);
//! - `focus:<minutes>`: you've been active for <minutes> without a five-minute break.
//!
//! Then (one of):
//! - `private:<minutes>`: private mode, here and on linked devices;
//! - `nudge:<text>`: a nudge with your text;
//! - `context:<project>`: a nudge with the project's context pack;
//! - `resume`: a nudge with where you left off.
//!
//! Nudges show in the desktop app and through MCP and the CLI. The focus loops call `tick` once a
//! second; rules are re-read once a minute, so the cost is a string comparison per rule. A rule
//! fires once per episode (the app or title must leave the front for ten minutes, or the active
//! stretch must end) and at most once every 30 minutes.

use crate::Record;
use rusqlite::{Result, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;

const RELOAD: i64 = 60;
const AWAY: i64 = 600;
const COOLDOWN: i64 = 1800;
const BREAK: i64 = 300;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    App(String),
    Title(String),
    Game,
    Focus(i64),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Then {
    Private(i64),
    Nudge(String),
    Context(String),
    Resume,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Rule {
    pub id: i64,
    pub when: When,
    pub then: Then,
    pub last_fired: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Nudge {
    pub id: i64,
    pub at: i64,
    pub rule_id: Option<i64>,
    pub title: String,
    /// Up to eight short lines to show.
    pub lines: Vec<String>,
    pub seen: bool,
}

/// `app:code`, `title:Harbour`, `game`, `focus:90`.
pub fn parse_when(text: &str) -> Option<When> {
    let (kind, value) = text.split_once(':').map_or((text, ""), |(k, v)| (k, v.trim()));
    match kind.trim().to_lowercase().as_str() {
        "app" if !value.is_empty() => Some(When::App(value.to_lowercase())),
        "title" | "folder" if !value.is_empty() => Some(When::Title(value.to_lowercase())),
        "game" => Some(When::Game),
        "focus" => value.parse().ok().filter(|m| (5..=720).contains(m)).map(When::Focus),
        _ => None,
    }
}

/// `private:60`, `nudge:Stretch`, `context:Harbour`, `resume`.
pub fn parse_then(text: &str) -> Option<Then> {
    let (kind, value) = text.split_once(':').map_or((text, ""), |(k, v)| (k, v.trim()));
    match kind.trim().to_lowercase().as_str() {
        "private" => value.parse().ok().filter(|m| (1..=1440).contains(m)).map(Then::Private),
        "nudge" if !value.is_empty() && value.chars().count() <= 200 => Some(Then::Nudge(value.to_owned())),
        "context" if !value.is_empty() => Some(Then::Context(value.to_owned())),
        "resume" => Some(Then::Resume),
        _ => None,
    }
}

fn describe(when: &When) -> String {
    match when {
        When::App(app) => format!("{app} opened"),
        When::Title(words) => format!("\"{words}\" opened"),
        When::Game => "a game started".into(),
        When::Focus(minutes) => format!("{minutes} minutes of focus"),
    }
}

impl Record {
    pub fn add_trigger(&self, when: &When, then: &Then) -> Result<i64> {
        let writer = self.writer.lock().unwrap();
        writer.execute(
            "INSERT INTO triggers (when_json, then_json) VALUES (?1, ?2)",
            params![serde_json::to_string(when).unwrap_or_default(), serde_json::to_string(then).unwrap_or_default()],
        )?;
        Ok(writer.last_insert_rowid())
    }

    pub fn remove_trigger(&self, id: i64) -> Result<bool> {
        Ok(self.writer.lock().unwrap().execute("DELETE FROM triggers WHERE id = ?1", [id])? > 0)
    }

    pub fn triggers(&self) -> Result<Vec<Rule>> {
        self.read(|db| {
            let mut statement = db.prepare("SELECT id, when_json, then_json, last_fired FROM triggers ORDER BY id")?;
            let rows = statement.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get(3)?)))?;
            Ok(rows
                .filter_map(|row| row.ok())
                .filter_map(|(id, when, then, last_fired)| {
                    Some(Rule { id, when: serde_json::from_str(&when).ok()?, then: serde_json::from_str(&then).ok()?, last_fired })
                })
                .collect())
        })
    }

    pub fn add_nudge(&self, at: i64, rule_id: Option<i64>, title: &str, lines: &[String]) -> Result<i64> {
        let writer = self.writer.lock().unwrap();
        writer.execute(
            "INSERT INTO nudges (at, rule_id, title, lines_json) VALUES (?1, ?2, ?3, ?4)",
            params![at, rule_id, title, serde_json::to_string(lines).unwrap_or_else(|_| "[]".into())],
        )?;
        Ok(writer.last_insert_rowid())
    }

    /// Nudges, newest first; only unseen ones unless `all`.
    pub fn nudges(&self, all: bool, limit: u32) -> Result<Vec<Nudge>> {
        self.read(|db| {
            let mut statement = db.prepare(
                "SELECT id, at, rule_id, title, lines_json, seen_at IS NOT NULL FROM nudges
                 WHERE ?1 OR seen_at IS NULL ORDER BY at DESC, id DESC LIMIT ?2",
            )?;
            statement
                .query_map(params![all, limit], |row| {
                    Ok(Nudge {
                        id: row.get(0)?,
                        at: row.get(1)?,
                        rule_id: row.get(2)?,
                        title: row.get(3)?,
                        lines: serde_json::from_str(&row.get::<_, String>(4)?).unwrap_or_default(),
                        seen: row.get(5)?,
                    })
                })?
                .collect()
        })
    }

    pub fn nudge_seen(&self, id: i64, now: i64) -> Result<bool> {
        Ok(self.writer.lock().unwrap().execute("UPDATE nudges SET seen_at = ?2 WHERE id = ?1 AND seen_at IS NULL", params![id, now])? > 0)
    }

    /// Carries out a rule's action now.
    pub fn fire_trigger(&self, rule: &Rule, now: i64) -> Result<()> {
        self.writer.lock().unwrap().execute("UPDATE triggers SET last_fired = ?2 WHERE id = ?1", params![rule.id, now])?;
        let because = describe(&rule.when);
        match &rule.then {
            Then::Private(minutes) => {
                self.pause_capture_for(*minutes)?;
                self.add_nudge(now, Some(rule.id), &format!("Private mode for {minutes} minutes"), &[format!("Because {because}.")])?;
            }
            Then::Nudge(text) => {
                self.add_nudge(now, Some(rule.id), text, &[format!("Because {because}.")])?;
            }
            Then::Context(project) => {
                let pack = self.context_pack(project, now - 14 * 86_400, 3)?;
                let mut lines = Vec::new();
                for (section, label) in [("notes", "Note"), ("agent_work", "Agent"), ("commits", "Commit")] {
                    for item in pack[section].as_array().into_iter().flatten().take(2) {
                        lines.push(format!("{label}: {}", item["preview"].as_str().unwrap_or_default().chars().take(100).collect::<String>()));
                    }
                }
                for item in pack["commands"]["failed"].as_array().into_iter().flatten().take(2) {
                    lines.push(format!("Failed: {}", item["preview"].as_str().unwrap_or_default().chars().take(100).collect::<String>()));
                }
                for item in pack["files"].as_array().into_iter().flatten().take(2) {
                    lines.push(format!("File: {}", item["path"].as_str().unwrap_or_default()));
                }
                if lines.is_empty() {
                    lines.push("Nothing recorded about it in the last two weeks.".into());
                }
                lines.truncate(8);
                self.add_nudge(now, Some(rule.id), &format!("{project}: what you know"), &lines)?;
            }
            Then::Resume => {
                let card = self.resume(now, 1200)?.unwrap_or(Value::Null);
                let mut lines: Vec<String> = card["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(6)
                    .map(|item| format!("{}: {}", item["kind"].as_str().unwrap_or_default(), item["label"].as_str().unwrap_or_default()))
                    .collect();
                if lines.is_empty() {
                    lines.push("Nothing to pick up yet.".into());
                }
                self.add_nudge(now, Some(rule.id), "Where you left off", &lines)?;
            }
        }
        Ok(())
    }
}

/// Watches focus for the rules. One per focus loop; `tick` once per sample.
#[derive(Default)]
pub struct TriggerEngine {
    rules: Vec<Rule>,
    loaded_at: Option<i64>,
    /// When each rule's condition was last true, for "left the front for ten minutes".
    last_seen: HashMap<i64, i64>,
    /// When each rule last fired in this run (the record also keeps it).
    fired: HashMap<i64, i64>,
    games: HashMap<String, bool>,
    active_since: Option<i64>,
    last_active: Option<i64>,
    coach: crate::focus_coach::CoachWatch,
}

impl TriggerEngine {
    pub fn tick(&mut self, record: &Record, now: i64, focus: Option<(&str, &str)>, idle: bool) -> Result<()> {
        if self.loaded_at.is_none_or(|at| now - at >= RELOAD) {
            self.rules = record.triggers()?;
            self.loaded_at = Some(now);
            for rule in &self.rules {
                if let Some(at) = rule.last_fired {
                    self.fired.entry(rule.id).or_insert(at);
                }
            }
        }
        // The active stretch: broken by five minutes idle.
        if !idle && focus.is_some() {
            if self.last_active.is_none_or(|last| now - last >= BREAK) {
                self.active_since = Some(now);
            }
            self.last_active = Some(now);
        }
        self.coach.tick(record, now, focus, idle)?;
        if self.rules.is_empty() || record.capture_paused()? {
            return Ok(());
        }
        let (app, title) = focus.map_or((String::new(), String::new()), |(a, t)| (a.to_lowercase(), t.to_lowercase()));
        let is_game = if app.is_empty() {
            false
        } else if let Some(known) = self.games.get(&app) {
            *known
        } else {
            let known = record.read(|db| {
                db.query_row("SELECT kind = 'game' FROM app_kinds WHERE lower(app) = ?1", [&app], |row| row.get::<_, bool>(0))
                    .or(Ok(false))
            })? || app.starts_with("steam_app_");
            self.games.insert(app.clone(), known);
            known
        };
        let rules = self.rules.clone();
        for rule in &rules {
            let holds = match &rule.when {
                When::App(name) => !app.is_empty() && app.contains(name.as_str()),
                When::Title(words) => !title.is_empty() && title.contains(words.as_str()),
                When::Game => is_game,
                When::Focus(minutes) => self.active_since.is_some_and(|since| !idle && now - since >= minutes * 60),
            };
            if !holds {
                continue;
            }
            let returning = match &rule.when {
                // A focus rule fires once per stretch.
                When::Focus(_) => self.fired.get(&rule.id).is_none_or(|at| self.active_since.is_some_and(|since| *at < since)),
                _ => self.last_seen.get(&rule.id).is_none_or(|seen| now - seen >= AWAY),
            };
            self.last_seen.insert(rule.id, now);
            let cooled = self.fired.get(&rule.id).is_none_or(|at| now - at >= COOLDOWN);
            if returning && cooled {
                self.fired.insert(rule.id, now);
                record.fire_trigger(rule, now)?;
            }
        }
        Ok(())
    }
}

/// The nudge JSON the desktop and MCP show.
pub fn nudges_json(nudges: &[Nudge]) -> Value {
    json!({"nudges": nudges})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rules() {
        assert_eq!(parse_when("app:Code"), Some(When::App("code".into())));
        assert_eq!(parse_when("folder:Harbour"), Some(When::Title("harbour".into())));
        assert_eq!(parse_when("game"), Some(When::Game));
        assert_eq!(parse_when("focus:90"), Some(When::Focus(90)));
        assert_eq!(parse_when("focus:2"), None);
        assert_eq!(parse_then("private:120"), Some(Then::Private(120)));
        assert_eq!(parse_then("nudge:Stand up and stretch"), Some(Then::Nudge("Stand up and stretch".into())));
        assert_eq!(parse_then("context:Harbour"), Some(Then::Context("Harbour".into())));
        assert_eq!(parse_then("resume"), Some(Then::Resume));
        assert_eq!(parse_then("delete:everything"), None);
    }

    #[test]
    fn rules_fire_once_per_episode() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        record.set_app_kind("eldenring", Some("game")).unwrap();
        let game = record.add_trigger(&When::Game, &Then::Private(60)).unwrap();
        record.add_trigger(&When::Title("harbour".into()), &Then::Context("Harbour".into())).unwrap();
        record.add_trigger(&When::Focus(30), &Then::Nudge("Stand up and stretch".into())).unwrap();
        let mut engine = TriggerEngine::default();
        let t = 1_000_000;

        // Opening the Harbour folder in an editor: one context nudge, not one per second.
        for second in 0..5 {
            engine.tick(&record, t + second, Some(("Code", "main.rs - Harbour - Visual Studio Code")), false).unwrap();
        }
        let nudges = record.nudges(false, 10).unwrap();
        assert_eq!(nudges.len(), 1);
        assert_eq!(nudges[0].title, "Harbour: what you know");

        // Thirty minutes of activity: the focus nudge, once.
        for minute in 1..=31 {
            engine.tick(&record, t + minute * 60, Some(("Code", "main.rs")), false).unwrap();
        }
        let titles: Vec<String> = record.nudges(false, 10).unwrap().into_iter().map(|n| n.title).collect();
        assert_eq!(titles.iter().filter(|t| *t == "Stand up and stretch").count(), 1, "{titles:?}");

        // A game: private mode turns on.
        engine.tick(&record, t + 2000, Some(("eldenring", "ELDEN RING")), false).unwrap();
        assert!(record.capture_paused().unwrap());
        assert!(record.triggers().unwrap().iter().any(|rule| rule.id == game && rule.last_fired == Some(t + 2000)));
        record.set_capture_paused(false).unwrap();
        // Back in the game a minute later: not a new episode.
        engine.tick(&record, t + 2060, Some(("eldenring", "ELDEN RING")), false).unwrap();
        assert!(!record.capture_paused().unwrap());

        let first = record.nudges(false, 10).unwrap()[0].id;
        assert!(record.nudge_seen(first, t).unwrap());
        assert_eq!(record.nudges(true, 10).unwrap().len(), 3);
        assert!(record.remove_trigger(game).unwrap());
    }
}
