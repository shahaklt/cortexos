//! People cards: who you deal with, and your whole thread with each of them.
//!
//! People come from what the record already holds: who you emailed and who emailed you, and the
//! conversation names chat apps put in their window titles (Discord DMs, Slack DMs, Teams chats).
//! A card for a name or address gathers, newest first:
//! - when you last talked, in which app, and how often;
//! - what about: email subjects, chat windows, calendar events naming them;
//! - notes and chats that mention them;
//! - open promises that mention them.
//! It is all local and computed when asked for. Hiding a person removes them from the list and
//! refuses their card until they are shown again.

use crate::Record;
use rusqlite::{Result, params};
use serde::Serialize;
use std::collections::HashMap;

const LOOKBACK: i64 = 365 * 86_400;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Person {
    pub name: String,
    pub address: Option<String>,
    pub last_contact: i64,
    pub contacts: usize,
    pub channels: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Touch {
    pub at: i64,
    /// email, calendar, or the chat app.
    pub channel: String,
    pub about: String,
    pub entry_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PersonCard {
    pub name: String,
    pub last_contact: Option<Touch>,
    pub contacts: usize,
    pub channels: Vec<(String, usize)>,
    pub recent: Vec<Touch>,
    pub mentions: Vec<Touch>,
    pub promises: Vec<crate::commitments::Commitment>,
}

/// `"Dana Levi" <dana@example.org>, bob@example.org` → [(name, address)].
pub fn addresses(header: &str) -> Vec<(String, String)> {
    header
        .split(',')
        .filter_map(|part| {
            let part = part.trim();
            let (name, address) = match part.rsplit_once('<') {
                Some((name, rest)) => (name.trim().trim_matches('"').trim(), rest.trim_end_matches('>').trim()),
                None => ("", part),
            };
            address.contains('@').then(|| {
                let address = address.to_lowercase();
                let name = if name.is_empty() { address.split('@').next().unwrap_or_default().to_owned() } else { name.to_owned() };
                (name, address)
            })
        })
        .collect()
}

/// The person a chat window is with, when the app names one: Discord "@dana - Discord",
/// Slack "dana (DM) - Workspace - Slack", Teams "Chat | Dana Levi | Microsoft Teams".
pub fn chat_partner(app: &str, title: &str) -> Option<(String, &'static str)> {
    let app = app.to_lowercase();
    let title = title.trim();
    if app.contains("discord") {
        let name = title.strip_prefix('@')?.rsplit_once(" - ").map_or(title, |(name, _)| name).trim_start_matches('@');
        return (!name.is_empty()).then(|| (name.trim().to_owned(), "Discord"));
    }
    if app.contains("slack") {
        let (name, _) = title.split_once(" (DM)")?;
        return Some((name.trim().to_owned(), "Slack"));
    }
    if app.contains("teams") {
        let mut parts = title.split(" | ");
        return (parts.next()? == "Chat").then(|| parts.next().map(|name| (name.trim().to_owned(), "Teams"))).flatten();
    }
    None
}

fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

fn mentions_name(text: &str, name: &str) -> bool {
    let text = text.to_lowercase();
    let name = name.to_lowercase();
    text.match_indices(&name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

impl Record {
    fn hidden_people(&self) -> Result<Vec<String>> {
        self.read(|db| {
            let mut statement = db.prepare("SELECT person FROM people_hidden")?;
            statement.query_map([], |row| row.get(0))?.collect()
        })
    }

    /// Hidden by name, by address, or by being part of a hidden name ("Dana" of "Dana Levi").
    fn is_hidden(hidden: &[String], name: &str, address: Option<&String>) -> bool {
        hidden.iter().any(|h| *h == key(name) || Some(h) == address || mentions_name(h, name) && name.chars().count() >= 3)
    }

    fn touches(&self, since: i64) -> Result<Vec<(String, Option<String>, Touch)>> {
        let mut found = Vec::new();
        let emails: Vec<(i64, i64, String, String)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT id, occurred_at, kind, CAST(content AS TEXT) FROM entries
                 WHERE source = 'email' AND tombstoned = 0 AND occurred_at >= ?1",
            )?;
            statement.query_map([since], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get::<_, Option<String>>(3)?.unwrap_or_default())))?.collect()
        })?;
        for (id, at, kind, text) in emails {
            let header = if kind == "sent-email" { "To: " } else { "From: " };
            let people = text.lines().find_map(|line| line.strip_prefix(header)).map(addresses).unwrap_or_default();
            let subject = text.lines().find_map(|line| line.strip_prefix("Subject: ")).unwrap_or_default();
            let about = if kind == "sent-email" { format!("You wrote: {subject}") } else { format!("They wrote: {subject}") };
            for (name, address) in people {
                found.push((name, Some(address), Touch { at, channel: "email".into(), about: about.clone(), entry_id: Some(id) }));
            }
        }
        let chats: Vec<(i64, String, String)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT start, dominant_app, dominant_title FROM moments WHERE start >= ?1 AND idle_seconds < 240
                 UNION ALL SELECT start, dominant_app, dominant_title FROM device_moments WHERE start >= ?1 AND idle_seconds < 240",
            )?;
            statement.query_map([since], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect()
        })?;
        let mut last_chat: HashMap<String, Option<i64>> = HashMap::new();
        for (at, app, title) in chats {
            if let Some((name, channel)) = chat_partner(&app, &title) {
                // One touch per conversation per half hour.
                let slot = last_chat.entry(format!("{channel}:{}", key(&name))).or_insert(None);
                if slot.is_none_or(|last| at - last >= 1800) {
                    *slot = Some(at);
                    found.push((name, None, Touch { at, channel: channel.into(), about: format!("Chat in {channel}"), entry_id: None }));
                }
            }
        }
        Ok(found)
    }

    /// People you've emailed or chatted with in the last year, most recent first.
    pub fn people(&self, now: i64, limit: usize) -> Result<Vec<Person>> {
        let hidden = self.hidden_people()?;
        let mut people: HashMap<String, Person> = HashMap::new();
        for (name, address, touch) in self.touches(now - LOOKBACK)? {
            let id = address.clone().unwrap_or_else(|| key(&name));
            if Self::is_hidden(&hidden, &name, address.as_ref()) {
                continue;
            }
            let person = people.entry(id).or_insert(Person { name: name.clone(), address: address.clone(), last_contact: touch.at, contacts: 0, channels: Vec::new() });
            person.contacts += 1;
            person.last_contact = person.last_contact.max(touch.at);
            if !person.channels.contains(&touch.channel) {
                person.channels.push(touch.channel);
            }
            // Prefer a real name over the part before the @.
            if address.as_ref().is_some_and(|a| a.starts_with(&key(&person.name))) && !name.contains('@') && name.contains(' ') {
                person.name = name;
            }
        }
        let mut people: Vec<Person> = people.into_values().collect();
        people.sort_by(|a, b| b.last_contact.cmp(&a.last_contact).then(b.contacts.cmp(&a.contacts)));
        people.truncate(limit);
        Ok(people)
    }

    /// Everything about one person, by name (or part of it) or email address. None when they are
    /// hidden or nothing is known.
    pub fn person_card(&self, who: &str, now: i64) -> Result<Option<PersonCard>> {
        let who = who.trim();
        if who.chars().count() < 2 || Self::is_hidden(&self.hidden_people()?, who, Some(&key(who))) {
            return Ok(None);
        }
        let matches = |name: &str, address: Option<&String>| {
            address.is_some_and(|a| a.eq_ignore_ascii_case(who)) || mentions_name(name, who) || mentions_name(who, name) && name.chars().count() >= 3
        };
        let mut touches: Vec<Touch> = Vec::new();
        let mut name = who.to_owned();
        for (person, address, touch) in self.touches(now - LOOKBACK)? {
            if matches(&person, address.as_ref()) {
                if person.contains(' ') && person.chars().count() > name.chars().count() {
                    name = person.clone();
                }
                touches.push(touch);
            }
        }
        let display = name.clone();
        let first = who.split(['@', ' ']).next().unwrap_or(who).to_owned();
        let calendar: Vec<(i64, i64, String)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT id, occurred_at, CAST(content AS TEXT) FROM entries WHERE source = 'calendar' AND tombstoned = 0 AND occurred_at >= ?1",
            )?;
            statement.query_map([now - LOOKBACK], |row| Ok((row.get(0)?, row.get(1)?, row.get::<_, Option<String>>(2)?.unwrap_or_default())))?.collect()
        })?;
        for (id, at, text) in calendar {
            if mentions_name(&text, &first) {
                touches.push(Touch { at, channel: "calendar".into(), about: text.lines().next().unwrap_or_default().to_owned(), entry_id: Some(id) });
            }
        }
        // Mentions in notes, documents and chats, by full-text search for the name.
        let mut mentions = Vec::new();
        // People are mostly written about by first name.
        let given = display.split_whitespace().find(|word| !word.contains('@')).unwrap_or(&first).replace('"', "");
        if given.chars().count() >= 2 {
            for id in self.search(&format!("\"{given}\""), 20).unwrap_or_default() {
                if let Some(entry) = self.canvas_preview(id)?
                    && entry.source != "email"
                    && entry.source != "browser-history"
                {
                    let line = entry.content.lines().find(|line| mentions_name(line, &first)).unwrap_or_default();
                    mentions.push(Touch { at: entry.occurred_at, channel: entry.source.clone(), about: line.chars().take(160).collect(), entry_id: Some(entry.id) });
                }
            }
        }
        if touches.is_empty() && mentions.is_empty() {
            return Ok(None);
        }
        touches.sort_by(|a, b| b.at.cmp(&a.at));
        mentions.sort_by(|a, b| b.at.cmp(&a.at));
        mentions.truncate(10);
        let mut channels: HashMap<String, usize> = HashMap::new();
        for touch in &touches {
            *channels.entry(touch.channel.clone()).or_default() += 1;
        }
        let mut channels: Vec<(String, usize)> = channels.into_iter().collect();
        channels.sort_by(|a, b| b.1.cmp(&a.1));
        let promises = self
            .commitments("open", "promise", now, 500)?
            .into_iter()
            .filter(|promise| mentions_name(&promise.text, &first))
            .collect();
        Ok(Some(PersonCard {
            name: display,
            last_contact: touches.first().cloned(),
            contacts: touches.len(),
            channels,
            recent: touches.into_iter().take(15).collect(),
            mentions,
            promises,
        }))
    }

    /// Hides a person from the list and their card, or shows them again. Hiding by name also
    /// hides the addresses seen with that name, so no alias brings them back.
    pub fn set_person_hidden(&self, who: &str, hidden: bool) -> Result<bool> {
        let person = key(who);
        let aliases: Vec<String> = if hidden {
            self.touches(0)?
                .into_iter()
                .filter(|(name, address, _)| key(name) == person || address.as_deref() == Some(person.as_str()))
                .filter_map(|(_, address, _)| address)
                .collect()
        } else {
            Vec::new()
        };
        let writer = self.writer.lock().unwrap();
        Ok(if hidden {
            let changed = writer.execute("INSERT OR IGNORE INTO people_hidden (person, alias_of) VALUES (?1, NULL)", [&person])?;
            for alias in aliases {
                writer.execute("INSERT OR IGNORE INTO people_hidden (person, alias_of) VALUES (?1, ?2)", params![alias, person])?;
            }
            changed
        } else {
            writer.execute("DELETE FROM people_hidden WHERE person = ?1 OR alias_of = ?1", [&person])?
        } > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribution, Entry, Tier};

    #[test]
    fn parses_addresses_and_chat_titles() {
        assert_eq!(
            addresses("\"Dana Levi\" <Dana@Example.org>, bob@example.org"),
            vec![("Dana Levi".into(), "dana@example.org".into()), ("bob".into(), "bob@example.org".into())]
        );
        assert_eq!(chat_partner("Discord", "@dana - Discord"), Some(("dana".into(), "Discord")));
        assert_eq!(chat_partner("Discord", "#general | Server - Discord"), None);
        assert_eq!(chat_partner("slack", "Dana Levi (DM) - Harbour - Slack"), Some(("Dana Levi".into(), "Slack")));
        assert_eq!(chat_partner("ms-teams", "Chat | Dana Levi | Microsoft Teams"), Some(("Dana Levi".into(), "Teams")));
        assert!(mentions_name("Call Dana tomorrow", "dana") && !mentions_name("Danavir", "dana"));
    }

    #[test]
    fn a_card_gathers_email_chat_calendar_notes_and_promises() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let now = 2_000_000_000;
        let add = |source: &str, kind: &str, tier: Tier, at: i64, text: &str| {
            record.import(&[Entry { source, source_ref: text, kind, default_tier: tier, attribution: Attribution::default(), occurred_at: at, content: text }]).unwrap();
        };
        add("email", "sent-email", Tier::Authored, now - 5000, "To: \"Dana Levi\" <dana@example.org>\nSubject: Sensor datasheet\n\nAttached.");
        add("email", "received-email", Tier::Activity, now - 4000, "From: dana@example.org\nSubject: Re: Sensor datasheet");
        add("email", "received-email", Tier::Activity, now - 3000, "From: news@shop.example\nSubject: Sale");
        add("calendar", "calendar-event", Tier::Activity, now - 2000, "Harbour sync with Dana\n30 minutes");
        add("import", "note", Tier::Authored, now - 1000, "I'll send Dana the calibration notes tomorrow.");
        record.writer.lock().unwrap().execute(
            "INSERT INTO moments (start, end, dominant_app, dominant_title, titles_json, screenshot_ids, keystrokes, idle_seconds)
             VALUES (?1, ?1 + 300, 'slack', 'Dana Levi (DM) - Harbour - Slack', '[]', '[]', 0, 0)", [now - now % 300 - 600]).unwrap();

        let people = record.people(now, 10).unwrap();
        let dana = people.iter().find(|p| p.address.as_deref() == Some("dana@example.org")).unwrap();
        assert_eq!((dana.name.as_str(), dana.contacts), ("Dana Levi", 2));

        let card = record.person_card("Dana", now).unwrap().expect("a card");
        assert_eq!(card.name, "Dana Levi");
        assert_eq!(card.last_contact.as_ref().unwrap().channel, "Slack");
        let channels: Vec<&str> = card.channels.iter().map(|(c, _)| c.as_str()).collect();
        assert!(channels.contains(&"email") && channels.contains(&"calendar") && channels.contains(&"Slack"), "{channels:?}");
        assert_eq!(card.promises.len(), 1);
        assert!(card.mentions.iter().any(|m| m.about.contains("calibration notes")), "{:?}", card.mentions);

        assert!(record.set_person_hidden("Dana Levi", true).unwrap());
        assert!(record.person_card("dana levi", now).unwrap().is_none());
        assert!(!record.people(now, 10).unwrap().iter().any(|p| p.address.as_deref() == Some("dana@example.org")), "no alias brings her back");
        assert!(record.person_card("Dana", now).unwrap().is_none());
        assert!(record.set_person_hidden("Dana Levi", false).unwrap());
    }
}
