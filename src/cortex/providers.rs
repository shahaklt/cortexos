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

fn claude_tokens(usage: &Value) -> Option<(u64, u64)> {
    let mut input = usage["input_tokens"].as_u64()?;
    for key in ["cache_read_input_tokens", "cache_creation_input_tokens"] {
        if let Some(value) = usage.get(key) {
            input = input.checked_add(value.as_u64()?)?;
        }
    }
    Some((input, usage["output_tokens"].as_u64()?))
}

fn claude_result(output: &str) -> Option<Value> {
    output.lines().rev().filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|value| value["type"] == "result")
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
    if let Some((input, output)) = claude_tokens(&message["usage"]) {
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

pub(super) fn codex_rpc<T>(
    config: &Config, cwd: &Path,
    work: impl FnOnce(&mut dyn FnMut(&str, Value) -> Result<Value, String>) -> Result<T, String>,
) -> Result<T, String> {
    let mut child = agent_cli("codex", config, cwd)
        .args(["app-server", "--listen", "stdio://"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().map_err(|err| format!("could not start Codex app-server: {err}"))?;
    let mut input = child.stdin.take().expect("piped stdin");
    let output = child.stdout.take().expect("piped stdout");
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(output).lines().map_while(Result::ok) {
            if send.send(line).is_err() { break; }
        }
    });
    let result = (|| {
        let mut id = 0;
        let mut call = |method: &str, params: Value| {
            id += 1;
            writeln!(input, "{}", json!({"id": id, "method": method, "params": params}))
                .map_err(|err| err.to_string())?;
            let deadline = Instant::now() + Duration::from_secs(config.timeout_secs.min(8));
            loop {
                if config.cancel.load(Ordering::Relaxed) { return Err("cancelled".into()); }
                if Instant::now() >= deadline { return Err(format!("Codex {method} timed out")); }
                let line = match receive.recv_timeout(Duration::from_millis(50)) {
                    Ok(line) => line,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(_) => return Err(format!("Codex app-server exited during {method}")),
                };
                let event: Value = serde_json::from_str(&line).map_err(|err| err.to_string())?;
                if event["id"].as_u64() != Some(id) { continue; }
                if let Some(result) = event.get("result") {
                    if method == "initialize" {
                        writeln!(input, "{{\"method\":\"initialized\"}}").map_err(|err| err.to_string())?;
                    }
                    return Ok(result.clone());
                }
                return Err(format!("Codex {method}: {}", event["error"]));
            }
        };
        call("initialize", json!({"clientInfo":{"name":"cortex_cli","version":env!("CARGO_PKG_VERSION")}}))?;
        work(&mut call)
    })();
    let _ = child.kill();
    let _ = child.wait();
    result
}

fn codex_sandbox(config: &Config, native: &Value, requirements: &Value) -> Result<Option<&'static str>, String> {
    if config.guard { return Err("Codex exec cannot enforce Cortex's unattended command restrictions".into()); }
    if !native.is_object() { return Err("Codex returned no effective configuration".into()); }
    if !native["approval_policy"].is_null() && native["approval_policy"] != "never" {
        return Err(format!("Codex exec cannot honor approval policy {}", native["approval_policy"]));
    }
    let requested = match config.permission.as_str() {
        "plan" => "read-only",
        "acceptEdits" => "workspace-write",
        mode => return Err(format!("unsupported Codex execution mode: {mode}")),
    };
    if native["sandbox_mode"] == "read-only" && requested == "workspace-write" {
        return Err("Cortex acceptEdits conflicts with Codex's configured read-only sandbox".into());
    }
    if !native["sandbox_mode"].is_null()
        && !matches!(native["sandbox_mode"].as_str(), Some("read-only" | "workspace-write" | "danger-full-access"))
    {
        return Err("unsupported Codex sandbox configuration".into());
    }
    let approvals = &requirements["allowedApprovalPolicies"];
    if !approvals.is_null() && !approvals.as_array().is_some_and(|allowed| allowed.iter().any(|entry| entry == "never")) {
        return Err("Codex managed approval policy excludes never".into());
    }
    let configured_profile = native["default_permissions"].as_str().or(requirements["defaultPermissions"].as_str());
    if let Some(profile) = configured_profile {
        let matching = matches!((profile, requested), (":read-only", "read-only") | (":workspace", "workspace-write"));
        if matching && native["sandbox_mode"].is_null() {
            return Ok(None);
        }
        return Err(format!("Cortex {} cannot preserve Codex permissions profile {profile}", config.permission));
    }
    if !requirements["allowedPermissionProfiles"].is_null() {
        return Err("Codex managed permissions profiles require a compatible default profile".into());
    }
    let modes = &requirements["allowedSandboxModes"];
    if !modes.is_null() && !modes.as_array().is_some_and(|allowed| allowed.iter().any(|entry| entry == requested)) {
        return Err(format!("Codex managed sandbox modes exclude {requested}"));
    }
    Ok(Some(requested))
}

fn codex_result(output: &str) -> Result<(String, (u64, u64)), String> {
    let mut answer = None;
    let mut usage = None;
    // Newer Codex builds can print plain warnings among the JSON events; only `{` lines are events.
    for line in output.lines().map(str::trim).filter(|line| line.starts_with('{')) {
        let event: Value = serde_json::from_str(line).map_err(|err| format!("invalid Codex event: {err}"))?;
        match event["type"].as_str() {
            Some("item.completed") if event["item"]["type"] == "agent_message" => {
                answer = event["item"]["text"].as_str().map(str::to_owned);
            }
            Some("turn.completed") => {
                // Cached input is already included in input_tokens.
                usage = event["usage"]["input_tokens"].as_u64().zip(event["usage"]["output_tokens"].as_u64());
            }
            Some("turn.failed") => return Err(event["error"]["message"].as_str().unwrap_or("Codex turn failed").to_owned()),
            _ => {}
        }
    }
    Ok((answer.ok_or("Codex returned no answer")?, usage.ok_or("Codex returned no native token usage")?))
}

/// `acceptEdits` / `plan` in cortex's own words, mapped to agy's `--mode` values.
fn agent_mode(config: &Config) -> &'static str {
    if config.permission == "plan" { "plan" } else { "accept-edits" }
}

/// `agy -p --output-format json`: one object with the answer, its status and the token usage.
fn parse_agy(output: &str) -> Result<(String, Option<(u64, u64)>), String> {
    let value: Value = serde_json::from_str(output).map_err(|err| format!("agy gave no JSON: {err}"))?;
    if value["status"] != "SUCCESS" {
        return Err(format!("agy {}", value["status"].as_str().unwrap_or("failed")));
    }
    let usage = &value["usage"];
    let tokens = usage["output_tokens"].as_u64().map(|out| (usage["input_tokens"].as_u64().unwrap_or_default(), out));
    Ok((value["response"].as_str().unwrap_or_default().to_owned(), tokens))
}

/// `opencode run --format json`: text parts make the answer; each `step_finish` carries the tokens and cost.
fn parse_opencode(output: &str) -> Result<(String, Option<(u64, u64)>, f64), String> {
    let (mut text, mut steps, mut tokens_in, mut tokens_out, mut cost) = (String::new(), 0, 0, 0, 0.0);
    for event in output.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
        match event["type"].as_str() {
            Some("text") => text.push_str(event["part"]["text"].as_str().unwrap_or_default()),
            Some("step_finish") => {
                let part = &event["part"];
                steps += 1;
                tokens_in += part["tokens"]["input"].as_u64().unwrap_or_default();
                tokens_out += part["tokens"]["output"].as_u64().unwrap_or_default();
                cost += part["cost"].as_f64().unwrap_or_default();
            }
            Some("error") => return Err(format!("opencode: {}", event["error"]["name"].as_str().unwrap_or("error"))),
            _ => {}
        }
    }
    if text.is_empty() {
        return Err("opencode returned no text".into());
    }
    Ok((text, (steps > 0).then_some((tokens_in, tokens_out)), cost))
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
            let value = claude_result(&output)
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
            let effort = config.codex_effort.as_deref().filter(|_| config.pinned.as_deref() == Some(&spec.id));
            if let Some(effort) = effort {
                config.validate_effort(spec, effort)?;
            }
            let sandbox = codex_rpc(config, cwd, |call| {
                let response = call("config/read", json!({"cwd": cwd, "includeLayers": false}))?;
                if cwd.ancestors().any(|path| response["config"]["projects"][path.to_string_lossy().as_ref()]["trust_level"] == "untrusted") {
                    return Err("Codex exec cannot honor the project's untrusted approval policy".into());
                }
                let requirements = call("configRequirements/read", json!({}))?;
                codex_sandbox(config, &response["config"], &requirements["requirements"])
            })?;
            let mut command = agent_cli("codex", config, cwd);
            command.args(["exec", "--skip-git-repo-check", "--json"]);
            if config.power && config.permission != "plan" {
                command.arg("--dangerously-bypass-approvals-and-sandbox");
            }
            if !spec.model.is_empty() {
                command.args(["--model", &spec.model]);
            }
            if let Some(effort) = effort {
                command.args(["-c", &format!("model_reasoning_effort={}", json!(effort))]);
            }
            command.arg("-");
            let output = run_process(command, Some(&format!("{system}\n\n{prompt}")), timeout, &config.cancel, &mut |_| {})?;
            let (answer, tokens) = codex_result(&output)?;
            Ok(finish(answer, Some(tokens), None))
        }
        "agy" => {
            let mut command = agent_cli("agy", config, cwd);
            command.args(["--mode", if config.permission == "acceptEdits" { "accept-edits" } else { "plan" }]);
            if !spec.model.is_empty() {
                command.args(["--model", &spec.model]);
            }
            command.arg(format!("--print={system}\n\n{prompt}"));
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
        "agy" => {
            let mut command = agent_cli("agy", config, cwd);
            command.args(["-p", &format!("{system}\n\n{prompt}"), "--output-format", "json", "--mode", agent_mode(config)]);
            if !spec.model.is_empty() {
                command.args(["--model", &spec.model]);
            }
            let (text, tokens) = parse_agy(&run_process(command, None, timeout, &config.cancel, &mut |_| {})?)?;
            Ok(finish(text, tokens, None))
        }
        "opencode" => {
            let mut command = agent_cli("opencode", config, cwd);
            command.args(["run", "--standalone", "--format", "json"]);
            if !spec.model.is_empty() {
                command.args(["--model", &spec.model]);
            }
            if config.permission != "plan" {
                command.arg("--auto");
            }
            command.arg(format!("{system}\n\n{prompt}"));
            let (text, tokens, cost) = parse_opencode(&run_process(command, None, timeout, &config.cancel, &mut |_| {})?)?;
            Ok(finish(text, tokens, Some(cost)))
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
            let tokens = reply["prompt_eval_count"].as_u64().zip(reply["eval_count"].as_u64());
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
            let tokens = reply["usage"]["prompt_tokens"].as_u64().zip(reply["usage"]["completion_tokens"].as_u64());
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
    fn codex_modes_and_native_usage() {
        let mut config = Config::default();
        assert_eq!(codex_sandbox(&config, &json!({}), &Value::Null).unwrap(), Some("workspace-write"));
        assert!(codex_sandbox(&config, &json!({"sandbox_mode":"read-only"}), &Value::Null).is_err());
        config.permission = "plan".into();
        assert_eq!(codex_sandbox(&config, &json!({"sandbox_mode":"workspace-write"}), &Value::Null).unwrap(), Some("read-only"));
        assert_eq!(codex_sandbox(&config, &json!({"default_permissions":":read-only"}), &Value::Null).unwrap(), None);
        assert!(codex_sandbox(&config, &json!({"default_permissions":"custom"}), &Value::Null).is_err());
        assert!(codex_sandbox(&config, &json!({"approval_policy":"on-request"}), &Value::Null).is_err());
        assert!(codex_sandbox(&config, &json!({}), &json!({"allowedSandboxModes":["workspace-write"]})).is_err());
        let output = concat!(
            "{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"OK\"}}\n",
            "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":100,\"cached_input_tokens\":80,\"output_tokens\":12,\"reasoning_output_tokens\":8}}",
        );
        assert_eq!(codex_result(output).unwrap(), ("OK".into(), (100, 12)));
        let noisy = format!("warning: Skill descriptions were shortened\n{output}");
        assert_eq!(codex_result(&noisy).unwrap(), ("OK".into(), (100, 12)), "plain warning lines are skipped");
    }

    #[test]
    #[ignore = "requires a signed-in Codex CLI and consumes subscription usage"]
    fn codex_live_smoke() {
        let mut config = Config { permission: "plan".into(), timeout_secs: 60, ..Config::default() };
        config.refresh_codex();
        let (id, model) = config.codex_catalog.iter().find(|(_, model)| model.is_default)
            .expect("Codex catalog default");
        let id = id.clone();
        let effort = model.default_reasoning_effort.clone();
        config.select_model(&id, effort.as_deref()).unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let result = complete(config.get(&id).unwrap(), &config, "Reply exactly CORTEX_OK. Do not use tools.", "Reply now.", cwd.path()).unwrap();
        assert_eq!(result.text.trim(), "CORTEX_OK");
        assert!(result.exact && result.tokens_in > 0 && result.tokens_out > 0);
        let target = cwd.path().join("forbidden");
        codex_rpc(&config, cwd.path(), |call| {
            let result = call("command/exec", json!({
                "command": ["touch", target.to_str().unwrap()],
                "cwd": cwd.path(),
                "sandboxPolicy": {"type": "readOnly"},
                "timeoutMs": 3000
            }))?;
            assert_ne!(result["exitCode"], 0);
            assert!(result["stderr"].as_str().unwrap_or_default().contains("Operation not permitted")
                || result["stderr"].as_str().unwrap_or_default().contains("Permission denied"));
            assert!(!target.exists());
            Ok(())
        }).unwrap();
    }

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
    fn claude_counts_final_usage_once_with_cache_and_thinking() {
        let stream = r#"{"type":"assistant","message":{"id":"msg_1","usage":{"input_tokens":2,"cache_read_input_tokens":50,"output_tokens":3}}}
{"type":"assistant","message":{"id":"msg_1","usage":{"input_tokens":2,"cache_read_input_tokens":50,"output_tokens":7}}}
{"type":"result","usage":{"input_tokens":4,"cache_read_input_tokens":100,"cache_creation_input_tokens":20,"output_tokens":15,"output_tokens_details":{"thinking_tokens":6}}}"#;
        let result = claude_result(stream).unwrap();
        assert_eq!(claude_tokens(&result["usage"]), Some((124, 15)));
        assert_eq!(claude_tokens(&json!({"output_tokens": 15})), None);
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
    fn agy_and_opencode_replies_are_parsed() {
        let agy = r#"{"status":"SUCCESS","response":"ok\n","usage":{"input_tokens":24,"output_tokens":20}}"#;
        assert_eq!(parse_agy(agy).unwrap(), ("ok\n".to_owned(), Some((24, 20))));
        assert!(parse_agy(r#"{"status":"ERROR"}"#).unwrap_err().contains("ERROR"));
        assert!(parse_agy("not json").is_err());
        let opencode = concat!(
            r#"{"type":"step_start","part":{"type":"step-start"}}"#, "\n",
            r#"{"type":"text","part":{"type":"text","text":"pong"}}"#, "\n",
            r#"{"type":"step_finish","part":{"type":"step-finish","cost":0,"tokens":{"input":35,"output":10}}}"#, "\n"
        );
        assert_eq!(parse_opencode(opencode).unwrap(), ("pong".to_owned(), Some((35, 10)), 0.0));
        assert!(parse_opencode(r#"{"type":"step_start"}"#).is_err());
    }

    #[test]
    fn api_models_are_refused_on_a_subscription_only_config() {
        let spec = ModelSpec { id: "x".into(), provider: "openai".into(), model: "m".into(), command: None, base_url: None, key_env: Some("K".into()), min_level: 1, max_level: 4, in_per_mtok: 0.0, out_per_mtok: 0.0, orchestrator: false, edits: false, enabled: true };
        let error = complete(&spec, &Config::default(), "", "hi", Path::new(".")).err().unwrap();
        assert!(error.contains("subscriptions only"), "{error}");
    }
}
