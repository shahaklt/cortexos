//! One call over every way the user reaches a model. Agent CLIs (Claude Code, Codex, Gemini) run
//! in the working directory and edit files themselves; Ollama and OpenAI-compatible APIs only
//! answer; a `command` provider runs any program that reads the prompt on stdin.

use super::models::{Config, ModelSpec};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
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
    /// Prompt tokens served from / written to the provider's prompt cache (Claude reports them).
    pub cache_read: u64,
    pub cache_created: u64,
}

/// About four characters a token: good enough for budgets when a provider reports no counts.
pub fn estimate_tokens(text: &str) -> u64 {
    (text.chars().count() as u64).div_ceil(4)
}

/// Something an agent is doing right now, for the TUI and the CLI to show.
#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    /// `read`, `search`, `web`, `shell`, `edit`, `agent`, `tool`, `think`, or `usage` (detail is "in out" tokens so far).
    pub kind: String,
    pub detail: String,
}

fn activity(kind: &str, detail: impl Into<String>) -> Activity {
    Activity { kind: kind.into(), detail: detail.into() }
}

/// What a Claude Code stream-json line says the agent is doing: its tool calls (what it reads,
/// searches, fetches, runs and edits) and the token usage so far. Unknown lines say nothing.
pub fn claude_activity(line: &str) -> Vec<Activity> {
    let Ok(value) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    if value["type"] != "assistant" {
        return Vec::new();
    }
    let message = &value["message"];
    let mut out = Vec::new();
    let usage = &message["usage"];
    if let Some(output) = usage["output_tokens"].as_u64() {
        let input: u64 = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"].iter().filter_map(|k| usage[*k].as_u64()).sum();
        out.push(activity("usage", format!("{input} {output}")));
    }
    for block in message["content"].as_array().into_iter().flatten() {
        let input = &block["input"];
        let text = |keys: &[&str]| keys.iter().find_map(|k| input[*k].as_str()).unwrap_or_default().chars().take(120).collect::<String>();
        match block["type"].as_str() {
            Some("thinking") => out.push(activity("think", "thinking")),
            Some("tool_use") => out.push(match block["name"].as_str().unwrap_or_default() {
                "Read" | "NotebookRead" => activity("read", text(&["file_path", "notebook_path"])),
                "Grep" | "Glob" | "LS" => activity("search", text(&["pattern", "path"])),
                "WebFetch" => activity("web", text(&["url"])),
                "WebSearch" => activity("web", format!("search: {}", text(&["query"]))),
                "Bash" => activity("shell", text(&["command"])),
                "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => activity("edit", text(&["file_path", "notebook_path"])),
                "Task" | "Agent" => activity("agent", text(&["description", "prompt"])),
                "TodoWrite" => continue,
                other => activity("tool", other.to_owned()),
            }),
            _ => {}
        }
    }
    out
}

/// Runs a process with a timeout, feeding `stdin`, and hands each line of stdout to `on_line` as
/// it arrives. Returns all of stdout, or stderr's tail on failure.
fn run_process(mut command: Command, stdin: Option<&str>, timeout: Duration, cancel: &AtomicBool, on_line: &mut dyn FnMut(&str)) -> Result<String, String> {
    command.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|err| format!("could not start {:?}: {err}", command.get_program()))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let text = text.to_owned();
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        });
    }
    let out = child.stdout.take().ok_or("no stdout")?;
    let mut err = child.stderr.take().ok_or("no stderr")?;
    let (lines, incoming) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let err_reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = err.read_to_string(&mut text);
        text
    });
    let deadline = Instant::now() + timeout;
    let mut stdout = String::new();
    let mut reading = true;
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("cancelled".into());
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("timed out after {}s", timeout.as_secs()));
        }
        if reading {
            match incoming.recv_timeout(Duration::from_millis(25)) {
                Ok(line) => {
                    on_line(&line);
                    stdout.push_str(&line);
                    stdout.push('\n');
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => reading = false,
            }
        } else {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(error) => return Err(error.to_string()),
            }
        }
    };
    let stderr = err_reader.join().unwrap_or_default();
    if status.success() {
        Ok(stdout)
    } else {
        let tail: String = stderr.trim().chars().rev().take(400).collect::<Vec<_>>().into_iter().rev().collect();
        Err(format!("exited with {status}: {tail}"))
    }
}

pub(crate) fn http_json(url: &str, key: Option<&str>, body: &Value, timeout: Duration) -> Result<Value, String> {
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
    complete_with(spec, config, system, prompt, cwd, &mut |_| {})
}

/// Like `complete`, and reports what the agent is doing as it works (Claude Code streams its tool calls).
pub fn complete_with(spec: &ModelSpec, config: &Config, system: &str, prompt: &str, cwd: &Path, on_activity: &mut dyn FnMut(Activity)) -> Result<Completion, String> {
    if config.cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    let started = Instant::now();
    let timeout = Duration::from_secs(config.timeout_secs);
    let finish = |text: String, tokens: Option<(u64, u64)>, cost_usd: Option<f64>| {
        let exact = tokens.is_some();
        let (tokens_in, tokens_out) = tokens.unwrap_or_else(|| (estimate_tokens(system) + estimate_tokens(prompt), estimate_tokens(&text)));
        Completion { text, tokens_in, tokens_out, exact, cost_usd, millis: started.elapsed().as_millis() as u64, cache_read: 0, cache_created: 0 }
    };
    match spec.provider.as_str() {
        "claude" => {
            let mut command = agent_cli("claude", config, cwd);
            command.args(["-p", "--output-format", "stream-json", "--verbose", "--permission-mode", if config.power && config.permission != "plan" { "bypassPermissions" } else { &config.permission }, "--append-system-prompt", system]);
            if !spec.model.is_empty() {
                command.args(["--model", &spec.model]);
            }
            if config.guard {
                command.args(["--disallowedTools", "Bash(git push:*)", "Bash(gh:*)", "Bash(npm publish:*)"]);
            }
            let output = run_process(command, Some(prompt), timeout, &config.cancel, &mut |line| {
                for item in claude_activity(line) {
                    on_activity(item);
                }
            })?;
            // The stream ends with one `result` line: the answer, the final usage and the cost.
            let value: Value = output
                .lines()
                .rev()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .find(|v| v["type"] == "result")
                .ok_or_else(|| format!("claude gave no result: {}", output.lines().last().unwrap_or_default().chars().take(200).collect::<String>()))?;
            if value["is_error"].as_bool().unwrap_or(false) {
                return Err(value["result"].as_str().unwrap_or("claude reported an error").to_owned());
            }
            let usage = &value["usage"];
            let tokens = usage["output_tokens"].as_u64().map(|out| {
                let input = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"].iter().filter_map(|k| usage[*k].as_u64()).sum();
                (input, out)
            });
            let mut done = finish(value["result"].as_str().unwrap_or_default().to_owned(), tokens, value["total_cost_usd"].as_f64());
            done.cache_read = usage["cache_read_input_tokens"].as_u64().unwrap_or(0);
            done.cache_created = usage["cache_creation_input_tokens"].as_u64().unwrap_or(0);
            Ok(done)
        }
        "codex" => {
            let mut command = agent_cli("codex", config, cwd);
            command.args(["exec", "--skip-git-repo-check"]);
            if config.power && config.permission != "plan" {
                command.arg("--dangerously-bypass-approvals-and-sandbox");
            }
            if !spec.model.is_empty() {
                command.args(["--model", &spec.model]);
            }
            command.arg(format!("{system}\n\n{prompt}"));
            Ok(finish(run_process(command, None, timeout, &config.cancel, &mut |_| {})?, None, None))
        }
        "gemini" => {
            let mut command = agent_cli("gemini", config, cwd);
            if !spec.model.is_empty() {
                command.args(["--model", &spec.model]);
            }
            command.args(["-p", &format!("{system}\n\n{prompt}")]);
            Ok(finish(run_process(command, None, timeout, &config.cancel, &mut |_| {})?, None, None))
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
            Ok(finish(run_process(command, Some(prompt), timeout, &config.cancel, &mut |_| {})?, None, None))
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
    fn cancelling_kills_a_running_agent_quickly() {
        let spec = ModelSpec { id: "slow".into(), provider: "command".into(), model: String::new(), command: Some("sleep 30".into()), base_url: None, key_env: None, min_level: 1, max_level: 4, in_per_mtok: 0.0, out_per_mtok: 0.0, orchestrator: false, edits: false, enabled: true };
        let config = Config::default();
        let flag = config.cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            flag.store(true, Ordering::Relaxed);
        });
        let started = Instant::now();
        let error = complete(&spec, &config, "", "hi", Path::new(".")).err().unwrap();
        assert_eq!(error, "cancelled");
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn claude_stream_lines_become_activity() {
        let line = r#"{"type":"assistant","message":{"usage":{"input_tokens":10,"cache_read_input_tokens":90,"output_tokens":7},"content":[{"type":"text","text":"hi"},{"type":"tool_use","name":"Read","input":{"file_path":"src/main.rs"}},{"type":"tool_use","name":"WebFetch","input":{"url":"https://example.com/x"}},{"type":"tool_use","name":"Grep","input":{"pattern":"fn main"}},{"type":"tool_use","name":"Bash","input":{"command":"cargo test"}},{"type":"tool_use","name":"Edit","input":{"file_path":"a.rs"}},{"type":"tool_use","name":"TodoWrite","input":{}},{"type":"tool_use","name":"mcp__cortexos__find","input":{}}]}}"#;
        let got: Vec<(String, String)> = claude_activity(line).into_iter().map(|a| (a.kind, a.detail)).collect();
        let pairs: Vec<(&str, &str)> = got.iter().map(|(k, d)| (k.as_str(), d.as_str())).collect();
        assert_eq!(pairs, vec![("usage", "100 7"), ("read", "src/main.rs"), ("web", "https://example.com/x"), ("search", "fn main"), ("shell", "cargo test"), ("edit", "a.rs"), ("tool", "mcp__cortexos__find")]);
        assert!(claude_activity("not json").is_empty());
        assert!(claude_activity(r#"{"type":"result","result":"x"}"#).is_empty());
    }

    #[test]
    fn lines_are_streamed_to_the_callback_as_they_arrive() {
        let mut command = Command::new("sh");
        command.args(["-c", "echo one; sleep 0.2; echo two"]);
        let mut seen: Vec<(String, Instant)> = Vec::new();
        let begun = Instant::now();
        let out = run_process(command, None, Duration::from_secs(5), &AtomicBool::new(false), &mut |l| seen.push((l.to_owned(), Instant::now()))).unwrap();
        assert_eq!(out, "one\ntwo\n");
        assert_eq!(seen.len(), 2);
        assert!(seen[0].1.duration_since(begun) < Duration::from_millis(180), "the first line arrived before the process ended");
    }

    #[test]
    fn api_models_are_refused_on_a_subscription_only_config() {
        let spec = ModelSpec { id: "x".into(), provider: "openai".into(), model: "m".into(), command: None, base_url: None, key_env: Some("K".into()), min_level: 1, max_level: 4, in_per_mtok: 0.0, out_per_mtok: 0.0, orchestrator: false, edits: false, enabled: true };
        let error = complete(&spec, &Config::default(), "", "hi", Path::new(".")).err().unwrap();
        assert!(error.contains("subscriptions only"), "{error}");
    }
}
