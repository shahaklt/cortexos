//! Learn: study sets from promoted entries. Anything the user promoted (an activity entry, a rung,
//! a moment) is something they chose to keep; Learn turns those into cloze cards grouped by folder
//! and schedules them with a small SM-2 style scheduler. Cards are derived deterministically from
//! the entry's latest text; review state lives in its own table and never edits the entry.

use crate::Record;
use crate::source::SourceResult;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;

const DAY: i64 = 86_400;

#[derive(Serialize, Clone, Debug)]
pub struct Card {
    pub entry_id: i64,
    pub prompt: String,
    pub answer: String,
    pub context: String,
    pub due_at: i64,
    pub interval_days: i64,
    pub reviews: i64,
}

/// A cloze from the first sentence that has a word worth recalling: the longest word of at least
/// six letters that appears least often in the text (ties go to the earliest). Deterministic.
pub(crate) fn cloze(text: &str) -> Option<(String, String)> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        if !word.is_empty() {
            *counts.entry(word.to_lowercase()).or_default() += 1;
        }
    }
    let sentences = text.split(['.', '!', '?', '\n']).map(str::trim).filter(|s| s.split_whitespace().count() >= 4);
    for sentence in sentences {
        let sentence = sentence.trim_start_matches('#').trim();
        let best = sentence
            .split(|c: char| !c.is_alphanumeric())
            .enumerate()
            .filter(|(_, word)| word.chars().count() >= 6 && word.chars().all(char::is_alphabetic))
            .min_by_key(|(index, word)| (counts[&word.to_lowercase()], std::cmp::Reverse(word.chars().count()), *index));
        if let Some((_, word)) = best {
            let prompt = sentence.replacen(word, &"_".repeat(word.chars().count().min(12)), 1);
            return Some((prompt, word.to_owned()));
        }
    }
    None
}

impl Record {
    pub fn learn_action(&self, request: Value, now: i64) -> SourceResult<Value> {
        match request["action"].as_str().ok_or("Expected a learn action")? {
            "sets" => {
                let cards = self.learn_cards(None, now)?;
                let mut sets: Vec<(String, String, usize, usize)> = Vec::new();
                for (key, name, card) in cards {
                    let due = usize::from(card.due_at <= now);
                    match sets.iter_mut().find(|set| set.0 == key) {
                        Some(set) => {
                            set.2 += 1;
                            set.3 += due;
                        }
                        None => sets.push((key, name, 1, due)),
                    }
                }
                sets.sort_by(|a, b| b.3.cmp(&a.3).then(a.1.to_lowercase().cmp(&b.1.to_lowercase())));
                Ok(json!({"sets": sets.into_iter().map(|(key, name, cards, due)|
                    json!({"key": key, "name": name, "cards": cards, "due": due})).collect::<Vec<_>>()}))
            }
            "cards" => {
                let set = request["set"].as_str().ok_or("Expected a set key")?;
                let mut cards: Vec<Card> = self.learn_cards(Some(set), now)?.into_iter().map(|(_, _, card)| card).collect();
                // Due cards first, oldest due first; then the rest by when they come due.
                cards.sort_by_key(|card| (card.due_at > now, card.due_at, card.entry_id));
                Ok(json!({"set": set, "cards": cards}))
            }
            "grade" => {
                let entry = request["entry_id"].as_i64().ok_or("Expected entry_id")?;
                let grade = request["grade"].as_str().ok_or("Expected grade")?;
                Ok(serde_json::to_value(self.learn_grade(entry, grade, now)?)?)
            }
            _ => Err("Expected sets, cards or grade".into()),
        }
    }

    /// Promoted entries as cards with their set (folder) key and name.
    fn learn_cards(&self, set: Option<&str>, now: i64) -> SourceResult<Vec<(String, String, Card)>> {
        let rows: Vec<(i64, String, Option<i64>, Option<String>, Option<i64>, Option<i64>, Option<i64>)> = self.read(|db| {
            let mut query = db.prepare(
                "WITH promoted AS (
                     SELECT entry_id FROM entry_promotions
                     UNION SELECT entry_id FROM moment_promotions WHERE entry_id IS NOT NULL
                 )
                 SELECT e.id,
                        CAST(coalesce((SELECT v.content FROM entry_versions v WHERE v.entry_id = e.id ORDER BY v.id DESC LIMIT 1), e.content) AS TEXT),
                        f.id, f.name, r.due_at, r.interval_days, r.reviews
                 FROM promoted p JOIN entries e ON e.id = p.entry_id
                 LEFT JOIN (SELECT entry_id, min(folder_id) AS folder_id FROM entry_folders GROUP BY entry_id) ef ON ef.entry_id = e.id
                 LEFT JOIN folders f ON f.id = ef.folder_id
                 LEFT JOIN learn_reviews r ON r.entry_id = e.id
                 WHERE e.tombstoned = 0",
            )?;
            query
                .query_map([], |row| Ok((row.get(0)?, row.get::<_, Option<String>>(1)?.unwrap_or_default(), row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?)))?
                .collect()
        })?;
        let mut cards = Vec::new();
        for (id, text, folder, folder_name, due, interval, reviews) in rows {
            let key = folder.map_or_else(|| "inbox".to_owned(), |id| format!("folder:{id}"));
            if set.is_some_and(|set| set != key) {
                continue;
            }
            let text = crate::secret_screen::mask(&text).into_owned();
            let Some((prompt, answer)) = cloze(&text) else { continue };
            let context: String = text.chars().take(600).collect();
            cards.push((
                key,
                folder_name.unwrap_or_else(|| "Inbox".to_owned()),
                Card { entry_id: id, prompt, answer, context, due_at: due.unwrap_or(now), interval_days: interval.unwrap_or(0), reviews: reviews.unwrap_or(0) },
            ));
        }
        Ok(cards)
    }

    /// SM-2 style: again resets to one day, hard grows slowly, good doubles-and-a-half, easy more.
    fn learn_grade(&self, entry: i64, grade: &str, now: i64) -> SourceResult<Card> {
        let factor = match grade {
            "again" => 0.0,
            "hard" => 1.2,
            "good" => 2.5,
            "easy" => 3.5,
            _ => return Err("Grade is again, hard, good or easy".into()),
        };
        let writer = self.writer.lock().unwrap();
        let promoted: bool = writer.query_row(
            "SELECT EXISTS(SELECT 1 FROM entry_promotions WHERE entry_id = ?1)
                 OR EXISTS(SELECT 1 FROM moment_promotions WHERE entry_id = ?1)",
            [entry],
            |row| row.get(0),
        )?;
        if !promoted {
            return Err("Only promoted entries are studied".into());
        }
        let (interval, reviews): (i64, i64) = writer
            .query_row("SELECT interval_days, reviews FROM learn_reviews WHERE entry_id = ?1", [entry], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?
            .unwrap_or((0, 0));
        let next = if factor == 0.0 { 1 } else { ((interval.max(1) as f64) * factor).round().max(1.0) as i64 }.min(365);
        let due = now + next * DAY;
        writer.execute(
            "INSERT INTO learn_reviews(entry_id, due_at, interval_days, reviews, last_grade, reviewed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(entry_id) DO UPDATE SET due_at = excluded.due_at, interval_days = excluded.interval_days,
                 reviews = excluded.reviews, last_grade = excluded.last_grade, reviewed_at = excluded.reviewed_at",
            params![entry, due, next, reviews + 1, grade, now],
        )?;
        Ok(Card { entry_id: entry, prompt: String::new(), answer: String::new(), context: String::new(), due_at: due, interval_days: next, reviews: reviews + 1 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribution, Entry, Tier};

    #[test]
    fn cloze_blanks_a_distinctive_word() {
        let (prompt, answer) = cloze("# Tides\n\nThe harbour gauge lags the prediction by thirty minutes.").unwrap();
        assert_eq!(answer, "prediction");
        assert!(prompt.contains("__________") && !prompt.contains("prediction"));
        assert!(cloze("too short").is_none());
    }

    #[test]
    fn promoted_entries_become_scheduled_cards() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let ids = record
            .import(&[
                Entry { source: "shell-live", source_ref: "a", kind: "command", default_tier: Tier::Activity,
                        attribution: Attribution::default(), occurred_at: 10,
                        content: "Calibrated the tide logger against the harbour reference gauge" },
                Entry { source: "shell-live", source_ref: "b", kind: "command", default_tier: Tier::Activity,
                        attribution: Attribution::default(), occurred_at: 11, content: "Ignored activity that nobody promoted at all" },
            ])
            .unwrap();
        assert!(record.promote_entry(ids[0]).unwrap());
        let now = 1_000_000;
        let sets = record.learn_action(json!({"action": "sets"}), now).unwrap();
        assert_eq!(sets["sets"][0]["cards"], 1);
        assert_eq!(sets["sets"][0]["due"], 1);
        let cards = record.learn_action(json!({"action": "cards", "set": "inbox"}), now).unwrap();
        assert_eq!(cards["cards"][0]["entry_id"], ids[0]);
        let graded = record.learn_action(json!({"action": "grade", "entry_id": ids[0], "grade": "good"}), now).unwrap();
        assert_eq!(graded["interval_days"], 3);
        let again = record.learn_action(json!({"action": "grade", "entry_id": ids[0], "grade": "good"}), now).unwrap();
        assert_eq!(again["interval_days"], 8);
        let sets = record.learn_action(json!({"action": "sets"}), now).unwrap();
        assert_eq!(sets["sets"][0]["due"], 0, "graded card is no longer due");
        assert!(record.learn_action(json!({"action": "grade", "entry_id": ids[1], "grade": "good"}), now).is_err());
    }
}
