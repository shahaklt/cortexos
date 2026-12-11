//! Context for an agent, from its prompt, in as few tokens as possible.
//!
//! An agent passes the user's request and a token budget. cortexOS decides, with the small local
//! model (Jev-style: a probability per option), which project the request is about and which kinds
//! of knowledge matter (project work, promises, people, time, reading). It gathers only those,
//! adds the records that best match the request by keyword (full-text search) and by meaning
//! (stored embeddings), and returns compact plain-text lines that fit the budget. Every line
//! carries an entry id the agent can expand with `read_entry`, so nothing is sent in full unless
//! it's asked for.
//!
//! Nothing here writes to the record. Without a local model, the same steps run on word overlap.

use crate::Record;
use crate::cortex::profile::Profile;
use crate::source::SourceResult;
use std::collections::HashMap;
use std::path::PathBuf;

pub const DEFAULT_BUDGET: usize = 1200;
/// Budget for `mode: compact` on the `context` tool.
pub const COMPACT_BUDGET: usize = 400;
const LINE: usize = 180;
/// Reciprocal-rank fusion constant: how much lower ranks still count.
const FUSION: f64 = 60.0;

const FACETS: [(&str, &str); 6] = [
    ("world", "the world outside: weather, forecast, rain, temperature, earthquakes, hurricanes, storms, rocket launches, air quality"),
    ("work", "code, a project, bugs, errors, building a feature, continuing work, commands, files, commits, agent sessions"),
    ("promises", "promises, todos, commitments, decisions, deadlines, what I said I would do"),
    ("people", "people, contacts, emails, messages, meetings, who someone is, talking to someone"),
    ("time", "time spent, hours, timesheet, productivity, focus, schedule, when I work best, how long"),
    ("reading", "articles, pages to read, browsing, links, research, downloads, where a file came from"),
];

const STOPWORDS: [&str; 40] = [
    "the", "and", "for", "with", "that", "this", "what", "when", "where", "which", "who", "how", "why", "are", "was",
    "were", "can", "could", "would", "should", "about", "from", "into", "have", "has", "had", "you", "your", "my", "our",
    "please", "make", "need", "want", "just", "then", "them", "they", "there", "help",
];

/// Approximate tokens: about four characters each.
fn tokens(text: &str) -> usize {
    text.len().div_ceil(4)
}

fn line(text: &str) -> String {
    // Tool-call input is JSON: keep the value, not the wrapping (`{"command":"...` → `...`).
    let text = match text.trim_start().strip_prefix("{\"").and_then(|rest| rest.split_once("\":\"")) {
        Some((_, value)) => value,
        None => text,
    };
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= LINE {
        return flat;
    }
    let mut cut: String = flat.chars().take(LINE - 1).collect();
    cut.push('…');
    cut
}

fn day(at: i64) -> String {
    crate::timesheet::civil_day(at.div_euclid(86_400))
}

/// Words worth searching for, without stopwords or FTS5 syntax.
pub(crate) fn search_words(prompt: &str) -> Vec<String> {
    let mut seen = Vec::new();
    for word in prompt.split(|ch: char| !ch.is_alphanumeric() && ch != '_' && ch != '-').map(|word| word.trim_matches('-').to_lowercase()) {
        if word.chars().count() >= 3 && !STOPWORDS.contains(&word.as_str()) && !seen.contains(&word) {
            seen.push(word);
        }
    }
    seen.truncate(12);
    seen
}

/// The line of an entry that matches the most prompt words (its first line when none do).
pub(crate) fn best_line(content: &str, words: &[String]) -> String {
    let lines: Vec<&str> = content.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("**")).collect();
    let score = |line: &str| {
        let lower = line.to_lowercase();
        words.iter().filter(|word| lower.contains(word.as_str())).count()
    };
    let best = lines.iter().copied().max_by_key(|line| score(line)).filter(|line| score(line) > 0);
    line(best.or(lines.first().copied()).unwrap_or_default())
}

struct Budget {
    out: String,
    left: usize,
}

impl Budget {
    fn push(&mut self, text: &str) -> bool {
        let cost = tokens(text) + 1;
        if cost > self.left {
            return false;
        }
        self.out.push_str(text);
        self.out.push('\n');
        self.left -= cost;
        true
    }
}

impl Record {
    /// Where the personal profile is kept: beside the record.
    pub fn profile_path(&self) -> PathBuf {
        self.path.parent().unwrap_or(std::path::Path::new(".")).join("profile.json")
    }

    /// Where estimated token savings are summed: beside the record.
    pub fn savings_path(&self) -> PathBuf {
        self.path.parent().unwrap_or(std::path::Path::new(".")).join("savings.json")
    }

    /// Hybrid search: full-text and embedding ranks fused, entries in `project` lifted.
    fn evidence(&self, prompt: &str, words: &[String], project: Option<i64>, limit: usize) -> SourceResult<Vec<i64>> {
        let mut scores: HashMap<i64, f64> = HashMap::new();
        if !words.is_empty() {
            let query = words.iter().map(|word| format!("\"{word}\"")).collect::<Vec<_>>().join(" OR ");
            for (rank, id) in self.search(&query, 40).unwrap_or_default().into_iter().enumerate() {
                *scores.entry(id).or_default() += 1.0 / (FUSION + rank as f64);
            }
        }
        if let Some(model) = self.local_model_name()
            && let Ok(query) = crate::decider::embed(&model, true, &[prompt])
        {
            let vectors: Vec<(i64, Vec<u8>)> = self.read(|db| {
                let mut statement = db.prepare(
                    "SELECT v.entry_id, v.vector FROM embeddings v JOIN entries e ON e.id = v.entry_id WHERE v.model = ?1 AND e.tombstoned = 0",
                )?;
                statement.query_map([&model], |row| Ok((row.get(0)?, row.get(1)?)))?.collect()
            })?;
            let mut ranked: Vec<(i64, f32)> =
                vectors.iter().map(|(id, bytes)| (*id, crate::decider::cosine(&query[0], &crate::decider::dequantize(bytes)))).collect();
            ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
            for (rank, (id, similarity)) in ranked.into_iter().take(40).enumerate() {
                if similarity > 0.5 {
                    *scores.entry(id).or_default() += 1.0 / (FUSION + rank as f64);
                }
            }
        }
        if let Some(project) = project {
            for (id, score) in scores.iter_mut() {
                if self.entry_project(*id)? == Some(project) {
                    *score *= 1.5;
                }
            }
        }
        let mut ranked: Vec<(i64, f64)> = scores.into_iter().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.0.cmp(&a.0)));
        Ok(ranked.into_iter().take(limit).map(|(id, _)| id).collect())
    }

    /// The project a prompt is about: named outright, or the local model's best match.
    fn prompt_project(&self, prompt: &str) -> SourceResult<Option<(i64, String, f64)>> {
        let projects: Vec<(i64, String, String)> = self.read(|db| {
            let mut statement = db.prepare("SELECT id, name, description FROM projects WHERE status IN ('active', 'proposed') ORDER BY id")?;
            statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect()
        })?;
        let lower = prompt.to_lowercase();
        if let Some((id, name, _)) = projects.iter().filter(|(_, name, _)| name.chars().count() >= 3 && search_words(&lower).contains(&name.to_lowercase())).max_by_key(|(_, name, _)| name.len()) {
            return Ok(Some((*id, name.clone(), 1.0)));
        }
        if projects.is_empty() || self.local_model_name().is_none() {
            return Ok(None);
        }
        let options: Vec<String> = projects
            .iter()
            .map(|(_, name, description)| if description.is_empty() || description.starts_with("Found by cortexOS") { name.clone() } else { format!("{name}: {description}") })
            .collect();
        let decision = self.decide("Which project is this request about?", prompt, &options, Some(crate::autotag::NONE_AT));
        Ok(decision.best().filter(|(best, p)| *best < projects.len() && *p >= 0.5).map(|(best, p)| (projects[best].0, projects[best].1.clone(), p)))
    }

    /// Plain-text context for an agent's prompt, within about `budget` tokens.
    pub fn brief(&self, prompt: &str, budget: usize, now: i64) -> SourceResult<String> {
        let budget = budget.clamp(200, 8000);
        let words = search_words(prompt);
        let project = self.prompt_project(prompt)?;
        let options: Vec<String> = FACETS.iter().map(|(name, description)| format!("{name}: {description}")).collect();
        let decision = self.decide("What kind of knowledge does this request need?", prompt, &options, None);
        let top = decision.best().map_or(0.0, |(_, p)| p);
        let mut facets: Vec<(usize, f64)> = decision.probabilities.iter().copied().enumerate().filter(|(_, p)| *p >= top * 0.6).collect();
        facets.sort_by(|a, b| b.1.total_cmp(&a.1));
        facets.truncate(2);

        let mut out = Budget { out: String::new(), left: budget };
        out.push(&format!("cortexOS context for: {} (expand any #id with read_entry)", line(prompt)));
        // The profile takes at most a quarter of the budget. A profile file that cannot be read must not break every brief.
        let profile = Profile::load(&self.profile_path()).unwrap_or_default().render(budget / 4);
        if !profile.is_empty() {
            out.push(&profile);
        }
        if let Some((_, name, p)) = &project {
            out.push(&format!("Project: {name}{}", if *p < 1.0 { format!(" (match {:.0}%)", p * 100.0) } else { String::new() }));
        }
        // Facets get up to about half the budget; matching records get the rest.
        let facet_budget = budget / 2;
        let start_left = out.left;
        for (facet, _) in &facets {
            if start_left - out.left >= facet_budget {
                break;
            }
            match FACETS[*facet].0 {
                "work" => {
                    let target = project.as_ref().map(|(_, name, _)| name.as_str()).unwrap_or_default();
                    if target.is_empty() {
                        continue;
                    }
                    let pack = self.context_pack(target, now - 14 * 86_400, 3)?;
                    let mut lines = Vec::new();
                    for (section, label) in [("agent_work", "agent"), ("notes", "note"), ("commits", "commit")] {
                        for item in pack[section].as_array().into_iter().flatten().take(3) {
                            lines.push(format!("- #{} {label}: {}", item["id"], line(item["preview"].as_str().unwrap_or_default())));
                        }
                    }
                    for item in pack["commands"]["failed"].as_array().into_iter().flatten().take(2) {
                        lines.push(format!("- #{} failed: {}", item["id"], line(item["preview"].as_str().unwrap_or_default())));
                    }
                    for item in pack["files"].as_array().into_iter().flatten().take(4) {
                        lines.push(format!("- file {} ({} changes)", item["path"].as_str().unwrap_or_default(), item["changes"]));
                    }
                    if !lines.is_empty() {
                        out.push(&format!("Recent work in {target}:"));
                    }
                    for text in lines {
                        out.push(&text);
                    }
                }
                "promises" => {
                    let open = self.commitments("open", "all", now, 200)?;
                    let relevant: Vec<_> = open
                        .iter()
                        .filter(|c| words.iter().any(|word| c.text.to_lowercase().contains(word.as_str())) || c.overdue || c.due.is_some_and(|due| due - now < 3 * 86_400))
                        .take(6)
                        .collect();
                    let shown = if relevant.is_empty() { open.iter().take(4).collect() } else { relevant };
                    if !shown.is_empty() {
                        out.push(&format!("Open promises and decisions ({} open in all):", open.len()));
                    }
                    for c in shown {
                        let due = c.due.map(|due| format!(" due {}{}", day(due), if c.overdue { " OVERDUE" } else { "" })).unwrap_or_default();
                        out.push(&format!("- #{} {}{due}: {}", c.entry_id, c.kind, line(&c.text)));
                    }
                }
                "people" => {
                    let people = self.people(now, 500)?;
                    let named: Vec<_> = people
                        .iter()
                        .filter(|person| person.name.split_whitespace().any(|part| part.chars().count() >= 3 && words.contains(&part.to_lowercase())))
                        .take(3)
                        .collect();
                    for person in named {
                        out.push(&format!(
                            "- {}{}: last contact {}, {} times via {}",
                            person.name,
                            person.address.as_ref().map(|a| format!(" <{a}>")).unwrap_or_default(),
                            day(person.last_contact),
                            person.contacts,
                            person.channels.join("/")
                        ));
                    }
                }
                "time" => {
                    let sheet = self.timesheet(now - 7 * 86_400, now, crate::habits::local_utc_offset_minutes())?;
                    let hours: Vec<String> = sheet.projects.iter().take(5).map(|(name, s)| format!("{name} {:.1}h", *s as f64 / 3600.0)).collect();
                    if !hours.is_empty() {
                        out.push(&format!("Last 7 days: {} (total {:.1}h)", hours.join(", "), sheet.total_seconds as f64 / 3600.0));
                    }
                    for summary in self.best_hours(now, 8, crate::habits::local_utc_offset_minutes())?.summary.iter().take(2) {
                        out.push(&format!("- {summary}"));
                    }
                }
                "world" => {
                    let items = self.global_items(None, 8)?;
                    if !items.is_empty() {
                        out.push("World (public feeds):");
                    }
                    for item in items {
                        out.push(&format!("- {} {}: {}{}", day(item.at), item.source, item.title, if item.detail.is_empty() { String::new() } else { format!(" ({})", item.detail) }));
                    }
                }
                "reading" => {
                    for page in self.reading_queue(now, 4)? {
                        out.push(&format!("- to read: {} ({}x) {}", line(&page.title), page.times_opened, page.url));
                    }
                }
                _ => {}
            }
        }
        // The records that best match the request, as long as the budget lasts.
        let ids = self.evidence(prompt, &words, project.as_ref().map(|(id, ..)| *id), 30)?;
        if !ids.is_empty() {
            out.push("Matching records:");
        }
        let mut shown = 0;
        for id in ids {
            let Some(entry) = self.canvas_preview(id)? else { continue };
            if !out.push(&format!("- #{id} {} {}: {}", day(entry.occurred_at), entry.source, best_line(&entry.content, &words))) {
                break;
            }
            shown += 1;
        }
        if shown == 0 && project.is_none() && facets.is_empty() {
            out.push("Nothing in the record matches this request.");
        }
        out.push("More through call: person, promises, timesheet, best_hours, reading_queue, past_fix, context_pack, search.");
        Ok(out.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribution, Entry, Tier};

    #[test]
    fn words_and_lines() {
        assert_eq!(search_words("Can you fix the sensor calibration bug in harbour?"), vec!["fix", "sensor", "calibration", "bug", "harbour"]);
        assert_eq!(best_line("**You**\nhello\nthe calibration is off by 3 cm\nbye", &["calibration".into()]), "the calibration is off by 3 cm");
        assert_eq!(line(&"x".repeat(400)).chars().count(), LINE);
        assert_eq!(line(r#"{"command":"cargo test --release","timeout":900}"#), r#"cargo test --release","timeout":900}"#);
    }

    #[test]
    fn a_brief_names_the_project_finds_records_and_keeps_to_budget() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let now = 2_000_000_000;
        record.writer.lock().unwrap().execute("INSERT INTO projects (id, name, root_paths, status) VALUES (1, 'Harbour', '[]', 'active')", []).unwrap();
        let add = |at: i64, text: &str| {
            record.import(&[Entry { source: "import", source_ref: text, kind: "note", default_tier: Tier::Authored, attribution: Attribution::default(), occurred_at: at, content: text }]).unwrap()[0]
        };
        let fix = add(now - 3000, "The calibration offset came from the gland seal; replaced the O-ring and it holds at 0.2 cm.");
        add(now - 2000, "I'll send the calibration notes to the lab by 2033-05-20.");
        for i in 0..200 {
            add(now - 10_000 - i, &format!("Unrelated diary line number {i} about lunch and the weather and other things entirely"));
        }
        let text = record.brief("Why is the harbour sensor calibration off again?", 400, now).unwrap();
        assert!(text.contains("Project: Harbour"), "{text}");
        assert!(text.contains(&format!("#{fix}")), "{text}");
        assert!(!text.contains("lunch"), "{text}");
        assert!(tokens(&text) <= 400, "{} tokens", tokens(&text));
        let tiny = record.brief("calibration", 200, now).unwrap();
        assert!(tokens(&tiny) <= 200);
    }
}
