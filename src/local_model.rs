use crate::source::SourceResult;
use serde_json::{Value, json};
use std::io::Write;
use std::process::Stdio;

pub fn configured_model() -> Option<String> {
    std::env::var("CORTEXOS_OLLAMA_MODEL")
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
    verify_installed(model)
}

/// A usable model name: letters, digits and `:_.-`, and not a cloud model.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.bytes().all(|ch| ch.is_ascii_alphanumeric() || b":_.-/".contains(&ch))
        && !name.to_ascii_lowercase().ends_with("cloud")
}

/// Checks that Ollama has the model installed on this machine (not a remote alias).
pub fn verify_installed(model: &str) -> SourceResult<()> {
    if !valid_name(model) {
        return Err("Not a local model name".into());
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

pub fn generate(
    model: &str,
    system: &str,
    prompt: &str,
    format: Value,
    think: Option<bool>,
) -> SourceResult<Value> {
    let mut payload = json!({
        "model": model,
        "system": system,
        "prompt": prompt,
        "format": format,
        "stream": false,
        "options": {"temperature": 0, "num_predict": 512}
    });
    if let Some(think) = think {
        payload["think"] = json!(think);
    }
    let reply = request("generate", &payload)?;
    if reply["done"] != true || reply["done_reason"] == "length" {
        return Err("Ollama did not finish the structured response".into());
    }
    let output = reply["response"]
        .as_str()
        .ok_or("Missing Ollama response")?;
    Ok(serde_json::from_str(output)?)
}

/// Embeddings for a batch of texts from a local embedding model. The model is unloaded 30
/// seconds after the last call so it never holds the graphics card's memory for long.
pub fn embed(model: &str, texts: &[String]) -> SourceResult<Vec<Vec<f32>>> {
    let reply = request("embed", &json!({"model": model, "input": texts, "truncate": true, "keep_alive": "30s"}))?;
    let vectors: Vec<Vec<f32>> = serde_json::from_value(reply["embeddings"].clone())?;
    if vectors.len() != texts.len() {
        return Err("Ollama returned the wrong number of embeddings".into());
    }
    Ok(vectors)
}

fn request(path: &str, payload: &Value) -> SourceResult<Value> {
    let url = format!("http://127.0.0.1:11434/api/{path}");
    let mut process = crate::compute::quiet("curl")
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
            "16777216",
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
