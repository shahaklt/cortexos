//! Node tags: every entry gets a topic and a few keywords, so coding agents can find things by a
//! one-line listing without reading entries, and the anatomy view has a place in the brain for
//! entries that were never filed in a folder.
//!
//! Tool calls and shell commands are tagged by rules (there are thousands, and rules are enough).
//! Everything else is tagged by a small model on this computer through Ollama; without one, rules
//! are used and the entry is asked about again once a model is there.

use crate::Record;
use crate::source::SourceResult;
use rusqlite::params;
use serde::Serialize;
use serde_json::json;

pub const TOPICS: [&str; 10] = ["code", "ai-agents", "research", "school", "writing", "design", "games", "business", "system", "personal"];
const SMALL_MODEL: &str = "qwen2.5-coder:1.5b";
const EXCERPT: usize = 700;
const SYSTEM: &str = "You label one item from a person's computer. Reply with JSON only: \
topic (what it is about), keywords (2 to 5 short lowercase search words), summary (at most 12 words).";

#[derive(Debug, Default, Serialize)]
pub struct TagPass {
    pub by_model: usize,
    pub by_rules: usize,
    pub model: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Node {
    pub id: i64,
    pub topic: String,
    pub title: String,
    pub summary: String,
    pub tags: String,
}

/// The model to tag with: the one chosen with CORTEXOS_TAG_MODEL, else the small coder model if
/// it is installed. Never downloads anything.
pub fn model() -> Option<String> {
    let wanted = std::env::var("CORTEXOS_TAG_MODEL").unwrap_or_else(|_| SMALL_MODEL.into());
    (wanted != "off" && crate::cortex::router::installed_models().contains(&wanted)).then_some(wanted)
}

fn rule_topic(source: &str, text: &str) -> &'static str {
    let lower = text.chars().take(EXCERPT).collect::<String>().to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    match source {
        "ai-chat" | "ai-chat-tool" | "agent" | "skills" => "ai-agents",
        "git" | "shell-history" if has(&["brew ", "launchctl", "diskutil", "sudo "]) => "system",
        "git" | "shell-history" => "code",
        "downloads" if has(&[".pdf", "essay", "lab"]) => "school",
        "day-digest" | "file-events" => "system",
        _ if has(&["fn ", "def ", "const ", "import ", "```"]) => "code",
        _ => "personal",
    }
}

/// The words of a file name or first line, as keywords.
fn rule_words(title: &str) -> String {
    let mut words: Vec<String> = title.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 2).map(str::to_lowercase).collect();
    words.dedup();
    words.truncate(5);
    words.join(" ")
}

fn ask(model: &str, text: &str) -> Option<(String, String, String)> {
    let schema = json!({"type": "object", "required": ["topic", "keywords", "summary"], "properties": {
        "topic": {"type": "string", "enum": TOPICS},
        "keywords": {"type": "array", "maxItems": 5, "items": {"type": "string"}},
        "summary": {"type": "string"}}});
    let reply = crate::local_model::generate(model, SYSTEM, text, schema, None).ok()?;
    let topic = reply["topic"].as_str().filter(|t| TOPICS.contains(t))?.to_owned();
    let words: Vec<&str> = reply["keywords"].as_array()?.iter().filter_map(|w| w.as_str()).take(5).collect();
    let summary: String = reply["summary"].as_str()?.split_whitespace().take(14).collect::<Vec<_>>().join(" ");
    Some((topic, words.join(" ").to_lowercase().chars().take(120).collect(), summary.chars().take(120).collect()))
}

impl Record {
    /// Tags up to `limit` untagged entries, newest first. `free` returns why to stop, if the
    /// computer is wanted for something else.
    pub fn tag_nodes(&self, model: Option<&str>, limit: usize, now: i64, free: &mut dyn FnMut() -> Option<String>, progress: &dyn Fn(usize, usize)) -> SourceResult<TagPass> {
        let wanted = model.unwrap_or("rules").to_owned();
        let todo: Vec<(i64, String, String, Vec<u8>)> = self.read(|db| {
            let mut statement = db.prepare(
                "SELECT e.id, e.source, e.source_ref, coalesce(substr(CAST(e.content AS BLOB), 1, 2800), x'') FROM entries e
                 LEFT JOIN node_tags t ON t.entry_id = e.id
                 WHERE e.tombstoned = 0 AND (t.entry_id IS NULL OR (t.model = 'pending' AND ?1 <> 'rules'))
                 ORDER BY e.occurred_at DESC LIMIT ?2",
            )?;
            statement.query_map(params![wanted, limit as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect()
        })?;
        let mut pass = TagPass { model: model.map(str::to_owned), ..TagPass::default() };
        let total = todo.len();
        for (done, (id, source, origin, content)) in todo.into_iter().enumerate() {
            if done % 50 == 0 {
                progress(done, total);
                if free().is_some() {
                    break;
                }
            }
            // Secrets never reach the model, the summary or the keywords.
            let text: String = crate::secret_screen::mask(&String::from_utf8_lossy(&content)).chars().take(EXCERPT).collect();
            let title: String = text.lines().map(|l| l.trim_start_matches(['#', ' ', '*'])).find(|l| !l.is_empty()).unwrap_or_default().chars().take(90).collect();
            let name = origin.rsplit(['/', '\\']).next().unwrap_or_default();
            let routine = matches!(source.as_str(), "ai-chat-tool" | "shell-history" | "skills" | "file-events");
            let asked = model.filter(|_| !routine).and_then(|m| ask(m, &format!("Source: {source}\nName: {name}\n\n{text}")).map(|a| (m.to_owned(), a)));
            let (by, (topic, tags, summary)) = match asked {
                Some(found) => {
                    pass.by_model += 1;
                    found
                }
                None => {
                    pass.by_rules += 1;
                    let by = if routine || model.is_some() { "rules" } else { "pending" };
                    (by.to_owned(), (rule_topic(&source, &text).to_owned(), rule_words(&format!("{name} {title}")), title.clone()))
                }
            };
            self.writer.lock().unwrap().execute(
                "INSERT INTO node_tags(entry_id, topic, tags, summary, model, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(entry_id) DO UPDATE SET topic = ?2, tags = ?3, summary = ?4, model = ?5, at = ?6",
                params![id, topic, tags, summary, by, now],
            )?;
        }
        Ok(pass)
    }

    /// Tagged entries matching every word of `query` (topic, keywords or summary), newest first.
    pub fn nodes(&self, query: &str, limit: u32) -> SourceResult<Vec<Node>> {
        let words: Vec<String> = query.split_whitespace().take(6).map(|w| format!("%{}%", w.to_lowercase().replace(['%', '_'], ""))).collect();
        let clause: String = (0..words.len()).map(|i| format!(" AND (t.topic || ' ' || t.tags || ' ' || lower(t.summary)) LIKE ?{}", i + 2)).collect();
        let sql = format!("SELECT e.id, t.topic, e.source, t.summary, t.tags FROM node_tags t JOIN entries e ON e.id = t.entry_id WHERE e.tombstoned = 0{clause} ORDER BY e.occurred_at DESC LIMIT ?1");
        let mut values = vec![rusqlite::types::Value::Integer(limit.clamp(1, 100) as i64)];
        values.extend(words.into_iter().map(rusqlite::types::Value::Text));
        Ok(self.read(|db| {
            let mut statement = db.prepare(&sql)?;
            statement.query_map(rusqlite::params_from_iter(values), |r| Ok(Node { id: r.get(0)?, topic: r.get(1)?, title: r.get(2)?, summary: r.get(3)?, tags: r.get(4)? }))?.collect()
        })?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nodes_are_tagged_once_found_by_words_and_placed_by_topic() {
        let dir = tempfile::tempdir().unwrap();
        let record = Record::open(&dir.path().join("record.db")).unwrap();
        let note = dir.path().join("rocket-engine.md");
        std::fs::write(&note, "# Rocket engine notes\nfuel pump design").unwrap();
        record.import_documents(&[note]).unwrap();
        let pass = record.tag_nodes(None, 100, 5, &mut || None, &|_, _| {}).unwrap();
        assert_eq!((pass.by_model, pass.by_rules), (0, 1));
        assert_eq!(record.tag_nodes(None, 100, 6, &mut || None, &|_, _| {}).unwrap().by_rules, 0, "not tagged twice");
        assert_eq!(record.nodes("rocket engine", 10).unwrap().len(), 1);
        assert!(record.nodes("submarine", 10).unwrap().is_empty());
        let point = &record.brain_points().unwrap()[0];
        assert_eq!((point.folder_id, point.region.as_str()), (None, "personal"));
    }
}
