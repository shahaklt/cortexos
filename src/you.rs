//! You: what the record says about its author, from the author's own words only. Deterministic and
//! local, no model calls.
//!
//! "Your own words" are T1 entries that are not agent transcripts (ai-chat) or OCR. Terms are
//! words of four or more letters outside a stop list, plus adjacent-word pairs. For the period:
//! - first raised: the first time each recurring term appeared (across the whole record, so an
//!   old idea is not reported as new just because the period starts later);
//! - what recurs: terms ranked by the number of distinct days they appear on, with a weekly series;
//! - idea connections: term pairs that share entries more often than chance (PMI over entries).

use crate::Record;
use crate::source::SourceResult;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

const DAY: i64 = 86_400;
const WEEK: i64 = 7 * DAY;
const STOP: &[&str] = &[
    "about", "above", "after", "again", "also", "always", "another", "because", "been", "before", "being", "between",
    "both", "came", "come", "could", "does", "doing", "done", "down", "each", "even", "every", "first", "from", "going",
    "good", "have", "having", "here", "into", "just", "know", "last", "like", "make", "many", "might", "more", "most",
    "much", "must", "need", "never", "next", "only", "other", "over", "really", "same", "should", "since", "some",
    "something", "still", "such", "take", "than", "that", "their", "them", "then", "there", "these", "they", "thing",
    "things", "think", "this", "those", "though", "through", "time", "today", "tomorrow", "very", "want", "well", "were",
    "what", "when", "where", "which", "while", "will", "with", "within", "without", "work", "would", "yesterday", "your",
    "yours", "http", "https", "www", "com", "true", "false", "null",
];

#[derive(Serialize)]
pub struct Theme {
    pub term: String,
    pub first_raised: i64,
    pub last_seen: i64,
    pub entries: usize,
    pub days: usize,
    /// Entries per week across the period, oldest first.
    pub weekly: Vec<u32>,
}

#[derive(Serialize)]
pub struct Connection {
    pub from: String,
    pub to: String,
    pub shared: usize,
    pub weight: f64,
}

#[derive(Serialize)]
pub struct YouReport {
    pub entries: usize,
    pub recurring: Vec<Theme>,
    pub newest_ideas: Vec<Theme>,
    pub connections: Vec<Connection>,
}

fn terms(text: &str) -> HashSet<String> {
    let stop: HashSet<&str> = STOP.iter().copied().collect();
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric() && c != '-' && c != '\'')
        .map(|word| word.trim_matches(|c| c == '-' || c == '\'').to_lowercase())
        .collect();
    let keep = |word: &str| word.chars().count() >= 4 && word.chars().all(char::is_alphabetic) && !stop.contains(word);
    let mut found: HashSet<String> = words.iter().filter(|word| keep(word)).cloned().collect();
    for pair in words.windows(2) {
        if keep(&pair[0]) && keep(&pair[1]) {
            found.insert(format!("{} {}", pair[0], pair[1]));
        }
    }
    found
}

impl Record {
    pub fn you(&self, from: i64, to: i64) -> SourceResult<YouReport> {
        // All of the author's words, so first-raised dates are true to the whole record.
        let rows: Vec<(i64, i64, String)> = self.read(|db| {
            let mut query = db.prepare(
                "SELECT e.id, e.occurred_at, CAST(coalesce(
                     (SELECT v.content FROM entry_versions v WHERE v.entry_id = e.id ORDER BY v.id DESC LIMIT 1),
                     e.content) AS TEXT)
                 FROM entries e
                 WHERE e.tier = 1 AND e.tombstoned = 0 AND e.source NOT IN ('ai-chat', 'ocr')
                 ORDER BY e.occurred_at",
            )?;
            query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get::<_, Option<String>>(2)?.unwrap_or_default())))?.collect()
        })?;
        let weeks = (((to - from).max(1) + WEEK - 1) / WEEK).clamp(1, 260) as usize;
        let mut first: HashMap<String, i64> = HashMap::new();
        let mut in_period: HashMap<String, (usize, HashSet<i64>, i64, Vec<u32>)> = HashMap::new();
        let mut entry_terms: Vec<HashSet<String>> = Vec::new();
        for (_, at, text) in &rows {
            let found = terms(text);
            for term in &found {
                first.entry(term.clone()).or_insert(*at);
            }
            if *at < from || *at >= to {
                continue;
            }
            for term in &found {
                let slot = in_period.entry(term.clone()).or_insert_with(|| (0, HashSet::new(), 0, vec![0; weeks]));
                slot.0 += 1;
                slot.1.insert(at.div_euclid(DAY));
                slot.2 = slot.2.max(*at);
                let week = (((at - from) / WEEK) as usize).min(weeks - 1);
                slot.3[week] += 1;
            }
            entry_terms.push(found);
        }
        let entries = entry_terms.len();
        // A term matters once it appears on at least two days and in three entries.
        let mut themes: Vec<Theme> = in_period
            .into_iter()
            .filter(|(_, (count, days, _, _))| *count >= 3 && days.len() >= 2)
            .map(|(term, (count, days, last, weekly))| Theme {
                first_raised: first[&term],
                last_seen: last,
                entries: count,
                days: days.len(),
                weekly,
                term,
            })
            .collect();
        // Pairs win over their own words when they recur as often: "tide logger" over "logger".
        themes.sort_by(|a, b| b.days.cmp(&a.days).then(b.entries.cmp(&a.entries)).then(a.term.cmp(&b.term)));
        let mut recurring: Vec<Theme> = Vec::new();
        for theme in themes {
            let covered = recurring.iter().any(|kept| {
                kept.term.contains(' ') && kept.term.split(' ').any(|word| word == theme.term) && kept.days >= theme.days
            });
            if !covered {
                recurring.push(theme);
            }
            if recurring.len() == 40 {
                break;
            }
        }
        // Connections among the top themes: pointwise mutual information over entries.
        let top: Vec<&str> = recurring.iter().take(24).map(|theme| theme.term.as_str()).collect();
        let mut pair_counts: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        let mut single: Vec<usize> = vec![0; top.len()];
        for found in &entry_terms {
            let present: Vec<usize> = (0..top.len()).filter(|&index| found.contains(top[index])).collect();
            for &index in &present {
                single[index] += 1;
            }
            for (position, &a) in present.iter().enumerate() {
                for &b in &present[position + 1..] {
                    // A pair and its own words always co-occur; that is not a connection.
                    if top[a].split(' ').any(|word| word == top[b]) || top[b].split(' ').any(|word| word == top[a]) {
                        continue;
                    }
                    *pair_counts.entry((a, b)).or_default() += 1;
                }
            }
        }
        let total = entries.max(1) as f64;
        let mut connections: Vec<Connection> = pair_counts
            .into_iter()
            .filter(|(_, shared)| *shared >= 2)
            .filter_map(|((a, b), shared)| {
                let pmi = ((shared as f64 / total) / ((single[a] as f64 / total) * (single[b] as f64 / total))).ln();
                (pmi > 0.0).then(|| Connection { from: top[a].to_owned(), to: top[b].to_owned(), shared, weight: (pmi / 3.0).min(3.0) })
            })
            .collect();
        connections.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        connections.truncate(60);
        let mut newest_ideas: Vec<Theme> = recurring
            .iter()
            .filter(|theme| theme.first_raised >= from)
            .map(|theme| Theme {
                term: theme.term.clone(),
                first_raised: theme.first_raised,
                last_seen: theme.last_seen,
                entries: theme.entries,
                days: theme.days,
                weekly: theme.weekly.clone(),
            })
            .collect();
        newest_ideas.sort_by(|a, b| b.first_raised.cmp(&a.first_raised));
        newest_ideas.truncate(12);
        Ok(YouReport { entries, recurring, newest_ideas, connections })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribution, Entry, Tier};

    #[test]
    fn recurring_terms_first_dates_and_connections() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let day = 20_000 * DAY;
        let notes = [
            (day - 40 * DAY, "The tide logger drifted again near the harbour wall."),
            (day, "Tide logger calibration against the harbour gauge."),
            (day + DAY, "Recalibrated the tide logger; harbour gauge agrees within a minute."),
            (day + 2 * DAY, "Sourdough starter doubled overnight."),
            (day + 3 * DAY, "Harbour gauge and tide logger now share a clock."),
            (day + 4 * DAY, "Sourdough starter sluggish in the cold kitchen; sourdough starter needs warmth."),
            (day + 5 * DAY, "Fed the sourdough starter twice."),
        ];
        let entries: Vec<Entry<'_>> = notes
            .iter()
            .enumerate()
            .map(|(index, (at, text))| Entry {
                source: "vault",
                source_ref: ["n0", "n1", "n2", "n3", "n4", "n5", "n6"][index],
                kind: "note",
                default_tier: Tier::Authored,
                attribution: Attribution::default(),
                occurred_at: *at,
                content: text,
            })
            .collect();
        record.import(&entries).unwrap();
        // An agent transcript mentioning the same words must not count as the author's words.
        record
            .import(&[Entry {
                source: "ai-chat",
                source_ref: "chat",
                kind: "claude-code-session",
                default_tier: Tier::Authored,
                attribution: Attribution::default(),
                occurred_at: day + DAY,
                content: "quantum quantum quantum quantum",
            }])
            .unwrap();
        let report = record.you(day, day + 7 * DAY).unwrap();
        assert_eq!(report.entries, 6);
        let logger = report.recurring.iter().find(|theme| theme.term == "tide logger").expect("tide logger recurs");
        assert_eq!(logger.first_raised, day - 40 * DAY, "first raised comes from before the period");
        assert_eq!(logger.days, 3);
        assert!(report.recurring.iter().any(|theme| theme.term == "sourdough starter"));
        assert!(!report.recurring.iter().any(|theme| theme.term.contains("quantum")));
        assert!(report.newest_ideas.iter().any(|theme| theme.term == "sourdough starter"));
        assert!(!report.newest_ideas.iter().any(|theme| theme.term == "tide logger"), "an old idea is not new");
        assert!(report
            .connections
            .iter()
            .any(|c| (c.from.contains("harbour") && c.to.contains("logger")) || (c.to.contains("harbour") && c.from.contains("logger"))));
    }
}
