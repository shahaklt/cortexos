use crate::source::SourceResult;
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

pub fn configured_model() -> Option<String> {
    std::env::var("CORPUSBRAIN_OLLAMA_MODEL")
        .ok()
        .filter(|name| {
            !name.is_empty()
                && name.len() <= 128
                && name
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || b":_.-".contains(&ch))
                && !name.to_ascii_lowercase().ends_with("cloud")
        })
}

pub fn verify_local(model: &str) -> SourceResult<()> {
    if configured_model().as_deref() != Some(model) {
        return Err("This run requires its original local Ollama model to be enabled".into());
    }
    let info = request("show", &json!({"model": model}))?;
    if !info["remote_host"].as_str().unwrap_or_default().is_empty()
        || !info["remote_model"].as_str().unwrap_or_default().is_empty()
        || info["model_info"]
            .as_object()
            .is_none_or(|details| details.is_empty())
    {
        return Err("Ollama could not verify the model as installed locally".into());
    }
    Ok(())
}

pub fn generate(model: &str, system: &str, prompt: &str, format: Value) -> SourceResult<Value> {
    let reply = request(
        "generate",
        &json!({
            "model": model,
            "system": system,
            "prompt": prompt,
            "format": format,
            "stream": false,
            "options": {"temperature": 0, "num_predict": 512}
        }),
    )?;
    if reply["done"] != true || reply["done_reason"] == "length" {
        return Err("Ollama did not finish the structured response".into());
    }
    let output = reply["response"]
        .as_str()
        .ok_or("Missing Ollama response")?;
    Ok(serde_json::from_str(output)?)
}

fn request(path: &str, payload: &Value) -> SourceResult<Value> {
    let url = format!("http://127.0.0.1:11434/api/{path}");
    let mut process = Command::new("curl")
        .args([
            "-q",
            "--silent",
            "--fail",
            "--noproxy",
            "*",
            "--proto",
            "=http",
            "--connect-timeout",
            "2",
            "--max-time",
            "120",
            "--max-filesize",
            "2097152",
            "--header",
            "Content-Type: application/json",
            "--data-binary",
            "@-",
        ])
        .arg(url)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let bytes = serde_json::to_vec(payload)?;
    let written = process.stdin.take().expect("piped stdin").write_all(&bytes);
    let result = process.wait_with_output()?;
    written?;
    if !result.status.success() {
        return Err("Local Ollama request failed".into());
    }
    Ok(serde_json::from_slice(&result.stdout)?)
}
