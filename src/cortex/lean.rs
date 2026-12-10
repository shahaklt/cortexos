//! Token-saving helpers for agent briefs and handoffs: a per-difficulty brief budget, the reply
//! style instruction, compression of text passed between agents, and a tokens-saved estimate.
//! Stub: signatures only, bodies pending.

use super::difficulty::Level;

/// Brief token budget for a task at `level`, scaled from the configured `base` (`Config::brief_tokens`).
pub fn brief_budget(level: Level, base: usize) -> usize {
    let _ = level;
    base
}

/// Instruction text for the reply `style` (`terse` or `normal`, from `Config::output_style`).
pub fn output_style_instruction(style: &str) -> String {
    let _ = style;
    String::new()
}

/// Shorten `text` for passing to another agent, keeping it under `max_tokens` (estimated).
pub fn compress_handoff(text: &str, max_tokens: usize) -> String {
    let _ = max_tokens;
    text.to_string()
}

/// Estimated tokens saved going from `original` to `compressed`. Never negative.
pub fn tokens_saved(original: &str, compressed: &str) -> usize {
    let _ = (original, compressed);
    0
}
