//! Per-person profile: what cortexOS has learned about one user (answer length, style, languages,
//! stack, standing rules, models that work for them) and renders into each agent brief within a
//! token cap. Deterministic and local: no model calls.
//!
//! Learning reads plain record lines, one per item, as `kind|text`:
//! - `you|<text>`: the author's own words. The caller must pass only what `you.rs` counts as the
//!   author's words (tier 1, not `ai-chat`, not `ocr`).
//! - `correction|<text>`: a follow-up that said the last answer was wrong or too long.
//! - `usage|<model>|<level>|<status>`: one agent call; `status` `ok` means it worked.
//!
//! Explicit `set` values always win over learned ones, `forget` keeps a key from being relearned,
//! and `set_enabled(false)` turns learning and rendering off. Secret-looking lines and values are
//! dropped (see `secret_screen`), never stored.

use crate::secret_screen::{looks_sensitive, mask};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

/// Where a fact came from: the user set it, or it was learned from the record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Set,
    /// Learned from the record; the string names the evidence, e.g. "4 of your messages".
    Learned(String),
}

/// Key/value facts about one person, e.g. `editor -> "neovim"`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub facts: BTreeMap<String, String>,
    /// Origin of each fact in `facts`.
    #[serde(default)]
    pub origins: BTreeMap<String, Origin>,
    /// Keys the user forgot; learning never adds them back.
    #[serde(default)]
    pub forgotten: BTreeSet<String>,
    /// True when personalization is switched off.
    #[serde(default)]
    pub disabled: bool,
}

impl Profile {
    /// Read the profile at `path`. A missing file yields an empty profile; any other error is returned.
    pub fn load(path: &Path) -> Result<Profile, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Profile::default()),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    /// Write the profile to `path`, replacing the file. Writes a temp file first so a crash cannot truncate it.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|error| error.to_string())?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, text).map_err(|error| format!("{}: {error}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|error| format!("{}: {error}", path.display()))
    }

    /// Learn facts from record lines (what the user has said or done). Returns how many facts changed.
    /// Learned facts are recomputed from `lines` each time, so facts the record no longer supports are removed.
    pub fn learn_from_record(&mut self, lines: &[String]) -> usize {
        if self.disabled {
            return 0;
        }
        let derived = derive(lines);
        let mut changed = 0;
        let stale: Vec<String> = self
            .origins
            .iter()
            .filter(|(key, origin)| matches!(origin, Origin::Learned(_)) && !derived.contains_key(*key))
            .map(|(key, _)| key.clone())
            .collect();
        for key in stale {
            self.facts.remove(&key);
            self.origins.remove(&key);
            changed += 1;
        }
        for (key, (value, evidence)) in derived {
            let origin = Origin::Learned(evidence);
            if self.forgotten.contains(&key) || self.origins.get(&key) == Some(&Origin::Set) {
                continue;
            }
            if self.facts.get(&key) == Some(&value) && self.origins.get(&key) == Some(&origin) {
                continue;
            }
            self.facts.insert(key.clone(), value);
            self.origins.insert(key, origin);
            changed += 1;
        }
        changed
    }

    /// Set one fact, replacing any previous value for `key`. The user's setting always wins over learning.
    /// Empty input or input that looks like a secret is ignored.
    pub fn set(&mut self, key: &str, value: &str) {
        let (key, value) = (key.trim(), value.trim());
        if key.is_empty() || value.is_empty() || screened(key).is_none() || screened(value).is_none() {
            return;
        }
        self.forgotten.remove(key);
        self.facts.insert(key.to_string(), value.to_string());
        self.origins.insert(key.to_string(), Origin::Set);
    }

    /// Remove one fact and keep it removed: learning will not add it back. Returns true if it existed.
    pub fn forget(&mut self, key: &str) -> bool {
        let existed = self.facts.remove(key).is_some();
        self.origins.remove(key);
        self.forgotten.insert(key.to_string());
        existed
    }

    /// Switch personalization on or off. Off stops learning and rendering; stored facts are kept.
    pub fn set_enabled(&mut self, on: bool) {
        self.disabled = !on;
    }

    /// Render the facts as brief text that fits within `max_tokens`. Facts are listed in key order, so
    /// the text is stable and prompt caches still hit. Returns an empty string when nothing is known or personalization is off.
    pub fn render(&self, max_tokens: usize) -> String {
        if self.disabled || self.facts.is_empty() {
            return String::new();
        }
        let mut out = String::from("Profile:");
        for (key, value) in &self.facts {
            let next = format!("{out}\n- {key}: {value}");
            if estimate_tokens(&next) > max_tokens {
                break;
            }
            out = next;
        }
        if out == "Profile:" { String::new() } else { out }
    }
}

/// Rough token count: one token per four characters, rounded up.
fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

/// The text if it is safe to store, or None if it looks like a secret.
fn screened(text: &str) -> Option<&str> {
    if looks_sensitive(text) || mask(text).as_ref() != text {
        None
    } else {
        Some(text)
    }
}

/// Learned facts from record lines: key -> (value, evidence).
fn derive(lines: &[String]) -> BTreeMap<String, (String, String)> {
    let mut out = BTreeMap::new();
    let mut words: Vec<String> = Vec::new();
    let mut rules: Vec<String> = Vec::new();
    let mut usage: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for line in lines {
        let Some((kind, rest)) = line.split_once('|') else { continue };
        match kind.trim() {
            "you" | "correction" => {
                let Some(text) = screened(rest.trim()) else { continue };
                let lower = text.to_lowercase();
                if text.chars().count() <= 160 && tokens(&lower).any(|word| word == "always" || word == "never") {
                    rules.push(text.to_string());
                }
                words.push(lower);
            }
            "usage" => {
                let parts: Vec<&str> = rest.split('|').map(str::trim).collect();
                if let [model, _, status] = parts.as_slice() {
                    if screened(model).is_some() {
                        let slot = usage.entry(model.to_string()).or_default();
                        slot.0 += 1;
                        slot.1 += usize::from(*status == "ok");
                    }
                }
            }
            _ => {}
        }
    }

    let count = |phrases: &[&str]| words.iter().filter(|text| phrases.iter().any(|phrase| text.contains(phrase))).count();
    let short = count(&["shorter", "too long", "too verbose", "too wordy", "more concise", "tldr"]);
    let detailed = count(&["more detail", "elaborate", "in more depth", "expand on", "more context", "too brief", "too short"]);
    if short >= 2 && short > detailed {
        out.insert("answer length".into(), ("short".into(), format!("{short} of your messages")));
    } else if detailed >= 2 && detailed > short {
        out.insert("answer length".into(), ("detailed".into(), format!("{detailed} of your messages")));
    }
    let prose = count(&["no bullet", "no lists", "stop using bullet", "no bulleted"]);
    let code = count(&["just the code", "code only", "only the code", "skip the explanation", "no explanation"]);
    if prose >= 2 && prose >= code {
        out.insert("format".into(), ("prose, no bullet lists".into(), format!("{prose} of your messages")));
    } else if code >= 2 && code > prose {
        out.insert("format".into(), ("code first, little prose".into(), format!("{code} of your messages")));
    }

    const LANGUAGES: [&str; 13] = ["rust", "python", "typescript", "javascript", "swift", "kotlin", "java", "luau", "c++", "c#", "ruby", "bash", "sql"];
    const TOOLS: [&str; 22] = [
        "react", "next.js", "supabase", "vercel", "docker", "postgres", "sqlite", "tauri", "electron", "tailwind", "vite", "xcode", "figma",
        "ollama", "cargo", "npm", "pnpm", "git", "github", "roblox", "blender", "slidev",
    ];
    for (key, ranked) in [("languages", top(&words, &LANGUAGES, 3)), ("tools and stack", top(&words, &TOOLS, 5))] {
        if !ranked.is_empty() {
            let names: Vec<&str> = ranked.iter().map(|(name, _)| name.as_str()).collect();
            let evidence = format!("{} of your messages", ranked[0].1);
            out.insert(key.into(), (names.join(", "), evidence));
        }
    }

    // Standing rules: the latest five, one key each, so a rule can be forgotten by name.
    let mut seen = BTreeSet::new();
    for text in rules.iter().rev() {
        let slug: Vec<String> = tokens(&text.to_lowercase()).take(6).collect();
        let slug = slug.join("-");
        if slug.is_empty() || !seen.insert(slug.clone()) {
            continue;
        }
        out.insert(format!("rule {slug}"), (text.clone(), "your message".into()));
        if seen.len() == 5 {
            break;
        }
    }

    // Models that work: at least three calls and at least 80% ok.
    let mut models: Vec<(String, usize, usize)> = usage
        .into_iter()
        .filter(|(_, (total, ok))| *total >= 3 && ok * 5 >= total * 4)
        .map(|(model, (total, ok))| (model, ok * 100 / total, total))
        .collect();
    models.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    models.truncate(3);
    if !models.is_empty() {
        let value: Vec<String> = models.iter().map(|(model, pct, total)| format!("{model} {pct}% ({total} calls)")).collect();
        let calls: usize = models.iter().map(|(_, _, total)| total).sum();
        out.insert("models that work".into(), (value.join(", "), format!("{calls} usage calls")));
    }
    out
}

/// Lowercase words of `text`, keeping `+`, `#`, `.` and `-` inside words (for `c++`, `next.js`).
fn tokens(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '+' | '#' | '.' | '-')))
        .map(|word| word.trim_matches(|c| c == '.' || c == '-'))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
}

/// The vocabulary terms that appear in at least two of `texts`, most frequent first.
fn top(texts: &[String], vocabulary: &[&str], limit: usize) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for text in texts {
        let seen: HashSet<String> = tokens(text).collect();
        for term in vocabulary {
            if seen.contains(*term) {
                *counts.entry(term).or_default() += 1;
            }
        }
    }
    let mut ranked: Vec<(String, usize)> = counts.into_iter().filter(|(_, n)| *n >= 2).map(|(t, n)| (t.to_string(), n)).collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    ranked.truncate(limit);
    ranked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn record_a() -> Vec<String> {
        lines(&[
            "you|rust borrow checker again",
            "you|keep answers shorter, that was too long",
            "you|make it shorter please",
            "you|always use pnpm, never npm",
            "you|rust lifetimes in the parser",
            "usage|codex|2|ok",
            "usage|codex|2|ok",
            "usage|codex|2|ok",
        ])
    }

    fn record_b() -> Vec<String> {
        lines(&[
            "you|python notebook with pandas",
            "correction|no bullet points please, I want more detail",
            "you|python pandas again",
            "usage|gemini|1|error",
            "usage|gemini|1|error",
            "usage|gemini|1|error",
        ])
    }

    #[test]
    fn two_records_give_different_profiles() {
        let mut a = Profile::default();
        let mut b = Profile::default();
        assert!(a.learn_from_record(&record_a()) > 0);
        assert!(b.learn_from_record(&record_b()) > 0);
        assert_ne!(a, b);
        assert_eq!(a.facts["answer length"], "short");
        assert_eq!(a.facts["languages"], "rust");
        assert_eq!(a.facts["models that work"], "codex 100% (3 calls)");
        assert!(!b.facts.contains_key("models that work"), "a model that fails does not count as working");
        assert_eq!(b.facts["languages"], "python");
        assert_ne!(a.render(150), b.render(150));
    }

    #[test]
    fn evidence_is_kept_per_fact() {
        let mut profile = Profile::default();
        profile.learn_from_record(&record_a());
        assert_eq!(profile.origins["answer length"], Origin::Learned("2 of your messages".into()));
    }

    #[test]
    fn explicit_settings_override_learned_values() {
        let mut profile = Profile::default();
        profile.learn_from_record(&record_a());
        profile.set("answer length", "detailed");
        assert_eq!(profile.learn_from_record(&record_a()), 0, "learning does not touch explicit settings");
        assert_eq!(profile.facts["answer length"], "detailed");
        assert_eq!(profile.origins["answer length"], Origin::Set);
        assert!(profile.render(150).contains("answer length: detailed"));
    }

    #[test]
    fn forgotten_items_stay_forgotten() {
        let mut profile = Profile::default();
        profile.learn_from_record(&record_a());
        assert!(profile.forget("languages"));
        assert!(!profile.forget("languages"), "second forget finds nothing");
        profile.learn_from_record(&record_a());
        assert!(!profile.facts.contains_key("languages"), "a forgotten key is not relearned");
        profile.set("languages", "rust");
        assert_eq!(profile.facts["languages"], "rust", "an explicit set brings it back on purpose");
    }

    #[test]
    fn render_stays_under_the_cap_and_is_stable() {
        let mut profile = Profile::default();
        for index in 0..40 {
            profile.set(&format!("key {index:02}"), &"a long fact value ".repeat(4));
        }
        for cap in [0, 10, 40, 150] {
            let text = profile.render(cap);
            assert!(estimate_tokens(&text) <= cap, "cap {cap} broken: {} tokens", estimate_tokens(&text));
        }
        assert_eq!(profile.render(0), "");
        assert_eq!(profile.render(150), profile.render(150));
        assert!(profile.render(150).starts_with("Profile:\n- key 00:"), "stable key order");
    }

    #[test]
    fn nothing_known_renders_empty() {
        let mut profile = Profile::default();
        assert_eq!(profile.render(150), "");
        profile.learn_from_record(&lines(&["you|hello there"]));
        assert_eq!(profile.render(150), "");
    }

    #[test]
    fn switched_off_learns_and_renders_nothing() {
        let mut profile = Profile::default();
        profile.set_enabled(false);
        assert_eq!(profile.learn_from_record(&record_a()), 0);
        assert!(profile.facts.is_empty());
        profile.set_enabled(true);
        profile.learn_from_record(&record_a());
        profile.set_enabled(false);
        assert_eq!(profile.render(150), "");
    }

    #[test]
    fn secrets_are_never_stored_or_rendered() {
        let mut profile = Profile::default();
        profile.learn_from_record(&lines(&[
            "you|always use sk-abcdefghijklmnopqrst for the api",
            "you|never paste my password here",
            "you|rust rust again",
            "you|rust again",
        ]));
        profile.set("note", "sk-abcdefghijklmnopqrst");
        profile.set("api key", "abc");
        let text = profile.render(150);
        assert!(!text.contains("sk-"), "{text}");
        assert!(!text.contains("password"), "{text}");
        assert!(!profile.facts.keys().any(|key| key.starts_with("rule")), "{:?}", profile.facts);
        assert!(!profile.facts.contains_key("note"));
        assert!(!profile.facts.contains_key("api key"));
        assert_eq!(profile.facts["languages"], "rust");
    }

    #[test]
    fn save_and_load_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("profile.json");
        assert_eq!(Profile::load(&path).unwrap(), Profile::default(), "missing file is empty");
        let mut profile = Profile::default();
        profile.learn_from_record(&record_a());
        profile.set("editor", "neovim");
        profile.forget("tools and stack");
        profile.save(&path).unwrap();
        assert_eq!(Profile::load(&path).unwrap(), profile);
        std::fs::write(&path, "{not json").unwrap();
        assert!(Profile::load(&path).is_err());
    }
}
