//! A decision log that argues back: decisions and lessons agents recorded ("use SQLite, not
//! Postgres", "never use unwrap in handlers") are checked against each new task. When a task
//! mentions something a decision rejected, the run says so before acting and the agents are told
//! to raise it instead of silently going against it.
//! Limit: phrase matching on the words "not", "instead of", "never", "don't use", "avoid". A
//! decision written another way is not seen, and a false alarm only costs a line of text.

use crate::Record;
use crate::agent_memory::EventFilter;
use regex::Regex;

const SKIP: [&str; 14] = ["the", "any", "more", "longer", "that", "this", "when", "without", "needed", "need", "again", "one", "it", "them"];

/// Things a decision text says not to use.
pub fn rejected_terms(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let word = r"([a-z0-9][a-z0-9.+#_-]{2,})";
    let patterns = [
        (format!(r"(?:use|using|chose|choose|went with|go with)\s+{word}[,;]?\s+(?:not|instead of|rather than|over)\s+{word}"), 2),
        (format!(r"{word}\s+(?:instead of|rather than)\s+{word}"), 2),
        (format!(r"(?:never|don't|dont|do not|avoid)\s+(?:use\s+|using\s+)?{word}"), 1),
    ];
    let mut out: Vec<String> = Vec::new();
    for (pattern, group) in patterns {
        let Ok(re) = Regex::new(&pattern) else { continue };
        for caps in re.captures_iter(&lower) {
            if let Some(term) = caps.get(group).map(|m| m.as_str().trim_matches(|c| c == '.' || c == ',').to_owned()) {
                if !SKIP.contains(&term.as_str()) && !out.contains(&term) {
                    out.push(term);
                }
            }
        }
    }
    out
}

fn mentions(task: &str, term: &str) -> bool {
    let lower = task.to_lowercase();
    let Ok(re) = Regex::new(&format!(r"(^|[^a-z0-9]){}([^a-z0-9]|$)", regex::escape(term))) else { return false };
    let hits: Vec<_> = re.find_iter(&lower).collect();
    // "remove X", "without X", "migrate off X", "replace X": the task is moving away from it.
    let leaving = Regex::new(&format!(r"(remove|without|replace|drop|migrate (off|away from)|get rid of|stop using)\s+(the\s+)?{}", regex::escape(term))).is_ok_and(|r| r.is_match(&lower));
    !hits.is_empty() && !leaving
}

/// Recorded decisions this task seems to go against, as short sentences.
pub fn conflicts(record: &Record, project: Option<i64>, task: &str, now: i64) -> Vec<String> {
    let mut out = Vec::new();
    for kind in ["decision", "lesson"] {
        let filter = EventFilter { kind: Some(kind), project_id: project, since: now - 365 * 86_400, limit: 40, ..Default::default() };
        for event in record.agent_events(&filter, true).unwrap_or_default() {
            let text = event["text"].as_str().unwrap_or_default();
            let summary: String = text.lines().next().unwrap_or_default().chars().take(160).collect();
            for term in rejected_terms(&summary) {
                if mentions(task, &term) && out.len() < 3 {
                    out.push(format!("a recorded {kind} says \"{summary}\", but this task mentions {term}"));
                    break;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_technologies_are_extracted_from_decisions() {
        assert_eq!(rejected_terms("We use SQLite, not Postgres"), vec!["postgres"]);
        assert_eq!(rejected_terms("Chose rustls instead of openssl for builds"), vec!["openssl"]);
        assert_eq!(rejected_terms("Never use unwrap in request handlers"), vec!["unwrap"]);
        assert!(rejected_terms("Run the tests with TZ=UTC").is_empty());
    }

    #[test]
    fn a_task_that_goes_against_a_decision_is_flagged_but_moving_away_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let record = Record::open(&dir.path().join("r.db")).unwrap();
        let event = crate::agent_memory::Event { kind: "decision", summary: "We use SQLite, not Postgres, so the app stays one file", outcome: None, files: vec![], commands: vec![], next_steps: None, project_path: None };
        record.log_agent_event("t", &event, 1000).unwrap();
        let hit = conflicts(&record, None, "add a Postgres connection pool", 2000);
        assert_eq!(hit.len(), 1, "{hit:?}");
        assert!(hit[0].contains("postgres"));
        assert!(conflicts(&record, None, "remove postgres from the docs", 2000).is_empty());
        assert!(conflicts(&record, None, "speed up the sqlite queries", 2000).is_empty());
    }
}
