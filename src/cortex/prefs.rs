//! Personal preferences as the user sees them: `/me` (the profile), `/terse` (reply style) and
//! `/savings` (measured usage next to estimated savings), plus the first-run questions. The TUI and
//! `cortex-cli` both call these, so the words and the rules match. Nothing here calls a model.

use super::lean::{Tally, is_style};
use super::models::Config;
use super::profile::{Origin, Profile};
use crate::Record;
use serde_json::{Value, json};
use std::path::Path;

/// First-run questions, in order. Answers are optional: an empty answer keeps the default.
pub const SETUP_QUESTIONS: [&str; 2] = [
    "How should agents reply? full (terse, no filler), lite (concise, full sentences) or off (normal). Default: full",
    "What do you mainly build, and in what language or stack? It goes into your profile. Empty to skip",
];

/// `/me`: `view` (default), `set <key> <value>`, `forget <key>`, `on`, `off`. Writes the profile when it changes.
/// Returns the text to show.
pub fn me_command(path: &Path, args: &[&str]) -> Result<String, String> {
    let mut profile = Profile::load(path)?;
    let text = match args.first().copied().unwrap_or("view") {
        "view" => return Ok(view(&profile)),
        "set" => {
            let key = args.get(1).copied().ok_or("usage: /me set <key> <value>")?;
            let value = args[2..].join(" ");
            profile.set(key, &value);
            if profile.facts.get(key.trim()).map(String::as_str) != Some(value.trim()) {
                return Err("not stored: the key or value is empty, or looks like a secret".into());
            }
            format!("set {}", key.trim())
        }
        "forget" => {
            let key = args.get(1).copied().ok_or("usage: /me forget <key>")?;
            profile.forget(key);
            format!("forgot {key}: it will not be learned again")
        }
        "on" | "off" => {
            let on = args[0] == "on";
            profile.set_enabled(on);
            format!("personalization {}", if on { "on" } else { "off" })
        }
        _ => return Err("usage: /me [set <key> <value> | forget <key> | on | off]".into()),
    };
    profile.save(path)?;
    Ok(format!("{text}\n{}", view(&profile)))
}

fn view(profile: &Profile) -> String {
    let mut out = format!("profile ({}):", if profile.disabled { "off" } else { "on" });
    if profile.facts.is_empty() {
        out.push_str("\n  nothing stored yet. /me set <key> <value>, e.g. /me set editor neovim");
    }
    for (key, value) in &profile.facts {
        let from = match profile.origins.get(key) {
            Some(Origin::Learned(evidence)) => format!("learned: {evidence}"),
            _ => "set by you".into(),
        };
        out.push_str(&format!("\n  {key}: {value}  ({from})"));
    }
    out
}

/// `/terse`: show or set the reply style for agents: `off`, `lite` or `full`. The caller saves the config.
pub fn style_command(config: &mut Config, arg: &str) -> Result<String, String> {
    let style = arg.trim().to_ascii_lowercase();
    match style.as_str() {
        "" => {}
        "off" | "lite" | "full" => config.output_style = style,
        _ => return Err("terse is off, lite or full".into()),
    }
    // `terse` is the config's name for `full`.
    let shown = if config.output_style == "terse" { "full" } else { config.output_style.as_str() };
    let note = if is_style(&config.output_style) { "" } else { " (unknown value: no instruction is sent)" };
    Ok(format!("reply style: {shown}{note}. Projects can override it in .cortex.json (\"output_style\")"))
}

/// `/savings` rows: what the record measured, and what the lean helpers estimate. Kept in separate tables.
pub struct Report {
    pub measured: Vec<(String, String)>,
    pub estimated: Vec<(String, String)>,
}

impl Report {
    pub fn json(&self) -> Value {
        let pairs = |rows: &[(String, String)]| rows.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect::<serde_json::Map<_, _>>();
        json!({"measured": pairs(&self.measured), "estimated": pairs(&self.estimated), "note": "estimates use characters / 4 and are not provider numbers"})
    }
}

pub fn savings_report(record: &Record, savings_path: &Path, since: i64) -> Result<Report, String> {
    let usage = record.cortex_usage(since, 0).map_err(|e| e.to_string())?;
    let totals = &usage["totals"];
    let n = |key: &str| totals[key].as_i64().unwrap_or(0).to_string();
    let measured = vec![
        ("runs".into(), n("runs")),
        ("agent calls".into(), n("calls")),
        ("tokens in / out".into(), format!("{} / {}", n("tokens_in"), n("tokens_out"))),
        ("cache hits".into(), n("cache_hits")),
        ("API-equivalent cost".into(), format!("${:.2}", totals["cost_usd"].as_f64().unwrap_or(0.0))),
        ("saved by routing (vs your strongest model)".into(), format!("${:.2}", totals["saved_usd"].as_f64().unwrap_or(0.0))),
    ];
    let tally = Tally::load(savings_path);
    let mut estimated: Vec<(String, String)> = tally.0.iter().map(|(name, tokens)| (name.clone(), format!("~{tokens} tokens"))).collect();
    let total: u64 = tally.0.values().sum();
    estimated.push(("total".into(), format!("~{total} tokens kept out of prompts (all runs)")));
    Ok(Report { measured, estimated })
}

/// Apply first-run answer `step` (0-based into `SETUP_QUESTIONS`). An empty answer or `skip` keeps the default.
/// Returns a line for the user to see.
pub fn answer_setup(config: &mut Config, profile: &mut Profile, step: usize, answer: &str) -> String {
    let answer = answer.trim();
    if answer.is_empty() || answer.eq_ignore_ascii_case("skip") {
        return "skipped".into();
    }
    match step {
        0 => match answer.to_ascii_lowercase().as_str() {
            "full" | "lite" | "off" => {
                config.output_style = answer.to_ascii_lowercase();
                format!("reply style: {}", config.output_style)
            }
            _ => "not a style: kept full".into(),
        },
        _ => {
            profile.set("stack", answer);
            if profile.facts.contains_key("stack") { "saved to your profile".into() } else { "not stored: it looks like a secret".into() }
        }
    }
}

/// Mark first-run setup as finished so it is not asked again. The caller saves the config and profile.
pub fn finish_setup(config: &mut Config) {
    config.setup_done = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn me_sets_forgets_and_switches_and_keeps_secrets_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        assert!(me_command(&path, &["view"]).unwrap().contains("nothing stored yet"));
        assert!(me_command(&path, &["set", "editor", "neovim", "plugins"]).unwrap().contains("editor: neovim plugins"));
        assert!(me_command(&path, &["set", "token", "sk-abcdefghijklmnopqrstuvwxyz123456"]).is_err(), "secrets are refused");
        assert!(me_command(&path, &["forget", "editor"]).unwrap().contains("not be learned again"));
        assert!(!Profile::load(&path).unwrap().facts.contains_key("editor"));
        me_command(&path, &["off"]).unwrap();
        assert!(Profile::load(&path).unwrap().disabled);
        assert!(me_command(&path, &["bogus"]).is_err());
    }

    #[test]
    fn terse_sets_only_the_three_styles_and_setup_can_be_skipped() {
        let mut config = Config::default();
        assert_eq!(style_command(&mut config, "lite").map(|_| config.output_style.clone()), Ok("lite".into()));
        assert!(style_command(&mut config, "loud").is_err());
        assert_eq!(config.output_style, "lite");
        let mut profile = Profile::default();
        assert_eq!(answer_setup(&mut config, &mut profile, 0, ""), "skipped");
        assert_eq!(answer_setup(&mut config, &mut profile, 1, "skip"), "skipped");
        assert_eq!(answer_setup(&mut config, &mut profile, 0, "off"), "reply style: off");
        assert_eq!(config.output_style, "off");
        assert_eq!(answer_setup(&mut config, &mut profile, 1, "Rust, tokio"), "saved to your profile");
        assert_eq!(profile.facts["stack"], "Rust, tokio");
        finish_setup(&mut config);
        assert!(config.setup_done);
    }
}
