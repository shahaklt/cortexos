//! Per-person profile: the facts cortex-cli keeps about one user (name, stack, preferences, habits)
//! and renders into each agent brief within a token budget. Stub: signatures only, bodies pending.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Key/value facts about one person, e.g. `editor -> "neovim"`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub facts: BTreeMap<String, String>,
}

impl Profile {
    /// Read the profile at `path`. A missing file yields an empty profile; any other error is returned.
    pub fn load(path: &Path) -> Result<Profile, String> {
        let _ = path;
        Err("profile::load not implemented".into())
    }

    /// Write the profile to `path`, replacing the file.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let _ = path;
        Err("profile::save not implemented".into())
    }

    /// Learn facts from record lines (what the user has said or done). Returns how many facts changed.
    pub fn learn_from_record(&mut self, lines: &[String]) -> usize {
        let _ = lines;
        0
    }

    /// Set one fact, replacing any previous value for `key`.
    pub fn set(&mut self, key: &str, value: &str) {
        let _ = (key, value);
    }

    /// Remove one fact. Returns true if it existed.
    pub fn forget(&mut self, key: &str) -> bool {
        let _ = key;
        false
    }

    /// Render the facts as brief text that fits within `max_tokens`.
    pub fn render(&self, max_tokens: usize) -> String {
        let _ = max_tokens;
        String::new()
    }
}
