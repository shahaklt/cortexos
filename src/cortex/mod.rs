//! cortex-cli core: a coding-agent orchestrator that combines the models the user has, sends each
//! task and subtask to the cheapest model that can handle it, and keeps one shared memory (the
//! cortexOS record) so every agent it spawns starts from the same knowledge.
//!
//! - `difficulty`: scores a prompt in microseconds, with no model call.
//! - `models`: the user's model registry, plus how a level and a mode pick a model.
//! - `providers`: one `complete` call over Claude Code, Codex, Antigravity (agy), Gemini, Ollama, any
//!   OpenAI-compatible API, or a custom command.
//! - `usage`: what every spawned agent used, kept in the record for the app and the CLI to show.
//! - `router`: a small local model labels each request (difficulty, edits files or not).
//! - `orchestrate`: plan, route, run in parallel, escalate on failure, combine, remember.

pub mod agents;
pub mod checkpoint;
pub mod forecast;
pub mod gate;
pub mod learn;
pub mod rules;
pub mod focus;
pub mod locks;
pub mod decisions;
pub mod distill;
pub mod replay;
pub mod conductor;
pub mod held;
pub mod persist;
pub mod pilot;
pub mod playbook;
pub mod remote;
pub mod sky;
pub mod studio;
pub mod difficulty;
pub mod memory;
pub mod models;
pub mod orchestrate;
pub mod providers;
pub mod router;
pub mod usage;
pub mod lean;
pub mod profile;
pub mod prefs;
