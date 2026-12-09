//! One call over every way the user reaches a model. Agent CLIs (Claude Code, Codex, Gemini) run
//! in the working directory and edit files themselves; Ollama and OpenAI-compatible APIs only
//! answer; a `command` provider runs any program that reads the prompt on stdin.

use super::models::{Config, ModelSpec};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub struct Completion {
    pub text: String,
    pub tokens_in: u64,
    pub tokens_out: u64,
    /// Token counts came from the provider, not an estimate.
    pub exact: bool,
    /// A cost the provider reported itself, in dollars.
    pub cost_usd: Option<f64>,
    pub millis: u64,
}

/// About four characters a token: good enough for budgets when a provider reports no counts.
pub fn estimate_tokens(text: &str) -> u64 {
    (text.chars().count() as u64).div_ceil(4)
}

/// Runs a process with a timeout, feeding `stdin`. Returns stdout, or stderr's tail on failure.
fn run_process(mut command: Command, stdin: Option<&str>, timeout: Duration) -> Result<String, String> {
    command.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|err| format!("could not start {:?}: {err}", command.get_program()))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let text = text.to_owned();
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        });
    }
    let mut out = child.stdout.take().ok_or("no stdout")?;
    let mut err = child.stderr.take().ok_or("no stderr")?;
    let out_reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = out.read_to_string(&mut text);
        text
    });
    let err_reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = err.read_to_string(&mut text);
        text
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("timed out after {}s", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(error) => return Err(error.to_string()),
        }
    };
    let stdout = out_reader.join().unwrap_or_default();
    let stderr = err_reader.join().unwrap_or_default();
    if status.success() {
        Ok(stdout)
    } else {
        let tail: String = stderr.trim().chars().rev().take(400).collect::<Vec<_>>().into_iter().rev().collect();
        Err(format!("exited with {status}: {tail}"))
    }
}

fn http_json(url: &str, key: Option<&str>, body: &Value, timeout: Duration) -> Result<Value, String> {
    let mut request = ureq::post(url).timeout(timeout).set("Content-Type", "application/json");
    if let Some(key) = key {
        request = request.set("Authorization", &format!("Bearer {key}"));
    }
    let response = request.send_string(&body.to_string()).map_err(|err| match err {
        ureq::Error::Status(code, response) => format!("HTTP {code}: {}", response.into_string().unwrap_or_default().chars().take(300).collect::<String>()),
        other => other.to_string(),
    })?;
    serde_json::from_str(&response.into_string().map_err(|err| err.to_string())?).map_err(|err| err.to_string())
}

/// Variables that would make an agent CLI bill an API account instead of the user's subscription.
const API_CREDENTIALS: &[&str] = &[
    "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "OPENAI_API_KEY", "CODEX_API_KEY", "GEMINI_API_KEY",
    "GOOGLE_API_KEY", "GOOGLE_GENAI_USE_VERTEXAI", "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX",
];

/// Starts an agent CLI on the user's subscription login: API credentials are removed from its
/// environment unless the user opted in, so a stray key in the shell can never turn usage into spend.
fn agent_cli(program: &str, config: &Config, cwd: &Path) -> Command {
    let mut command = Command::new(program);
    command.current_dir(cwd);
    if !config.allow_api_keys {
        for name in API_CREDENTIALS {
            command.env_remove(name);
        }
    }
    command
}

pub fn complete(spec: &ModelSpec, config: &Config, system: &str, prompt: &str, cwd: &Path) -> Result<Completion, String> {
    let started = Instant::now();
    let timeout = Duration::from_secs(config.timeout_secs);
    let finish = |text: String, tokens: Option<(u64, u64)>, cost_usd: Option<f64>| {
        let exact = tokens.is_some();
        let (tokens_in, tokens_out) = tokens.unwrap_or_else(|| (estimate_tokens(system) + estimate_tokens(prompt), estimate_tokens(&text)));
        Completion { text, tokens_in, tokens_out, exact, cost_usd, millis: started.elapsed().as_millis() as u64 }
    };
    match spec.provider.as_str() {
        "claude" => {
            let mut command = agent_cli("claude", config, cwd);
            command.args(["-p", "--output-format", "json", "--permission-mode", &config.permission, "--append-system-prompt", system]);
            if !spec.model.is_empty() {
                command.args(["--model", &spec.model]);
            }
            let output = run_process(command, Some(prompt), timeout)?;
            let value: Value = serde_json::from_str(output.trim()).map_err(|err| format!("claude output was not JSON: {err}"))?;
            if value["is_error"].as_bool().unwrap_or(false) {
                return Err(value["result"].as_str().unwrap_or("claude reported an error").to_owned());
            }
            let usage = &value["usage"];
            let tokens = usage["output_tokens"].as_u64().map(|out| {
                let input = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"].iter().filter_map(|k| usage[*k].as_u64()).sum();
                (input, out)
            });
            Ok(finish(value["result"].as_str().unwrap_or_default().to_owned(), tokens, value["total_cost_usd"].as_f64()))
        }
        "codex" => {
            let mut command = agent_cli("codex", config, cwd);
            command.args(["exec", "--skip-git-repo-check"]);
            if !spec.model.is_empty() {
                command.args(["--model", &spec.model]);
            }
            command.arg(format!("{system}\n\n{prompt}"));
            Ok(finish(run_process(command, None, timeout)?, None, None))
        }
        "gemini" => {
            let mut command = agent_cli("gemini", config, cwd);
            if !spec.model.is_empty() {
                command.args(["--model", &spec.model]);
            }
            command.args(["-p", &format!("{system}\n\n{prompt}")]);
            Ok(finish(run_process(command, None, timeout)?, None, None))
        }
        "ollama" => {
            let base = spec.base_url.as_deref().unwrap_or("http://127.0.0.1:11434");
            let reply = http_json(
                &format!("{base}/api/chat"),
                None,
                &json!({"model": spec.model, "stream": false, "options": {"num_predict": config.max_output_tokens},
                        "messages": [{"role": "system", "content": system}, {"role": "user", "content": prompt}]}),
                timeout,
            )?;
            let tokens = reply["eval_count"].as_u64().map(|out| (reply["prompt_eval_count"].as_u64().unwrap_or_default(), out));
            Ok(finish(reply["message"]["content"].as_str().unwrap_or_default().to_owned(), tokens, None))
        }
        "openai" => {
            if !config.allow_api_keys {
                return Err("this model needs an API key, and cortex-cli runs on subscriptions only. Set allow_api_keys to true in the config to use it".into());
            }
            let base = spec.base_url.as_deref().unwrap_or("https://api.openai.com/v1");
            let key = spec.key_env.as_deref().and_then(|name| std::env::var(name).ok());
            if spec.key_env.is_some() && key.is_none() {
                return Err(format!("environment variable {} is not set", spec.key_env.as_deref().unwrap_or_default()));
            }
            let reply = http_json(
                &format!("{}/chat/completions", base.trim_end_matches('/')),
                key.as_deref(),
                &json!({"model": spec.model, "max_tokens": config.max_output_tokens,
                        "messages": [{"role": "system", "content": system}, {"role": "user", "content": prompt}]}),
                timeout,
            )?;
            let tokens = reply["usage"]["completion_tokens"].as_u64().map(|out| (reply["usage"]["prompt_tokens"].as_u64().unwrap_or_default(), out));
            Ok(finish(reply["choices"][0]["message"]["content"].as_str().unwrap_or_default().to_owned(), tokens, None))
        }
        "command" => {
            let line = spec.command.as_deref().ok_or("a command model needs a `command`")?;
            let mut command = Command::new("sh");
            command.current_dir(cwd).args(["-c", line]).env("CORTEX_SYSTEM", system);
            Ok(finish(run_process(command, Some(prompt), timeout)?, None, None))
        }
        other => Err(format!("unknown provider {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_start_without_api_credentials_unless_allowed() {
        let removed = |config: &Config| {
            let command = agent_cli("claude", config, Path::new("."));
            command.get_envs().filter(|(name, value)| value.is_none() && API_CREDENTIALS.contains(&name.to_str().unwrap())).count()
        };
        assert_eq!(removed(&Config::default()), API_CREDENTIALS.len());
        assert_eq!(removed(&Config { allow_api_keys: true, ..Config::default() }), 0);
    }

    #[test]
    fn api_models_are_refused_on_a_subscription_only_config() {
        let spec = ModelSpec { id: "x".into(), provider: "openai".into(), model: "m".into(), command: None, base_url: None, key_env: Some("K".into()), min_level: 1, max_level: 4, in_per_mtok: 0.0, out_per_mtok: 0.0, orchestrator: false, edits: false, enabled: true };
        let error = complete(&spec, &Config::default(), "", "hi", Path::new(".")).err().unwrap();
        assert!(error.contains("subscriptions only"), "{error}");
    }
}
