//! `cortex mcp`: the cortex-cli tools as an MCP server, so a Claude Code session can use them.
//! Claude Code's own Remote Control puts a local session on your phone; add this server to that
//! Claude Code and everything below is available from the phone, running on this computer.
//!
//! Each tool runs the matching `cortex` command as a child process with its arguments passed one
//! by one (never through a shell), so the phone sees exactly what the terminal would print.

use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::Path;

/// Runs `cortex <args>` in `cwd` and returns what it printed.
pub type Exec<'a> = &'a dyn Fn(&[String], Option<&Path>) -> Result<String, String>;

fn schema(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required})
}

pub fn tools() -> Vec<Value> {
    let cwd = json!({"type": "string", "description": "Project folder to work in (default: the folder the server started in)"});
    let t = |name: &str, desc: &str, input: Value| json!({"name": name, "description": desc, "inputSchema": input});
    vec![
        t("cortex_run", "Give cortex a task and wait for the result. Cortex routes it to the cheapest model that can do it, keeps a shared memory, and retries with new approaches if it fails. Can take minutes.",
          schema(json!({"task": {"type": "string"}, "mode": {"type": "string", "enum": ["eco", "balanced", "max"]}, "cwd": cwd}), &["task"])),
        t("cortex_queue", "Start a task in the background and return at once. Check it later with cortex_status or cortex_orders. `playbook` picks the stages: feature, bugfix, refactor, review, research, swarm or arena.",
          schema(json!({"task": {"type": "string"}, "playbook": {"type": "string", "enum": ["auto", "feature", "bugfix", "refactor", "review", "research", "swarm", "arena"]}, "workers": {"type": "integer", "minimum": 2, "maximum": 6}, "cwd": cwd}), &["task"])),
        t("cortex_status", "Loop state, order counts, approval mode, power, and spend.", schema(json!({"cwd": cwd}), &[])),
        t("cortex_orders", "List pilot orders with their stages and results.", schema(json!({"cwd": cwd}), &[])),
        t("cortex_held", "Show changes held for approval: the file list, or the diff of one file.", schema(json!({"file": {"type": "string"}, "cwd": cwd}), &[])),
        t("cortex_approve", "Merge held changes into the checkout: all of them, or only the named files.", schema(json!({"files": {"type": "array", "items": {"type": "string"}}, "cwd": cwd}), &[])),
        t("cortex_reject", "Discard the held changes.", schema(json!({"cwd": cwd}), &[])),
        t("cortex_approval", "Read or set how edits are approved: plan (read-only), ask (hold the diff), edits, auto (commit when tests pass).", schema(json!({"mode": {"type": "string", "enum": ["plan", "ask", "edits", "auto"]}}), &[])),
        t("cortex_mode", "Read or set how hard cortex saves usage.", schema(json!({"mode": {"type": "string", "enum": ["eco", "balanced", "max"]}}), &[])),
        t("cortex_power", "Read whether power mode is on. It can be turned off from here but only switched on at the computer.", schema(json!({"off": {"type": "boolean"}}), &[])),
        t("cortex_backlog_add", "Add a job to the project's backlog checklist.", schema(json!({"job": {"type": "string"}, "cwd": cwd}), &["job"])),
        t("cortex_pilot", "Start or stop the autonomous loop that works through the backlog.", schema(json!({"action": {"type": "string", "enum": ["start", "once", "stop"]}, "cwd": cwd}), &["action"])),
        t("cortex_usage", "What agents used and what routing saved.", schema(json!({}), &[])),
        t("cortex_forecast", "Spend pace and when today's budget runs out.", schema(json!({}), &[])),
        t("cortex_log", "The pilot's work log: what each stage did.", schema(json!({"cwd": cwd}), &[])),
    ]
}

fn text(args: &Value, key: &str) -> Option<String> {
    args[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// The command line for a tool call, and the folder to run it in.
pub fn plan(name: &str, args: &Value) -> Result<(Vec<String>, Option<String>), String> {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let need = |key: &str| text(args, key).ok_or_else(|| format!("{key} is required"));
    let cwd = text(args, "cwd");
    let argv = match name {
        "cortex_run" => {
            let mut v = s(&["run"]);
            if let Some(m) = text(args, "mode") { v.extend(s(&["--mode"])); v.push(m); }
            v.push(need("task")?);
            v
        }
        "cortex_queue" => {
            let mut v = s(&["pilot"]);
            let (task, playbook) = (need("task")?, text(args, "playbook").unwrap_or_else(|| "auto".into()));
            match playbook.as_str() {
                "auto" => v.push("run".into()),
                "swarm" | "arena" => { v.push(playbook); v.push(args["workers"].as_u64().unwrap_or(3).clamp(2, 6).to_string()); }
                other => v.push(other.to_owned()),
            }
            v.push(task);
            v
        }
        "cortex_status" => s(&["pilot", "status"]),
        "cortex_orders" => s(&["pilot", "orders"]),
        "cortex_held" => { let mut v = s(&["held"]); if let Some(f) = text(args, "file") { v.push(f); } v }
        "cortex_approve" => { let mut v = s(&["approve"]); v.extend(args["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).map(str::to_owned)); v }
        "cortex_reject" => s(&["reject"]),
        "cortex_approval" => { let mut v = s(&["approval"]); if let Some(m) = text(args, "mode") { v.push(m); } v }
        "cortex_mode" => { let mut v = s(&["mode"]); if let Some(m) = text(args, "mode") { v.push(m); } v }
        "cortex_power" => if args["off"].as_bool() == Some(true) { s(&["power", "off"]) } else { s(&["power"]) },
        "cortex_backlog_add" => { let mut v = s(&["pilot", "add"]); v.push(need("job")?); v }
        "cortex_pilot" => match text(args, "action").as_deref() {
            Some(a @ ("start" | "once" | "stop")) => s(&["pilot", a]),
            _ => return Err("action is start, once or stop".into()),
        },
        "cortex_usage" => s(&["usage"]),
        "cortex_forecast" => s(&["forecast"]),
        "cortex_log" => s(&["pilot", "log"]),
        other => return Err(format!("unknown tool {other}")),
    };
    // A job text that begins with dashes would be read as a flag by the command.
    if argv.iter().skip(1).any(|a| a.starts_with("--") && !matches!(a.as_str(), "--mode")) {
        return Err("text may not start with --".into());
    }
    Ok((argv, cwd))
}

/// Serves MCP over lines of JSON until the input ends.
pub fn serve(exec: Exec, input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
    for line in input.lines() {
        let line = line?;
        let Ok(request) = serde_json::from_str::<Value>(&line) else { continue };
        let id = request.get("id").cloned();
        let method = request["method"].as_str().unwrap_or_default();
        let result = match method {
            "initialize" => json!({"protocolVersion": request["params"]["protocolVersion"].as_str().unwrap_or("2024-11-05"), "capabilities": {"tools": {}}, "serverInfo": {"name": "cortex", "version": env!("CARGO_PKG_VERSION")}}),
            "ping" => json!({}),
            "tools/list" => json!({"tools": tools()}),
            "tools/call" => {
                let name = request["params"]["name"].as_str().unwrap_or_default();
                let outcome = plan(name, &request["params"]["arguments"]).and_then(|(argv, cwd)| {
                    let dir = match cwd { Some(d) => { let p = std::path::PathBuf::from(&d); if !p.is_dir() { return Err(format!("{d} is not a folder")); } Some(p) } None => None };
                    exec(&argv, dir.as_deref())
                });
                match outcome {
                    Ok(out) => json!({"content": [{"type": "text", "text": if out.trim().is_empty() { "(done, nothing printed)".to_owned() } else { out }}]}),
                    Err(e) => json!({"isError": true, "content": [{"type": "text", "text": e}]}),
                }
            }
            _ => { if id.is_none() { continue; } json!({}) }
        };
        if let Some(id) = id {
            writeln!(output, "{}", json!({"jsonrpc": "2.0", "id": id, "result": result}))?;
            output.flush()?;
        }
    }
    Ok(())
}

/// Runs the real `cortex` next to this one.
pub fn exec_self(argv: &[String], cwd: Option<&Path>) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = std::process::Command::new(exe);
    command.args(argv).stdin(std::process::Stdio::null());
    if let Some(dir) = cwd { command.current_dir(dir); }
    // Starting and stopping the loop must not hold the phone's request open.
    let detach = argv.first().map(String::as_str) == Some("pilot") && matches!(argv.get(1).map(String::as_str), Some("start" | "once" | "run" | "swarm" | "arena" | "feature" | "bugfix" | "refactor" | "review" | "research"));
    if detach {
        command.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map_err(|e| e.to_string())?;
        return Ok("started in the background; cortex_status shows progress".into());
    }
    let out = command.output().map_err(|e| e.to_string())?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() || text.trim().is_empty() {
        text.push_str(&String::from_utf8_lossy(&out.stderr));
    }
    if out.status.success() { Ok(text) } else { Err(text) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(lines: &[Value]) -> Vec<Value> {
        let input = lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        let mut out = Vec::new();
        let echo = |argv: &[String], cwd: Option<&Path>| Ok(format!("ran {} in {:?}", argv.join(" | "), cwd));
        serve(&echo, input.as_bytes(), &mut out).unwrap();
        String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn the_server_lists_tools_and_answers_calls() {
        let r = call(&[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "cortex_run", "arguments": {"task": "fix the bug", "mode": "eco"}}}),
        ]);
        assert_eq!(r.len(), 3, "the notification gets no reply");
        assert_eq!(r[0]["result"]["protocolVersion"], "2025-03-26");
        assert!(r[1]["result"]["tools"].as_array().unwrap().len() >= 14);
        assert_eq!(r[2]["result"]["content"][0]["text"], "ran run | --mode | eco | fix the bug in None");
    }

    #[test]
    fn calls_are_checked_before_anything_runs() {
        let r = call(&[
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "cortex_run", "arguments": {}}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "cortex_run", "arguments": {"task": "--dry-run"}}}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "cortex_status", "arguments": {"cwd": "/definitely/not/here"}}}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "cortex_nope"}}),
        ]);
        assert!(r.iter().all(|x| x["result"]["isError"] == true), "{r:?}");
    }

    #[test]
    fn the_phone_can_turn_power_off_but_never_on() {
        assert_eq!(plan("cortex_power", &json!({"off": true})).unwrap().0, ["power", "off"]);
        assert_eq!(plan("cortex_power", &json!({"on": true})).unwrap().0, ["power"]);
        assert!(!tools().iter().any(|t| t["inputSchema"]["properties"]["on"].is_object()));
        assert_eq!(plan("cortex_queue", &json!({"task": "x", "playbook": "swarm", "workers": 9})).unwrap().0, ["pilot", "swarm", "6", "x"]);
        assert_eq!(plan("cortex_queue", &json!({"task": "x"})).unwrap().0, ["pilot", "run", "x"]);
        assert_eq!(plan("cortex_queue", &json!({"task": "x", "playbook": "bugfix"})).unwrap().0, ["pilot", "bugfix", "x"]);
        assert_eq!(plan("cortex_approve", &json!({"files": ["a.rs", "b.rs"]})).unwrap().0, ["approve", "a.rs", "b.rs"]);
    }
}
