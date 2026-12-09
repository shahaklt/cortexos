//! The router: a small local model reads the request and answers with a label, as in Arch-Router
//! (a ~1.5B model that outputs only a routing label) and RouteLLM (cheap model for easy work,
//! strong model for hard work). The label is two numbers: how hard (1-4) and whether files must
//! change. It runs on Ollama, free and offline, costs about 0.3 s once warm and ~150 tokens of
//! local compute, and never uses subscription usage.
//!
//! A tiny model alone is easy to fool, so its answer is checked against the instant heuristic in
//! `difficulty`: they agree or differ by one level, the model wins; further apart, the middle
//! (rounded up, because a too-weak model costs a retry and a too-strong one only costs money).
//! With no Ollama or no model, the heuristic routes alone.

use super::difficulty::{Assessment, Level};
use super::models::Config;
use serde_json::{Value, json};
use std::time::Duration;

pub const BASE: &str = "http://127.0.0.1:11434";

#[derive(Debug, PartialEq)]
pub struct Route {
    pub level: Level,
    pub edits: bool,
    /// `router model name` or `heuristic`.
    pub by: String,
    pub note: String,
}

const SYSTEM: &str = "You route coding requests. Reply with JSON only: {\"level\":N,\"edits\":B}.\n\
level: 1 trivial (lookup, rename, explain a line, tiny edit); 2 standard (one clear change or question about one area); \
3 hard (several files, debugging, design with tradeoffs); 4 very hard (architecture, large refactor, deep reasoning).\n\
edits: true when files must be created or changed, false for questions, explanations, reviews and summaries.";

/// Models installed in the local Ollama, if it is running. Fast (300 ms cap) so detection never hangs.
pub fn installed_models() -> Vec<String> {
    let reply = ureq::get(&format!("{BASE}/api/tags")).timeout(Duration::from_millis(300)).call().ok().and_then(|r| serde_json::from_str::<Value>(&r.into_string().ok()?).ok());
    reply.and_then(|v| v["models"].as_array().map(|a| a.iter().filter_map(|m| m["name"].as_str().map(str::to_owned)).collect())).unwrap_or_default()
}

/// Whether the request asks for changes, judged from its words.
pub fn guess_edits(task: &str) -> bool {
    let lower = task.to_lowercase();
    const VERBS: [&str; 18] = ["fix", "add ", "implement", "change", "rename", "refactor", "write ", "create", "update", "remove", "delete", "migrate", "build", "make ", "replace", "move ", "install", "set up"];
    VERBS.iter().any(|v| lower.contains(v)) && !(lower.starts_with("explain") || lower.starts_with("what ") || lower.starts_with("why ") || lower.starts_with("how does"))
}

/// Reads the model's label. Lenient: first `{` to last `}`, level clamped to 1-4.
pub fn parse(text: &str) -> Option<(Level, bool)> {
    let value: Value = serde_json::from_str(text.get(text.find('{')?..=text.rfind('}')?)?).ok()?;
    let level = value["level"].as_i64().or_else(|| value["level"].as_str().and_then(|s| s.parse().ok()))?;
    Some((Level::from_number(level), value["edits"].as_bool().unwrap_or(true)))
}

/// Merges the model's level with the heuristic's.
pub fn combine(model: Level, heuristic: Level) -> Level {
    if model.number().abs_diff(heuristic.number()) <= 1 {
        model
    } else {
        Level::from_number((model.number() as i64 + heuristic.number() as i64 + 1) / 2)
    }
}

fn loaded(model: &str) -> bool {
    let reply = ureq::get(&format!("{BASE}/api/ps")).timeout(Duration::from_millis(300)).call().ok().and_then(|r| serde_json::from_str::<Value>(&r.into_string().ok()?).ok());
    reply.is_some_and(|v| v["models"].as_array().is_some_and(|a| a.iter().any(|m| m["name"].as_str() == Some(model))))
}

/// Loads the router model into memory ahead of the first request (a cold load takes ~15 s, a warm
/// answer ~0.3 s). Call it in the background at startup; it stays loaded for 30 minutes.
pub fn warm(config: &Config) {
    if config.router && !config.router_model.is_empty() && !loaded(&config.router_model) {
        let body = json!({"model": config.router_model, "keep_alive": "30m", "prompt": ""});
        let _ = super::providers::http_json(&format!("{BASE}/api/generate"), None, &body, Duration::from_secs(60));
    }
}

fn ask(config: &Config, task: &str) -> Option<(Level, bool)> {
    let body = json!({
        "model": config.router_model, "stream": false, "format": "json", "keep_alive": "30m",
        "options": {"temperature": 0, "num_predict": 24, "num_ctx": 1024},
        "system": SYSTEM,
        "prompt": format!("Request: {}", task.chars().take(1500).collect::<String>()),
    });
    let reply = super::providers::http_json(&format!("{BASE}/api/generate"), None, &body, Duration::from_secs(if loaded(&config.router_model) { 4 } else { 30 })).ok()?;
    parse(reply["response"].as_str()?)
}

pub fn route(config: &Config, task: &str, heuristic: &Assessment) -> Route {
    let edits_guess = guess_edits(task);
    if config.router && !config.router_model.is_empty() {
        if let Some((level, edits)) = ask(config, task) {
            let merged = combine(level, heuristic.level);
            // Small models over-say "edits": it only counts when the words ask for a change too.
            return Route { level: merged, edits: edits && edits_guess, by: config.router_model.clone(), note: format!("router says L{} (rules say L{})", level.number(), heuristic.level.number()) };
        }
    }
    Route { level: heuristic.level, edits: edits_guess, by: "heuristic".into(), note: String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_parse_leniently() {
        assert_eq!(parse("{\"level\":3,\"edits\":false}"), Some((Level::from_number(3), false)));
        assert_eq!(parse("sure! {\"level\":\"2\"} ok"), Some((Level::from_number(2), true)));
        assert_eq!(parse("{\"level\":9,\"edits\":true}").map(|r| r.0.number()), Some(4));
        assert_eq!(parse("no json"), None);
    }

    #[test]
    fn model_and_rules_are_merged_toward_the_harder_side() {
        let l = Level::from_number;
        assert_eq!(combine(l(2), l(3)), l(2), "a one-level gap trusts the model");
        assert_eq!(combine(l(1), l(4)), l(3), "far apart: the middle, rounded up");
        assert_eq!(combine(l(4), l(1)), l(3));
    }

    #[test]
    fn edit_intent_is_guessed_from_words() {
        assert!(guess_edits("fix the login bug in auth.rs"));
        assert!(!guess_edits("explain how the cache works"));
        assert!(!guess_edits("what does this function return"));
    }

    #[test]
    fn without_a_router_the_heuristic_routes() {
        let mut config = Config::default();
        config.router = false;
        let a = super::super::difficulty::assess("rename a variable", &Default::default(), 0);
        let route = route(&config, "rename a variable", &a);
        assert_eq!((route.level, route.by.as_str()), (a.level, "heuristic"));
    }
}
