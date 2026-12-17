//! The user's model registry and how a difficulty level picks from it.
//!
//! Each model declares the levels it can handle (1 light … 4 frontier), what it costs per million
//! tokens, and whether it can edit files itself (the agent CLIs can; plain APIs only answer).
//! Rates are estimates the user can edit; they drive the savings figures, not billing.

use super::difficulty::Level;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ModelSpec {
    pub id: String,
    /// `claude`, `codex`, `agy`, `gemini`, `ollama`, `openai` or `command`.
    pub provider: String,
    /// The provider's model name (an alias such as `sonnet` for `claude`).
    #[serde(default)]
    pub model: String,
    /// `command` provider: a shell command that reads the prompt on stdin and prints the answer.
    #[serde(default)]
    pub command: Option<String>,
    /// `ollama` / `openai`: the API base URL (`openai` needs `allow_api_keys`).
    #[serde(default)]
    pub base_url: Option<String>,
    /// `openai`: the environment variable that holds the API key (the key itself is never stored).
    #[serde(default)]
    pub key_env: Option<String>,
    pub min_level: u8,
    pub max_level: u8,
    #[serde(default)]
    pub in_per_mtok: f64,
    #[serde(default)]
    pub out_per_mtok: f64,
    /// May plan and combine other agents' work.
    #[serde(default)]
    pub orchestrator: bool,
    /// Edits files in the working directory itself.
    #[serde(default)]
    pub edits: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Reasoning effort sent with every call (`claude --effort`, Codex `model_reasoning_effort`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

fn default_auto_update() -> String {
    "install".into()
}

fn default_router_model() -> String {
    "qwen2.5-coder:1.5b".into()
}

fn default_approval() -> String {
    "edits".into()
}

fn default_lock_wait() -> u64 {
    120
}

fn yes() -> bool {
    true
}

fn default_output_style() -> String {
    "terse".into()
}

fn default_profile_tokens() -> usize {
    300
}

impl ModelSpec {
    /// Cost of one call, from the configured rates.
    pub fn cost(&self, tokens_in: u64, tokens_out: u64) -> f64 {
        (tokens_in as f64 * self.in_per_mtok + tokens_out as f64 * self.out_per_mtok) / 1_000_000.0
    }
    /// A single number to rank models by price: output is about a quarter of what a coding call reads.
    pub fn blended(&self) -> f64 {
        self.in_per_mtok + self.out_per_mtok * 0.25
    }
    pub fn covers(&self, level: Level) -> bool {
        self.min_level <= level.number() && level.number() <= self.max_level
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    pub models: Vec<ModelSpec>,
    /// `eco` starts one level lower and escalates on failure, `balanced` right-sizes, `max` goes one up.
    pub mode: String,
    #[serde(default)]
    pub budget_usd_day: Option<f64>,
    /// Token budget for the shared-memory brief every agent gets.
    pub brief_tokens: usize,
    /// Reply style sent to agents: `terse` (default) or `normal`. See `lean::output_style_instruction`.
    #[serde(default = "default_output_style")]
    pub output_style: String,
    /// Token budget for the personal profile rendered into each brief. See `profile::Profile::render`.
    #[serde(default = "default_profile_tokens")]
    pub profile_tokens: usize,
    /// True once the first-run questions were answered or skipped (see `prefs`).
    #[serde(default)]
    pub setup_done: bool,
    pub max_subtasks: usize,
    /// Agents running at once.
    pub parallel: usize,
    /// `acceptEdits` lets agent CLIs edit files; `plan` keeps them read-only.
    pub permission: String,
    /// How edits are approved: `plan` (read-only), `ask` (held in a branch until you approve the
    /// diff), `edits` (applied, then shown) or `auto` (applied and committed when tests pass).
    #[serde(default = "default_approval")]
    pub approval: String,
    pub max_output_tokens: u32,
    pub timeout_secs: u64,
    /// Off by default: cortex-cli runs on your subscriptions (the agent CLIs' own logins), and
    /// API keys in the environment are stripped from the agents it starts so they can never bill.
    /// Turn on only to allow the `openai` provider and keep API keys in agents' environments.
    #[serde(default)]
    pub allow_api_keys: bool,
    /// `install` updates in the background, `notify` only says a release exists, `off` never checks.
    #[serde(default = "default_auto_update")]
    pub auto_update: String,
    /// Night mode: spend leftover usage on unfinished projects while you sleep (off until enabled).
    #[serde(default)]
    pub night: crate::night::NightConfig,
    #[serde(default)]
    pub pilot: super::pilot::PilotConfig,
    #[serde(default)]
    pub persist: super::persist::PersistConfig,
    /// Lets agents run any command and use the web without asking (opt-in: `cortex power on`).
    #[serde(default = "yes")]
    pub power: bool,
    /// A free local model drafts read-only answers that a stronger model then only checks.
    #[serde(default = "yes")]
    pub speculate: bool,
    /// High-stakes tasks (migrations, auth, money, deletion) get an independent second opinion.
    #[serde(default = "yes")]
    pub second_opinion: bool,
    /// Rank the files a task probably concerns and tell the agent to start there.
    #[serde(default = "yes")]
    pub focus: bool,
    /// Each editing agent works in its own git worktree; a conductor merges and tests the branches.
    #[serde(default)]
    pub isolate: bool,
    /// How long a worker waits for files another agent holds before giving up.
    #[serde(default = "default_lock_wait")]
    pub lock_wait_secs: u64,
    /// Run the project's tests after editing agents finish, with one fix attempt on failure.
    #[serde(default = "yes")]
    pub test_gate: bool,
    /// The project's own test command (from `.cortex.json`).
    #[serde(skip)]
    pub test_command: Option<String>,
    /// Set for unattended runs: agents get `git push` and `gh` blocked at the tool level.
    #[serde(skip)]
    pub guard: bool,
    /// A small local Ollama model labels each request before it is routed. Off or missing: the rules route alone.
    #[serde(default = "yes")]
    pub router: bool,
    #[serde(default = "default_router_model")]
    pub router_model: String,
    /// Added to every difficulty score; `/route harder|easier` moves it.
    #[serde(default)]
    pub bias: i32,
    /// Set to stop a run: running agents are killed and nothing new starts. Shared by clones.
    #[serde(skip)]
    pub cancel: Arc<AtomicBool>,
    /// Extra context for one run (attached files and skills, the previous exchange), after the shared memory.
    #[serde(skip)]
    pub extra_context: String,
    /// Fixed roles, by model id, that override cost-based picking when set: `primary` plans and
    /// takes single-piece work, `subagent` takes the subtasks of a parallel plan, and `fallback`
    /// takes over when either fails.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<String>,
    /// Absolute paths for agent CLIs that should not come from PATH (e.g. a newer `codex` bundled
    /// with an app), keyed by program name.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub agent_paths: std::collections::BTreeMap<String, String>,
    /// A model the user pinned for this session: it takes every task and planning call.
    #[serde(skip)]
    pub pinned: Option<String>,
    #[serde(skip)]
    pub codex_effort: Option<String>,
    #[serde(skip)]
    pub codex_catalog: std::collections::BTreeMap<String, CodexModel>,
    #[serde(skip)]
    pub codex_discovery_error: Option<String>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            models: Vec::new(),
            primary: None,
            fallback: None,
            subagent: None,
            agent_paths: Default::default(),
            mode: "balanced".into(),
            budget_usd_day: None,
            brief_tokens: 1200,
            output_style: default_output_style(),
            profile_tokens: default_profile_tokens(),
            setup_done: false,
            max_subtasks: 8,
            parallel: 8,
            permission: "acceptEdits".into(),
            approval: default_approval(),
            max_output_tokens: 4000,
            timeout_secs: 900,
            bias: 0,
            router: true,
            night: Default::default(),
            pilot: Default::default(),
            persist: Default::default(),
            power: true,
            guard: false,
            test_gate: true,
            speculate: true,
            second_opinion: true,
            focus: true,
            isolate: false,
            lock_wait_secs: default_lock_wait(),
            test_command: None,
            router_model: default_router_model(),
            allow_api_keys: false,
            auto_update: default_auto_update(),
            cancel: Arc::default(),
            extra_context: String::new(),
            pinned: None,
            codex_effort: None,
            codex_catalog: Default::default(),
            codex_discovery_error: None,
        }
    }
}

fn spec(id: &str, provider: &str, model: &str, levels: (u8, u8), rates: (f64, f64), orchestrator: bool, edits: bool) -> ModelSpec {
    ModelSpec {
        id: id.into(), provider: provider.into(), model: model.into(), command: None, base_url: None, key_env: None,
        min_level: levels.0, max_level: levels.1, in_per_mtok: rates.0, out_per_mtok: rates.1, orchestrator, edits, enabled: true, effort: None,
    }
}

/// A model added by hand (`models add`). Agent CLIs edit files and cost a default rate; Ollama is local and free.
pub fn custom(id: &str, provider: &str, model: &str) -> ModelSpec {
    if provider == "ollama" {
        spec(id, provider, model, (1, 2), (0.0, 0.0), false, false)
    } else {
        spec(id, provider, model, (1, 4), (1.0, 5.0), true, true)
    }
}

pub fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}

pub const APPROVALS: [&str; 4] = ["plan", "ask", "edits", "auto"];
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexModel {
    model: String,
    pub hidden: bool,
    pub is_default: bool,
    pub default_reasoning_effort: Option<String>,
    pub supported_reasoning_efforts: Vec<CodexEffort>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexEffort {
    pub reasoning_effort: String,
    pub description: String,
}

/// Every model the Antigravity CLI (`agy`) lists (`agy models`: slug, then display name). The
/// effort suffix in the slug sets the levels; rates are rough list prices.
fn agy_models() -> Vec<ModelSpec> {
    let Ok(output) = std::process::Command::new("agy").arg("models").output() else { return Vec::new() };
    parse_agy_models(&String::from_utf8_lossy(&output.stdout))
}

fn parse_agy_models(text: &str) -> Vec<ModelSpec> {
    text
        .lines()
        .filter_map(|line| line.split('\t').next())
        .filter(|slug| !slug.is_empty() && slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.'))
        .map(|slug| {
            let levels = if slug.ends_with("-xhigh") { (4, 4) } else if slug.ends_with("-high") { (3, 4) } else if slug.ends_with("-medium") { (2, 3) } else { (1, 2) };
            let rates = if slug.starts_with("claude-opus") { (15.0, 75.0) } else if slug.starts_with("claude-sonnet") { (3.0, 15.0) } else { (1.25, 10.0) };
            spec(&format!("agy-{slug}"), "agy", slug, levels, rates, true, true)
        })
        .collect()
}

impl Config {
    /// Sets the approval mode (and the provider-level permission it implies). False for an unknown name.
    pub fn set_approval(&mut self, mode: &str) -> bool {
        let mode = match mode {
            "acceptEdits" => "edits",
            other => other,
        };
        if !APPROVALS.contains(&mode) {
            return false;
        }
        self.approval = mode.to_owned();
        self.permission = if mode == "plan" { "plan" } else { "acceptEdits" }.to_owned();
        true
    }

    /// The next mode in the cycle plan → ask → edits → auto.
    pub fn next_approval(&self) -> &'static str {
        let at = APPROVALS.iter().position(|m| *m == self.approval).unwrap_or(2);
        APPROVALS[(at + 1) % APPROVALS.len()]
    }

    /// A starting registry from the tools found on this machine. Rates are rough list prices.
    pub fn detect() -> Config {
        let mut config = Config::default();
        if on_path("claude") {
            config.models.push(spec("claude-haiku", "claude", "haiku", (1, 2), (1.0, 5.0), false, true));
            config.models.push(spec("claude-sonnet", "claude", "sonnet", (2, 3), (3.0, 15.0), true, true));
            config.models.push(spec("claude-opus", "claude", "opus", (3, 4), (15.0, 75.0), true, true));
        }
        config.refresh_codex();
        config.models.extend(agy_models());
        if on_path("gemini") {
            config.models.push(spec("gemini", "gemini", "", (1, 3), (0.3, 2.5), true, true));
        }
        if on_path("agy") {
            config.models.push(spec("agy", "agy", "", (1, 3), (1.0, 5.0), true, true));
        }
        if on_path("opencode") {
            config.models.push(spec("opencode", "opencode", "", (1, 4), (1.0, 5.0), true, true));
        }
        // Local models are free and private, but cannot edit files themselves: they take
        // questions, summaries, reviews and other read-only work that is small enough for them.
        for name in super::router::installed_models().into_iter().filter(|n| !n.contains("embed")) {
            let top = if ["32b", "70b", "72b"].iter().any(|s| name.contains(s)) { 3 } else if ["7b", "8b", "9b", "14b"].iter().any(|s| name.contains(s)) { 2 } else { 1 };
            config.models.push(spec(&format!("local-{}", name.replace([':', '/'], "-")), "ollama", &name, (1, top), (0.0, 0.0), false, false));
        }
        config
    }

    pub fn refresh_codex(&mut self) {
        if !on_path("codex") && self.agent_paths.get("codex").is_none() { return; }
        let result = std::env::current_dir().map_err(|err| err.to_string()).and_then(|cwd| {
            super::providers::codex_rpc(self, &cwd, |call| {
                let account = call("account/read", serde_json::json!({}))?;
                if !account["account"].is_object() {
                    return Err("Codex account unavailable; sign in with codex login".into());
                }
                let mut catalog = std::collections::BTreeMap::new();
                let mut cursors = std::collections::HashSet::new();
                let mut cursor = None;
                loop {
                    let page = call("model/list", serde_json::json!({"includeHidden": true, "limit": 100, "cursor": cursor}))?;
                    let models: Vec<CodexModel> = serde_json::from_value(page["data"].clone()).map_err(|err| err.to_string())?;
                    for model in models {
                        if model.model.is_empty() || model.model.chars().any(char::is_control) {
                            return Err("Codex returned an invalid model identifier".into());
                        }
                        catalog.insert(format!("codex-{}", model.model), model);
                    }
                    cursor = match page.get("nextCursor") {
                        None | Some(serde_json::Value::Null) => break,
                        Some(serde_json::Value::String(next)) if cursors.insert(next.clone()) => Some(next.clone()),
                        _ => return Err("Codex returned an invalid model cursor".into()),
                    };
                }
                Ok(catalog)
            })
        });
        match result {
            Ok(catalog) => {
                for (id, model) in &catalog {
                    if self.get(id).is_none() {
                        let (levels, rates) = if model.model.contains("sol") || model.model.contains("astra") {
                            ((3, 4), (5.0, 30.0))
                        } else {
                            ((2, 3), (1.25, 10.0))
                        };
                        self.models.push(spec(id, "codex", &model.model, levels, rates, true, true));
                    }
                }
                self.codex_catalog = catalog;
                self.codex_discovery_error = None;
            }
            Err(error) => self.codex_discovery_error = Some(error),
        }
    }

    pub fn validate_effort(&self, model: &ModelSpec, effort: &str) -> Result<(), String> {
        if model.provider == "codex" && self.codex_catalog.values().any(|entry| {
            entry.model == model.model && entry.supported_reasoning_efforts.iter().any(|option| option.reasoning_effort == effort)
        }) {
            Ok(())
        } else {
            Err(format!("{} does not advertise reasoning effort {effort}", model.id))
        }
    }

    pub fn select_model(&mut self, id: &str, effort: Option<&str>) -> Result<(), String> {
        if id != "auto" {
            let model = self.get(id).filter(|m| m.enabled).ok_or_else(|| format!("{id} is missing or disabled"))?;
            if let Some(effort) = effort { self.validate_effort(model, effort)?; }
        } else if effort.is_some() {
            return Err("reasoning selection requires a Codex model".into());
        }
        self.pinned = (id != "auto").then(|| id.to_owned());
        self.codex_effort = effort.map(str::to_owned);
        Ok(())
    }

    pub fn codex_reasoning(&self, id: &str) -> String {
        self.codex_catalog.get(id).map_or_else(String::new, |model| {
            let efforts: Vec<_> = model.supported_reasoning_efforts.iter().map(|option| option.reasoning_effort.as_str()).collect();
            format!(" · reasoning {} (default {}){}", efforts.join(", "), model.default_reasoning_effort.as_deref().unwrap_or("provider"), if model.hidden { " · hidden in Codex" } else { "" })
        })
    }

    fn auto_model(&self, model: &ModelSpec) -> bool {
        model.enabled && !self.codex_catalog.get(&model.id).is_some_and(|entry| entry.hidden)
    }

    pub fn path() -> std::io::Result<PathBuf> {
        let record = crate::record_location::default_record_path()?;
        Ok(record.parent().map(Path::to_path_buf).unwrap_or_default().join("cortex-cli.json"))
    }

    /// Loads the saved registry, or detects one and saves it.
    pub fn load() -> Result<Config, String> {
        let path = Config::path().map_err(|err| err.to_string())?;
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let mut config: Config = serde_json::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))?;
                // Older files only know `permission`.
                if config.permission == "plan" && config.approval != "plan" {
                    config.set_approval("plan");
                }
                config.refresh_codex();
                let mut added = false;
                if !config.models.iter().any(|m| m.id.starts_with("agy-")) {
                    let found = agy_models();
                    added |= !found.is_empty();
                    config.models.extend(found);
                }
                if added {
                    config.save()?;
                }
                Ok(config)
            }
            Err(_) => {
                let config = Config::detect();
                config.save()?;
                Ok(config)
            }
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Config::path().map_err(|err| err.to_string())?;
        let text = serde_json::to_string_pretty(self).map_err(|err| err.to_string())?;
        // Write beside the file and rename, so a crash never leaves half a config.
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, text).and_then(|_| std::fs::rename(&temp, &path)).map_err(|err| err.to_string())
    }

    pub fn get(&self, id: &str) -> Option<&ModelSpec> {
        self.models.iter().find(|model| model.id == id)
    }

    /// The model to use for a level. One model per agent for its whole life: switching mid-session
    /// would throw away the provider's prompt cache, so escalation starts a fresh call instead.
    pub fn pick(&self, level: Level, avoid: &[String]) -> Option<&ModelSpec> {
        self.pick_for(level, avoid, true)
    }

    /// Like `pick`; `edits` says the task must change files, which only some models can do.
    pub fn pick_for(&self, level: Level, avoid: &[String], edits: bool) -> Option<&ModelSpec> {
        let found = self.pick_inner(level, avoid, edits);
        if found.is_none() && edits { self.pick_inner(level, avoid, false) } else { found }
    }

    fn pick_inner(&self, level: Level, avoid: &[String], edits: bool) -> Option<&ModelSpec> {
        if let Some(pinned) = self.models.iter().find(|m| m.enabled && self.pinned.as_deref() == Some(m.id.as_str()) && !avoid.contains(&m.id)) {
            return Some(pinned);
        }
        if let Some(model) = self.role("primary", avoid).or_else(|| self.role("fallback", avoid)).filter(|m| !edits || m.edits) {
            return Some(model);
        }
        let effective = match self.mode.as_str() {
            "eco" => level.down(),
            "max" => level.up(),
            _ => level,
        };
        let usable = |model: &&ModelSpec| self.auto_model(model) && !avoid.contains(&model.id) && (!edits || model.edits);
        let covering: Vec<&ModelSpec> = self.models.iter().filter(usable).filter(|m| m.covers(effective)).collect();
        let choice = match self.mode.as_str() {
            "balanced" => covering.iter().copied().min_by(|a, b| {
                let fit = |m: &ModelSpec| m.max_level as i32 - effective.number() as i32;
                fit(a).cmp(&fit(b)).then(a.blended().total_cmp(&b.blended()))
            }),
            _ => covering.iter().copied().min_by(|a, b| a.blended().total_cmp(&b.blended())),
        };
        // Nothing covers it: the nearest model that is at least strong enough, else the strongest.
        choice.or_else(|| {
            let usable_all: Vec<&ModelSpec> = self.models.iter().filter(usable).collect();
            usable_all
                .iter()
                .copied()
                .filter(|m| m.max_level >= effective.number())
                .min_by(|a, b| a.blended().total_cmp(&b.blended()))
                .or_else(|| usable_all.iter().copied().max_by_key(|m| m.max_level))
        })
    }

    /// The program to run for an agent CLI: its configured path, else the name (found on PATH).
    pub fn agent_path(&self, program: &str) -> String {
        self.agent_paths.get(program).cloned().unwrap_or_else(|| program.to_owned())
    }

    /// The enabled model a role names (`primary`, `fallback`, `subagent`), unless avoided.
    pub fn role(&self, role: &str, avoid: &[String]) -> Option<&ModelSpec> {
        let id = match role { "primary" => &self.primary, "fallback" => &self.fallback, "subagent" => &self.subagent, _ => return None };
        let id = id.as_deref()?;
        self.models.iter().find(|m| m.id == id && m.enabled && !avoid.contains(&m.id))
    }

    /// Who plans and combines: an orchestrator-capable model that covers the whole task's level.
    pub fn pick_orchestrator(&self, level: Level) -> Option<&ModelSpec> {
        if let Some(pinned) = self.models.iter().find(|m| m.enabled && self.pinned.as_deref() == Some(m.id.as_str())) {
            return Some(pinned);
        }
        if let Some(primary) = self.role("primary", &[]) {
            return Some(primary);
        }
        let capable = |m: &&ModelSpec| self.auto_model(m) && m.orchestrator;
        let by_cost = |a: &&ModelSpec, b: &&ModelSpec| a.blended().total_cmp(&b.blended());
        self.models
            .iter()
            .filter(capable)
            .filter(|m| m.covers(level) || m.max_level >= level.number())
            .min_by(by_cost)
            .or_else(|| self.models.iter().filter(capable).max_by_key(|m| m.max_level))
    }

    /// The strongest, priciest model: what every call would have used with no routing.
    pub fn baseline(&self) -> Option<&ModelSpec> {
        self.models.iter().filter(|m| self.auto_model(m)).max_by(|a, b| a.blended().total_cmp(&b.blended()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry(mode: &str) -> Config {
        Config {
            mode: mode.into(),
            models: vec![
                spec("local", "ollama", "q", (1, 1), (0.0, 0.0), false, false),
                spec("haiku", "claude", "haiku", (1, 2), (1.0, 5.0), false, true),
                spec("sonnet", "claude", "sonnet", (2, 3), (3.0, 15.0), true, true),
                spec("opus", "claude", "opus", (3, 4), (15.0, 75.0), true, true),
            ],
            ..Config::default()
        }
    }
    #[test]
    fn roles_beat_cost_picking_and_fall_back_when_avoided() {
        let mut config = Config::default();
        config.models.push(spec("cheap", "command", "", (1, 4), (1.0, 1.0), true, true));
        config.models.push(spec("fancy", "command", "", (1, 4), (50.0, 50.0), true, true));
        assert_eq!(config.pick_for(Level::Light, &[], false).unwrap().id, "cheap");
        config.primary = Some("fancy".into());
        config.fallback = Some("cheap".into());
        assert_eq!(config.pick_for(Level::Light, &[], false).unwrap().id, "fancy");
        assert_eq!(config.pick_for(Level::Light, &["fancy".into()], false).unwrap().id, "cheap");
        assert_eq!(config.pick_orchestrator(Level::Heavy).unwrap().id, "fancy");
        config.agent_paths.insert("codex".into(), "/opt/codex".into());
        assert_eq!(config.agent_path("codex"), "/opt/codex");
        assert_eq!(config.agent_path("claude"), "claude");
    }

    #[test]
    fn codex_and_agy_catalogs_become_one_model_each() {
        let model: CodexModel = serde_json::from_str(r#"{"model":"gpt-test","hidden":true,"isDefault":false,"defaultReasoningEffort":"low","supportedReasoningEfforts":[{"reasoningEffort":"low","description":"fast"}]}"#).unwrap();
        let mut config = Config::default();
        config.models.push(spec("codex-gpt-test", "codex", "gpt-test", (2, 4), (0.0, 0.0), true, true));
        config.codex_catalog.insert("codex-gpt-test".into(), model);
        assert!(config.select_model("codex-gpt-test", Some("high")).is_err());
        assert!(config.select_model("codex-gpt-test", Some("low")).is_ok());
        let agy = parse_agy_models("Fetching available models...\ngemini-4-neon-xhigh\tGemini 4 Neon (XHigh)\nclaude-opus-5-5-low\tClaude Opus 5.5 (Low)\n");
        assert_eq!(agy.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["agy-gemini-4-neon-xhigh", "agy-claude-opus-5-5-low"]);
        assert_eq!((agy[0].min_level, agy[0].max_level), (4, 4));
        assert_eq!((agy[1].min_level, agy[1].max_level), (1, 2));
    }

    fn id(config: &Config, level: Level) -> String {
        config.pick(level, &[]).unwrap().id.clone()
    }

    #[test]
    fn balanced_right_sizes_each_level() {
        let c = registry("balanced");
        assert_eq!(id(&c, Level::Light), "haiku", "a task that edits files needs a model that can");
        assert_eq!(c.pick_for(Level::Light, &[], false).unwrap().id, "local", "read-only light work goes to the free local model");
        assert_eq!(id(&c, Level::Standard), "haiku");
        assert_eq!(id(&c, Level::Heavy), "sonnet");
        assert_eq!(id(&c, Level::Frontier), "opus");
    }

    #[test]
    fn eco_starts_a_level_lower_and_max_a_level_higher() {
        assert_eq!(id(&registry("eco"), Level::Heavy), "haiku");
        assert_eq!(id(&registry("max"), Level::Standard), "sonnet");
    }

    #[test]
    fn avoid_and_disabled_models_are_skipped_and_the_orchestrator_is_capable() {
        let mut c = registry("balanced");
        assert_eq!(c.pick(Level::Heavy, &["sonnet".into()]).unwrap().id, "opus");
        c.models[3].enabled = false;
        assert_eq!(c.pick(Level::Frontier, &[]).unwrap().id, "sonnet");
        assert_eq!(c.pick_orchestrator(Level::Frontier).unwrap().id, "sonnet");
        assert_eq!(c.baseline().unwrap().id, "sonnet");
    }

    #[test]
    fn a_pinned_model_takes_everything_until_it_fails() {
        let mut c = registry("balanced");
        c.pinned = Some("opus".into());
        assert_eq!(id(&c, Level::Light), "opus");
        assert_eq!(c.pick_orchestrator(Level::Light).unwrap().id, "opus");
        assert_ne!(c.pick(Level::Light, &["opus".into()]).unwrap().id, "opus");
    }

    #[test]
    fn old_configs_without_lean_fields_still_load() {
        let text = r#"{"models":[],"mode":"balanced","brief_tokens":900,"max_subtasks":8,"parallel":8,
            "permission":"acceptEdits","max_output_tokens":4000,"timeout_secs":900}"#;
        let c: Config = serde_json::from_str(text).unwrap();
        assert_eq!(c.output_style, "terse");
        assert_eq!(c.profile_tokens, 300);
        assert_eq!(c.brief_tokens, 900);
    }

    #[test]
    fn costs_use_the_configured_rates() {
        let c = registry("balanced");
        assert!((c.get("sonnet").unwrap().cost(1_000_000, 100_000) - 4.5).abs() < 1e-9);
    }
}
