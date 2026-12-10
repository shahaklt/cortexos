//! Token-saving helpers for agent briefs and handoffs: a per-level brief budget, the reply style
//! instruction, compression of text passed between agents, removal of brief lines a handoff repeats,
//! and a savings estimate per technique. All pure functions: no model call, same input, same output.
//! Token counts are estimates (characters / 4, see `providers::estimate_tokens`), so every saving
//! here is an estimate and must never be added to provider-measured usage.
//! Limit: errors, paths and decisions are found by keyword, so an error worded differently is cut like any line.

use super::difficulty::Level;
use super::providers::estimate_tokens;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

const TERSE_FULL: &str = "Reply tersely: no filler, pleasantries or hedging; fragments are fine. Code, commands, file paths, quoted errors and security warnings stay exact and complete.";
const TERSE_LITE: &str = "Reply concisely: cut filler, pleasantries and hedging; keep full sentences. Code, commands, file paths, quoted errors and security warnings stay exact and complete.";
const KEYWORDS: &[&str] = &["error", "fail", "panic", "warn", "denied", "exception", "traceback", "not found", "decision", "decided", "chose", "must ", "blocked", "todo", "security"];

/// Brief token budget for a task at `level`, scaled from the configured `base` (`Config::brief_tokens`).
/// Light tasks get a quarter of it, Standard half, Heavy and Frontier all of it.
pub fn brief_budget(level: Level, base: usize) -> usize {
    match level {
        Level::Light => base / 4,
        Level::Standard => base / 2,
        Level::Heavy | Level::Frontier => base,
    }
}

/// Instruction text for the reply `style`: `full` (or `terse`, the config default), `lite`, or
/// `off`/`normal` for none. Unknown values get no instruction, so agents answer as they do without this.
pub fn output_style_instruction(style: &str) -> String {
    match style.trim().to_ascii_lowercase().as_str() {
        "full" | "terse" => TERSE_FULL.to_owned(),
        "lite" => TERSE_LITE.to_owned(),
        _ => String::new(),
    }
}

/// Whether `style` is a reply style `output_style_instruction` knows (or the old `normal` name).
pub fn is_style(style: &str) -> bool {
    matches!(style.trim().to_ascii_lowercase().as_str(), "full" | "terse" | "lite" | "off" | "normal")
}

/// Shorten `text` for passing to another agent, keeping it under `max_tokens` (estimated).
/// Drops ANSI colour codes, separator lines and repeated prose lines; fenced code passes through
/// untouched. If still too long, keeps errors, paths and decisions plus head and tail lines.
pub fn compress_handoff(text: &str, max_tokens: usize) -> String {
    let lines = cleaned(text);
    let whole = lines.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>().join("\n");
    if estimate_tokens(&whole) <= max_tokens as u64 {
        return whole;
    }
    clip_chars(&keep_within(&lines, max_tokens), max_tokens.saturating_mul(4))
}

/// `handoff` without the prose lines `brief` already says (same text, ignoring case and spacing).
/// Lines under 12 characters (headings, labels) and fenced code are kept: they are cheap and structural.
pub fn drop_repeats(brief: &str, handoff: &str) -> String {
    let known: HashSet<String> = scan(brief).into_iter().filter(|(l, code)| !code && !is_noise(l)).map(|(l, _)| norm(&l)).collect();
    scan(handoff)
        .into_iter()
        .filter(|(l, code)| *code || norm(l).chars().count() < 12 || !known.contains(&norm(l)))
        .map(|(l, _)| l)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A savings estimate for one technique. Token counts are estimates, not provider measurements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Estimate {
    pub technique: &'static str,
    pub tokens_saved: usize,
}

impl Estimate {
    /// e.g. `compress_handoff: ~120 tokens saved (estimate, not measured)`.
    pub fn label(&self) -> String {
        format!("{}: ~{} tokens saved (estimate, not measured)", self.technique, self.tokens_saved)
    }
}

/// Estimated saving of `technique` going from `original` to `compressed`.
pub fn estimate(technique: &'static str, original: &str, compressed: &str) -> Estimate {
    Estimate { technique, tokens_saved: tokens_saved(original, compressed) }
}

/// Estimated tokens saved going from `original` to `compressed`. Never negative.
pub fn tokens_saved(original: &str, compressed: &str) -> usize {
    (estimate_tokens(original) as usize).saturating_sub(estimate_tokens(compressed) as usize)
}

/// Estimated tokens saved per technique, summed over runs. Estimates only: never shown as measured.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tally(pub BTreeMap<String, u64>);

impl Tally {
    pub fn add(&mut self, technique: &str, tokens: usize) {
        if tokens > 0 {
            *self.0.entry(technique.to_owned()).or_default() += tokens as u64;
        }
    }

    pub fn merge(&mut self, other: &Tally) {
        for (technique, tokens) in &other.0 {
            *self.0.entry(technique.clone()).or_default() += tokens;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The file at `path`, or an empty tally when it is missing or unreadable (savings are best-effort).
    pub fn load(path: &Path) -> Tally {
        std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|error| error.to_string())?;
        std::fs::write(path, text).map_err(|error| format!("{}: {error}", path.display()))
    }
}

/// One pass over `text`: ANSI codes removed, trailing spaces trimmed, and whether each line is inside
/// a fenced code block (fence lines count as code too).
fn scan(text: &str) -> Vec<(String, bool)> {
    let mut in_code = false;
    text.lines()
        .map(|raw| {
            let line = strip_ansi(raw).trim_end().to_owned();
            if line.trim_start().starts_with("```") {
                in_code = !in_code;
                return (line, true);
            }
            (line, in_code)
        })
        .collect()
}

/// Lines worth sending: no blank or separator lines, and no repeat of an earlier prose line.
fn cleaned(text: &str) -> Vec<(String, bool)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (line, code) in scan(text) {
        if code || (!is_noise(&line) && seen.insert(norm(&line))) {
            out.push((line, code));
        }
    }
    out
}

/// Keeps every code, error, path and decision line, then adds head and tail lines alternately until
/// the budget is spent. Each dropped run becomes one `[… N lines cut]` marker so the reader knows text is missing.
fn keep_within(lines: &[(String, bool)], max_tokens: usize) -> String {
    const MARKER_RESERVE: u64 = 16;
    let limit = (max_tokens as u64).saturating_sub(MARKER_RESERVE);
    // Forced: code, keyword lines, and a path line right after a keyword line (the `--> file:line` of an error).
    let mut keep: Vec<bool> = Vec::with_capacity(lines.len());
    for (i, (line, code)) in lines.iter().enumerate() {
        let after_keyword = i > 0 && has_keyword(&lines[i - 1].0);
        keep.push(*code || has_keyword(line) || (after_keyword && has_path(line)));
    }
    let mut used: u64 = lines.iter().zip(&keep).filter(|(_, k)| **k).map(|((l, _), _)| cost(l)).sum();
    let (mut front, mut back, mut from_front) = (0usize, lines.len(), true);
    while front < back {
        let i = if from_front { front } else { back - 1 };
        if !keep[i] {
            if used + cost(&lines[i].0) > limit {
                break;
            }
            keep[i] = true;
            used += cost(&lines[i].0);
        }
        if from_front {
            front += 1;
        } else {
            back -= 1;
        }
        from_front = !from_front;
    }
    let mut out: Vec<String> = Vec::new();
    let mut cut = 0;
    for ((line, _), kept) in lines.iter().zip(&keep) {
        if *kept {
            if cut > 0 {
                out.push(format!("[… {cut} lines cut]"));
                cut = 0;
            }
            out.push(line.clone());
        } else {
            cut += 1;
        }
    }
    if cut > 0 {
        out.push(format!("[… {cut} lines cut]"));
    }
    out.join("\n")
}

/// Estimated tokens for one line, counting its newline.
fn cost(line: &str) -> u64 {
    estimate_tokens(line) + 1
}

fn norm(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn is_noise(line: &str) -> bool {
    let t = line.trim();
    t.is_empty() || (t.chars().count() >= 3 && t.chars().all(|c| "-=_*~#.·•…|+─━═".contains(c)))
}

fn has_keyword(line: &str) -> bool {
    let lower = line.to_lowercase();
    KEYWORDS.iter().any(|k| lower.contains(k))
}

/// A word that looks like a file path (`src/cortex/lean.rs:42`).
fn has_path(line: &str) -> bool {
    line.split_whitespace().any(|w| w.contains('/') && w.contains('.'))
}

/// Removes ANSI escape sequences (`ESC [ ... letter`) and lone `ESC` characters.
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for d in chars.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// The first `max` characters of `text`, ending in `…` when cut. Counts characters, so no UTF-8 sequence is split.
fn clip_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let mut out: String = text.chars().take(max - 1).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tally_adds_merges_and_survives_a_save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("savings.json");
        let mut first = Tally::default();
        first.add("compress_handoff", 120);
        first.add("drop_repeats", 0);
        assert_eq!(first.0.len(), 1, "zero savings are not recorded");
        let mut total = Tally::load(&path);
        assert!(total.is_empty(), "a missing file is an empty tally");
        total.merge(&first);
        total.merge(&first);
        total.save(&path).unwrap();
        assert_eq!(Tally::load(&path).0["compress_handoff"], 240);
        assert!(is_style("Lite") && !is_style("loud"));
    }

    /// A realistic handoff: a cargo log with ANSI colour, repeated npm warnings, a compiler error
    /// with a `|` gutter, a decision, a code block and some Unicode.
    fn fixture() -> String {
        let mut s = String::from("# Last handoff on this project\nWorker sub-2 finished on branch feature/lean-personal.\n");
        for i in 0..40 {
            s.push_str(&format!("\u{1b}[32m   Compiling\u{1b}[0m crate-{i:02} v0.{i}.1 (/Users/dev/.cargo/registry/src/index.crates.io-6f17d22bba15001f/crate-{i:02})\n"));
        }
        for _ in 0..25 {
            s.push_str("npm WARN deprecated request@2.88.2: request has been deprecated, see https://github.com/request/request/issues/3142\n");
        }
        s.push_str("\n=======================\n\n");
        s.push_str("error[E0308]: mismatched types\n  --> src/cortex/lean.rs:42:18\n   |\n42 |     let x: u64 = \"4\";\n   |                  ^^^ expected `u64`, found `&str`\n");
        for _ in 0..30 {
            s.push_str("   |\n");
        }
        s.push_str("Decision: keep the existing clip() in orchestrate.rs, do not add a second one.\n");
        s.push_str("```rust\nfn brief_budget(level: Level, base: usize) -> usize {\n    base\n}\n```\n");
        for i in 0..20 {
            s.push_str(&format!("Read src/cortex/usage.rs part {i}, nothing to change there.\n"));
        }
        s.push_str("Résumé café — naïve 日本語 emoji 🚀 kept intact.\n");
        s
    }

    #[test]
    fn budget_scales_with_level() {
        let (light, standard, heavy, frontier) = (brief_budget(Level::Light, 800), brief_budget(Level::Standard, 800), brief_budget(Level::Heavy, 800), brief_budget(Level::Frontier, 800));
        assert_eq!((light, standard, heavy, frontier), (200, 400, 800, 800));
        assert_eq!(brief_budget(Level::Light, 0), 0);
    }

    #[test]
    fn output_style_levels() {
        assert!(output_style_instruction("off").is_empty() && output_style_instruction("normal").is_empty() && output_style_instruction("").is_empty());
        assert_eq!(output_style_instruction("terse"), output_style_instruction("full"));
        assert_ne!(output_style_instruction("lite"), output_style_instruction("full"));
        for level in ["lite", "full"] {
            let text = output_style_instruction(level);
            assert!(text.contains("Code, commands, file paths, quoted errors and security warnings stay exact"), "{level}");
        }
    }

    #[test]
    fn handoff_compression_drops_noise_and_repeats_and_reports_savings() {
        let before = fixture();
        let after = compress_handoff(&before, 100_000);
        let est = estimate("compress_handoff", &before, &after);
        eprintln!("handoff, no budget: {} -> {} est. tokens ({:.0}% less)", estimate_tokens(&before), estimate_tokens(&after), 100.0 * est.tokens_saved as f64 / estimate_tokens(&before) as f64);
        assert!(est.tokens_saved > 0 && est.label().contains("estimate, not measured"));
        assert!(!after.contains('\u{1b}'));
        assert_eq!(after.matches("npm WARN").count(), 1);
        assert_eq!(after.lines().filter(|l| *l == "   |").count(), 1, "gutter repeats dropped");
        assert!(after.contains("```rust\nfn brief_budget(level: Level, base: usize) -> usize {\n    base\n}\n```"), "code passes through exact");
        assert!(after.contains("  --> src/cortex/lean.rs:42:18") && after.contains("Decision: keep the existing clip()"));
        assert!(after.contains("Résumé café — naïve 日本語 emoji 🚀 kept intact."));
        assert_eq!(after, compress_handoff(&before, 100_000), "deterministic");
    }

    #[test]
    fn handoff_under_budget_keeps_errors_paths_decisions_head_and_tail() {
        let before = fixture();
        let after = compress_handoff(&before, 150);
        let est = estimate("compress_handoff", &before, &after);
        eprintln!("handoff, 150-token budget: {} -> {} est. tokens ({:.0}% less)", estimate_tokens(&before), estimate_tokens(&after), 100.0 * est.tokens_saved as f64 / estimate_tokens(&before) as f64);
        assert!(estimate_tokens(&after) <= 150, "{} tokens", estimate_tokens(&after));
        assert!(after.starts_with("# Last handoff on this project"), "head kept");
        assert!(after.contains("error[E0308]: mismatched types") && after.contains("src/cortex/lean.rs:42:18"));
        assert!(after.contains("Decision: keep the existing clip()"));
        assert!(after.contains("[… ") && after.contains(" lines cut]"));
        assert!(after.contains("```rust\nfn brief_budget(level: Level, base: usize) -> usize {"), "code not cut");
    }

    #[test]
    fn utf8_is_never_split() {
        let text = format!("{}\n🚀 日本語 ok", "日本語".repeat(300));
        for max in 0..60 {
            let out = compress_handoff(&text, max);
            assert!(estimate_tokens(&out) <= max as u64, "max {max}: {out:?}");
        }
    }

    #[test]
    fn brief_lines_repeated_in_handoff_are_dropped() {
        let brief = "# Shared memory (cortexOS)\nUse cargo test before commit.\nThe cache key is the model id.\n";
        let handoff = "# Last handoff\nUse cargo test before commit.\nFinished the parser.\n";
        assert_eq!(drop_repeats(brief, handoff), "# Last handoff\nFinished the parser.");
        assert_eq!(tokens_saved("abc", "abcdefgh"), 0, "never negative");
    }
}
