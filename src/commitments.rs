//! Promises and decisions in your own words.
//!
//! cortexOS reads what you wrote, never what an agent wrote: your notes and documents (tier 1),
//! plus your own turns in AI chats. It picks out sentences like "I'll send it by Friday",
//! "remind me to…", "TODO: …" (promises) and "we decided to…", "going with…" (decisions). Each is
//! kept with a link to where you wrote it and, when the sentence names one, a due date. Chats are
//! full of "I'll paste the error", so a promise in a chat counts only when it has a due date or
//! says "remind me" or "todo". Plain pattern matching runs on this machine; no model reads your
//! words. Finding is incremental and runs when the list is asked for, so it costs nothing in the
//! background.

use crate::Record;
use rusqlite::{Result, params};
use serde::Serialize;

const PROMISE: [&str; 9] = [
    "i'll ", "i will ", "i need to ", "i have to ", "i must ", "i promise", "i'm going to ",
    "i am going to ", "remind me to ",
];
/// Line starts that mark a todo in notes.
const TODO: [&str; 3] = ["todo:", "to do:", "- [ ] "];
/// Decisions are first person, so "everything is decided on the server" is not one.
const DECISION: [&str; 16] = [
    "we decided", "i decided", "we've decided", "i've decided", "we'll go with ", "i'll go with ",
    "we're going with ", "i'm going with ", "we settled on ", "i settled on ", "we chose ", "i chose ",
    "we agreed ", "i agreed ", "we picked ", "i picked ",
];
const WEEKDAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
const BATCH: i64 = 2000;
/// Bump when the rules change: open findings are found again; ones marked done are kept.
const RULES: &str = "5";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Commitment {
    pub id: i64,
    /// "promise" or "decision".
    pub kind: String,
    pub text: String,
    /// End of the day it is due, when the sentence names one.
    pub due: Option<i64>,
    pub overdue: bool,
    pub said_at: i64,
    pub done_at: Option<i64>,
    pub entry_id: i64,
    pub source: String,
}

fn has_word(lower: &str, pattern: &str) -> bool {
    lower.match_indices(pattern).any(|(at, _)| at == 0 || !lower.as_bytes()[at - 1].is_ascii_alphanumeric())
}

/// The sentences of `text`, split at line ends and sentence stops.
fn sentences(text: &str) -> impl Iterator<Item = &str> {
    text.split(['\n', '.', '!', '?', ';']).map(str::trim).filter(|s| (8..=300).contains(&s.chars().count()))
}

/// The end of the local day that `sentence`, written at `said_at`, names as its deadline.
pub fn due_date(sentence: &str, said_at: i64, utc_offset_minutes: i64) -> Option<i64> {
    let lower = sentence.to_lowercase();
    let offset = utc_offset_minutes * 60;
    let day = (said_at + offset).div_euclid(86_400);
    let end_of = |day: i64| day * 86_400 + 86_399 - offset;
    // 1970-01-01 was a Thursday: weekday index 0 = Monday.
    let weekday = (day + 3).rem_euclid(7);
    if has_word(&lower, "today") || has_word(&lower, "tonight") {
        return Some(end_of(day));
    }
    if has_word(&lower, "tomorrow") {
        return Some(end_of(day + 1));
    }
    if has_word(&lower, "next week") {
        return Some(end_of(day + 7 - weekday + 6));
    }
    if has_word(&lower, "end of the week") || has_word(&lower, "end of week") || has_word(&lower, "this weekend") {
        return Some(end_of(day + 6 - weekday));
    }
    if let Some(at) = lower.find("in ") {
        let rest: Vec<&str> = lower[at + 3..].split_whitespace().take(2).collect();
        if let [count, unit] = rest.as_slice()
            && let Ok(count) = count.parse::<i64>()
            && (1..=365).contains(&count)
        {
            match unit.trim_end_matches(|c: char| !c.is_alphabetic()) {
                "day" | "days" => return Some(end_of(day + count)),
                "week" | "weeks" => return Some(end_of(day + 7 * count)),
                _ => {}
            }
        }
    }
    for (index, name) in WEEKDAYS.iter().enumerate() {
        if has_word(&lower, name) {
            let ahead = (index as i64 - weekday).rem_euclid(7);
            let ahead = if ahead == 0 || has_word(&lower, &format!("next {name}")) { ahead + 7 } else { ahead };
            return Some(end_of(day + ahead));
        }
    }
    // An ISO date: 2026-12-24.
    // Work on bytes: the text can hold multi-byte characters, and a date is all ASCII.
    let number = |digits: &[u8]| digits.iter().fold(0i64, |value, digit| value * 10 + i64::from(digit - b'0'));
    for candidate in lower.as_bytes().windows(10) {
        if candidate.iter().enumerate().all(|(i, b)| if i == 4 || i == 7 { *b == b'-' } else { b.is_ascii_digit() }) {
            let (y, m, d) = (number(&candidate[0..4]), number(&candidate[5..7]), number(&candidate[8..10]));
            if (1..=12).contains(&m) && (1..=31).contains(&d) {
                return Some(end_of(days_from_civil(y, m, d)));
            }
        }
    }
    None
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let year_of_era = y - era * 400;
    let day_of_year = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The promises and decisions in one piece of your own writing.
pub fn find(text: &str, from_chat: bool) -> Vec<(&'static str, String)> {
    let mut found = Vec::new();
    for sentence in sentences(text) {
        let lower = sentence.to_lowercase();
        if lower.starts_with("- [x]") || sentence.ends_with('?') {
            continue;
        }
        let todo = TODO.iter().any(|p| lower.trim_start_matches(['-', '*', ' ']).starts_with(p.trim_start_matches(['-', ' '])) || lower.starts_with(p));
        let explicit = has_word(&lower, "remind me") || lower.starts_with("todo:") || lower.starts_with("to do:");
        // A "Decision:" heading counts in your notes; in a chat it is usually pasted text.
        let decision = DECISION.iter().any(|p| has_word(&lower, p)) || (!from_chat && lower.starts_with("decision:"));
        let kind = if decision {
            "decision"
        } else if (todo && !from_chat)
            || (PROMISE.iter().any(|p| has_word(&lower, p)) && (!from_chat || explicit || due_date(sentence, 0, 0).is_some()))
            || (from_chat && explicit)
        {
            "promise"
        } else {
            continue;
        };
        let clean = sentence.trim_start_matches(['-', '*', ' ']).trim_start_matches("[ ]").trim();
        found.push((kind, clean.to_owned()));
    }
    found
}

/// Only the user's own turns from an AI chat transcript ("**You**" sections).
fn own_turns(transcript: &str) -> String {
    let mut mine = String::new();
    let mut turn: Option<String> = None;
    let mut keep = |turn: Option<String>| {
        // Older imports filed compaction summaries and notices under "You"; skip those turns.
        if let Some(turn) = turn.filter(|turn| !crate::ai_chats::machine_written(turn)) {
            mine.push_str(&turn);
        }
    };
    for line in transcript.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("**") && trimmed.ends_with("**") && trimmed.len() > 4 {
            keep(turn.take());
            turn = (trimmed == "**You**").then(String::new);
            continue;
        }
        if let Some(turn) = &mut turn
            && (!turn.is_empty() || !trimmed.is_empty())
        {
            turn.push_str(line);
            turn.push('\n');
        }
    }
    keep(turn);
    mine
}

impl Record {
    /// Finds promises and decisions in entries and edits recorded since the last pass.
    pub fn scan_commitments(&self) -> Result<u64> {
        let offset = crate::habits::local_utc_offset_minutes();
        if self.setting("commitments.rules").ok().flatten().as_deref() != Some(RULES) {
            self.writer.lock().unwrap().execute("DELETE FROM commitments WHERE done_at IS NULL", [])?;
            let _ = self.set_setting("commitments.entry", "0");
            let _ = self.set_setting("commitments.version", "0");
            let _ = self.set_setting("commitments.rules", RULES);
        }
        let cursor = |key: &str| self.setting(key).ok().flatten().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
        let (after_entry, after_version) = (cursor("commitments.entry"), cursor("commitments.version"));
        let rows: Vec<(i64, i64, String, i64, i64, String)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT e.id, coalesce(v.id, 0), e.source, e.tier, e.occurred_at,
                        CAST(coalesce(v.content, e.content) AS TEXT)
                 FROM entries e LEFT JOIN entry_versions v ON v.entry_id = e.id AND v.id = (SELECT max(id) FROM entry_versions WHERE entry_id = e.id)
                 WHERE e.tombstoned = 0 AND (e.tier = 1 OR e.source = 'ai-chat')
                   AND (e.id > ?1 OR v.id > ?2)
                 ORDER BY e.id LIMIT ?3",
            )?;
            statement
                .query_map(params![after_entry, after_version, BATCH], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get::<_, Option<String>>(5)?.unwrap_or_default()))
                })?
                .collect()
        })?;
        let mut added = 0;
        let (mut last_entry, mut last_version) = (after_entry, after_version);
        let writer = self.writer.lock().unwrap();
        for (entry, version, source, _tier, said_at, text) in &rows {
            // Chats are stored as authored text, but only the "You" turns are the user's words.
            let from_chat = source == "ai-chat";
            let text = if from_chat { own_turns(text) } else { text.clone() };
            for (kind, sentence) in find(&text, from_chat) {
                added += writer.execute(
                    "INSERT OR IGNORE INTO commitments (entry_id, kind, text, due, said_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![entry, kind, sentence, if kind == "promise" { due_date(&sentence, *said_at, offset) } else { None }, said_at],
                )? as u64;
            }
            last_entry = last_entry.max(*entry);
            last_version = last_version.max(*version);
        }
        drop(writer);
        let _ = self.set_setting("commitments.entry", &last_entry.to_string());
        let _ = self.set_setting("commitments.version", &last_version.to_string());
        Ok(added)
    }

    /// Promises and decisions: `status` is open, done or all; `kind` is promise, decision or all.
    /// Open ones come by due date (undated last), the rest newest first.
    pub fn commitments(&self, status: &str, kind: &str, now: i64, limit: u32) -> Result<Vec<Commitment>> {
        self.scan_commitments()?;
        self.read(|db| {
            let mut statement = db.prepare(
                "SELECT c.id, c.kind, c.text, c.due, c.said_at, c.done_at, c.entry_id, e.source
                 FROM commitments c JOIN entries e ON e.id = c.entry_id AND e.tombstoned = 0
                 WHERE (?1 = 'all' OR (?1 = 'open') = (c.done_at IS NULL)) AND (?2 = 'all' OR c.kind = ?2)
                 ORDER BY (c.done_at IS NULL) DESC, c.due IS NULL, c.due, c.said_at DESC LIMIT ?3",
            )?;
            statement
                .query_map(params![status, kind, limit], |row| {
                    let due: Option<i64> = row.get(3)?;
                    let done_at: Option<i64> = row.get(5)?;
                    Ok(Commitment {
                        id: row.get(0)?,
                        kind: row.get(1)?,
                        text: row.get(2)?,
                        due,
                        overdue: done_at.is_none() && due.is_some_and(|due| due < now),
                        said_at: row.get(4)?,
                        done_at,
                        entry_id: row.get(6)?,
                        source: row.get(7)?,
                    })
                })?
                .collect()
        })
    }

    /// Marks a promise done (or open again). False if there is no such promise.
    pub fn set_commitment_done(&self, id: i64, done: bool, now: i64) -> Result<bool> {
        Ok(self.writer.lock().unwrap().execute(
            "UPDATE commitments SET done_at = ?2 WHERE id = ?1",
            params![id, done.then_some(now)],
        )? > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribution, Entry, Tier};

    // Thursday 2026-12-03 12:00 UTC.
    const THURSDAY_NOON: i64 = 1_796_299_200;

    #[test]
    fn reads_deadlines() {
        let end = |days: i64| (THURSDAY_NOON / 86_400 + days) * 86_400 + 86_399;
        assert_eq!(due_date("send it today", THURSDAY_NOON, 0), Some(end(0)));
        assert_eq!(due_date("I'll send the draft tomorrow", THURSDAY_NOON, 0), Some(end(1)));
        assert_eq!(due_date("by Friday", THURSDAY_NOON, 0), Some(end(1)));
        assert_eq!(due_date("on Thursday", THURSDAY_NOON, 0), Some(end(7)), "the same weekday means next week");
        assert_eq!(due_date("next week", THURSDAY_NOON, 0), Some(end(10)), "the Sunday after next");
        assert_eq!(due_date("in 3 days", THURSDAY_NOON, 0), Some(end(3)));
        assert_eq!(due_date("before 2026-12-24", THURSDAY_NOON, 0), Some(end(21)));
        assert_eq!(due_date("sometime", THURSDAY_NOON, 0), None);
        assert_eq!(due_date("done — ship ü—2026-12-24", THURSDAY_NOON, 0), Some(end(21)), "multi-byte text around a date");
        // Local time: at 23:30 UTC it's already Friday in UTC+2.
        let late = THURSDAY_NOON + 11 * 3600 + 1800;
        assert_eq!(due_date("today", late, 120), Some(end(1) - 7200));
    }

    #[test]
    fn finds_promises_and_decisions_in_own_words_only() {
        let note = "Harbour notes\nWe decided to batch uploads every five minutes.\nI'll send Dana the datasheet by Friday.\n- [ ] order the spare sensor\n- [x] book the lab\nShould I use MQTT?\nThe weather was nice.";
        let found = find(note, false);
        assert_eq!(
            found,
            vec![
                ("decision", "We decided to batch uploads every five minutes".into()),
                ("promise", "I'll send Dana the datasheet by Friday".into()),
                ("promise", "order the spare sensor".into()),
            ]
        );
        // In a chat, "I'll paste it" is not a promise; a dated or explicit one is.
        assert!(find("I'll paste the error below", true).is_empty());
        assert_eq!(find("remind me to rotate the keys", true).len(), 1);
        assert!(find("- [ ] pass ownership cached server-side", true).is_empty(), "a pasted checklist in a chat");
        assert!(find("Everything is decided on the server", false).is_empty());
        assert!(find("Note it and keep going with the checks", true).is_empty());
        assert!(find("WHAT TO DO: start play and open the shop", true).is_empty());
        assert!(find("Decision: the user chose option B", true).is_empty());
        assert_eq!(find("Decision: keep the old router", false).len(), 1);
        assert_eq!(find("TODO: renew the domain", true).len(), 1);
        let chat = "# Help\n\n**You**\n\nI'll fix the loader tomorrow\n\n**Claude**\n\nI'll write the tests by Friday\n\n";
        assert_eq!(own_turns(chat).trim(), "I'll fix the loader tomorrow");
        // Compaction summaries and notices filed under "You" by older imports are not the user's.
        let older = "**You**

This session is being continued from a previous conversation. I'll check it today

**You**

<task-notification>I'll wait today</task-notification>

**You**

remind me to renew the domain
";
        assert_eq!(own_turns(older).trim(), "remind me to renew the domain");
    }

    #[test]
    fn lists_marks_done_and_follows_edits() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let add = |source: &str, tier: Tier, text: &str| {
            record
                .import(&[Entry { source, source_ref: text, kind: "note", default_tier: tier, attribution: Attribution::default(), occurred_at: THURSDAY_NOON, content: text }])
                .unwrap()[0]
        };
        add("import", Tier::Authored, "I'll call the landlord tomorrow. We decided to keep the old router.");
        add("browser-history", Tier::Activity, "I'll be there by Friday");
        let open = record.commitments("open", "all", THURSDAY_NOON + 3 * 86_400, 50).unwrap();
        assert_eq!(open.len(), 2, "{open:?}");
        assert_eq!((open[0].kind.as_str(), open[0].overdue), ("promise", true));
        assert!(record.set_commitment_done(open[0].id, true, THURSDAY_NOON).unwrap());
        assert_eq!(record.commitments("open", "promise", THURSDAY_NOON, 50).unwrap().len(), 0);
        assert_eq!(record.commitments("done", "all", THURSDAY_NOON, 50).unwrap().len(), 1);
        // Scanning again adds nothing new.
        assert_eq!(record.scan_commitments().unwrap(), 0);
    }
}
