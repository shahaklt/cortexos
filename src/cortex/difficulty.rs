//! Prompt difficulty, scored from the text alone: no model call, so routing costs nothing and
//! takes microseconds. The score is a heuristic; `bias` lets the user's corrections shift it.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum Level {
    /// Lookups, renames, typos, small explanations.
    Light = 1,
    /// A focused edit or a bug in one place.
    Standard = 2,
    /// Multi-file changes, debugging that needs reasoning.
    Heavy = 3,
    /// Architecture, concurrency, migrations, open-ended design.
    Frontier = 4,
}

impl Level {
    pub fn from_number(n: i64) -> Level {
        match n {
            ..=1 => Level::Light,
            2 => Level::Standard,
            3 => Level::Heavy,
            _ => Level::Frontier,
        }
    }
    pub fn number(self) -> u8 {
        self as u8
    }
    pub fn name(self) -> &'static str {
        match self {
            Level::Light => "light",
            Level::Standard => "standard",
            Level::Heavy => "heavy",
            Level::Frontier => "frontier",
        }
    }
    pub fn up(self) -> Level {
        Level::from_number(self as i64 + 1)
    }
    pub fn down(self) -> Level {
        Level::from_number(self as i64 - 1)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Assessment {
    pub score: u8,
    pub level: Level,
    /// The strongest contributions to the score, as short readable reasons.
    pub reasons: Vec<String>,
}

/// What the working tree adds to the prompt's own difficulty.
#[derive(Clone, Copy, Debug, Default)]
pub struct Signals {
    /// Lines in the uncommitted diff.
    pub diff_lines: usize,
}

const HEAVY: &[&str] = &[
    "architect", "design a", "redesign", "refactor", "migrate", "migration", "rewrite", "concurren", "race condition",
    "deadlock", "thread-safe", "security", "vulnerab", "performance", "optimi", "distributed", "algorithm", "prove",
    "from scratch", "entire", "whole codebase", "across the", "end to end", "end-to-end", "scalab", "trade-off", "tradeoff",
];
const LIGHT: &[&str] = &[
    "rename", "typo", "comment", "format", "what is", "what's", "explain", "how do i", "list ", "show me", "add a log",
    "bump", "one line", "one-line", "quick", "simple", "tiny",
];
const STEPS: &[&str] = &["and then", "after that", "also ", "next,", "finally", "step 1", "1.", "2."];

fn looks_like_path(word: &str) -> bool {
    let word = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '/' && c != '.' && c != '_' && c != '-');
    (word.contains('/') && word.len() > 2)
        || [".rs", ".py", ".ts", ".tsx", ".js", ".go", ".java", ".c", ".cpp", ".h", ".cs", ".rb", ".swift", ".kt", ".qml", ".sql", ".toml", ".yml", ".yaml", ".json"]
            .iter()
            .any(|ext| word.ends_with(ext))
}

pub fn assess(prompt: &str, signals: &Signals, bias: i32) -> Assessment {
    let lower = prompt.to_lowercase();
    let words = prompt.split_whitespace().count();
    let mut score: i32 = 20;
    let mut parts: Vec<(i32, String)> = Vec::new();
    let mut add = |points: i32, why: String| {
        if points != 0 {
            parts.push((points, why));
        }
    };
    add(match words { 0..=30 => 0, 31..=80 => 5, 81..=200 => 10, _ => 15 }, format!("{words} words"));
    if prompt.contains("```") || lower.contains("traceback") || lower.contains("stack trace") || lower.contains("panicked at") {
        add(8, "pasted code or a stack trace".into());
    }
    let files = prompt.split_whitespace().filter(|word| looks_like_path(word)).count();
    add((files as i32 * 4).min(16), format!("{files} file or path mentions"));
    let heavy: Vec<&&str> = HEAVY.iter().filter(|key| lower.contains(**key)).collect();
    add((heavy.len() as i32 * 14).min(48), format!("heavy work: {}", heavy.iter().take(3).map(|k| k.trim()).collect::<Vec<_>>().join(", ")));
    let bug = ["fix", "bug", "fail", "error", "broken", "debug", "crash"].iter().filter(|key| lower.contains(**key)).count();
    add((bug as i32 * 6).min(12), "a bug to track down".into());
    let steps = STEPS.iter().filter(|key| lower.contains(**key)).count();
    add((steps as i32 * 4).min(12), format!("{steps} sequencing cue(s)"));
    if heavy.is_empty() {
        let light: Vec<&&str> = LIGHT.iter().filter(|key| lower.contains(**key)).collect();
        add(-((light.len() as i32 * 10).min(25)), format!("small work: {}", light.iter().take(3).map(|k| k.trim()).collect::<Vec<_>>().join(", ")));
    }
    add(match signals.diff_lines { 0..=50 => 0, 51..=200 => 4, _ => 10 }, format!("{} uncommitted diff lines", signals.diff_lines));
    add(bias, "your corrections".into());
    score += parts.iter().map(|(points, _)| points).sum::<i32>();
    let score = score.clamp(0, 100) as u8;
    let level = match score { 0..=24 => Level::Light, 25..=44 => Level::Standard, 45..=64 => Level::Heavy, _ => Level::Frontier };
    parts.sort_by_key(|(points, _)| -points.abs());
    let reasons = parts.into_iter().take(3).map(|(points, why)| format!("{points:+} {why}")).collect();
    Assessment { score, level, reasons }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(prompt: &str) -> Level {
        assess(prompt, &Signals::default(), 0).level
    }

    #[test]
    fn small_questions_are_light_and_big_designs_are_frontier() {
        assert_eq!(level("what is a symlink"), Level::Light);
        assert_eq!(level("rename the variable x to count in src/main.rs"), Level::Light);
        assert_eq!(level("fix the off-by-one in src/pager.rs where the last page is dropped"), Level::Standard);
        assert!(level("refactor the auth module in src/auth/mod.rs and src/session.rs, then migrate the tokens table") >= Level::Heavy);
        assert_eq!(
            level("Redesign the whole codebase's concurrency model: find the race condition and deadlock risks, optimize performance end to end, and migrate the storage layer from scratch"),
            Level::Frontier
        );
    }

    #[test]
    fn corrections_and_diff_size_shift_the_level() {
        let base = assess("fix the failing test in src/a.rs", &Signals::default(), 0);
        assert!(assess("fix the failing test in src/a.rs", &Signals::default(), 30).score > base.score);
        assert!(assess("fix the failing test in src/a.rs", &Signals { diff_lines: 400 }, 0).score > base.score);
        assert!(!base.reasons.is_empty());
    }
}
