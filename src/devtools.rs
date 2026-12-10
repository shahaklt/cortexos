//! Developer tools for coding agents: a size-capped repo outline, symbol search, test and lint runs
//! that return only failures, a git overview, and past failures and fixes for a file or error.
//!
//! Paths stay inside the project root: the walk skips symlinks, and paths the caller gives are
//! checked before use. Commands run from an argument vector with no shell, under a timeout, and
//! their output is capped.

use crate::{
    Record,
    agent_memory::{Event, EventFilter},
    fixes,
};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAX_FILE_BYTES: u64 = 512 * 1024;
const MAX_FILES: usize = 20_000;
const MAX_OUTPUT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_FAILURE_LINES: usize = 40;
const SKIP_DIRS: [&str; 7] = ["target", "node_modules", "vendor", "dist", "build", "__pycache__", ".venv"];
const CODE_EXTENSIONS: [&str; 8] = ["rs", "py", "js", "jsx", "ts", "tsx", "mjs", "go"];

/// MCP tool schemas, in the same shape as `mcp::tools`.
pub fn tools() -> Vec<Value> {
    let root = json!({"type": "string", "minLength": 1, "maxLength": 1000, "description": "Project folder. Every path is kept inside it."});
    let limit = |max: u64, default: u64| json!({"type": "integer", "minimum": 1, "maximum": max, "default": default});
    vec![
        tool(
            "repo_map",
            "Compact outline of a project: top-level functions, types and modules per source file, size-capped.",
            json!({"root": root, "max_bytes": {"type": "integer", "minimum": 500, "maximum": 20000, "default": 6000}}),
            &["root"],
            true,
        ),
        tool(
            "symbol_search",
            "Find where a symbol is defined and where it is referenced in a project.",
            json!({"root": root,
                   "symbol": {"type": "string", "minLength": 1, "maxLength": 100, "pattern": "^[A-Za-z_][A-Za-z0-9_]*$"},
                   "limit": limit(200, 50)}),
            &["root", "symbol"],
            true,
        ),
        tool(
            "run_checks",
            "Run a project's tests or lint (cargo, npm, pytest or go, detected from root). Returns the exit status, a summary and only the failing lines. Runs project code, so user_authorized must be true.",
            json!({"root": root,
                   "runner": {"enum": ["cargo", "npm", "pytest", "go"]},
                   "mode": {"enum": ["test", "lint"], "default": "test"},
                   "timeout_secs": {"type": "integer", "minimum": 1, "maximum": 900, "default": 300},
                   "user_authorized": {"const": true}}),
            &["root", "user_authorized"],
            false,
        ),
        tool(
            "git_overview",
            "Git branch, dirty files, diff stat and the last ten commits of a project.",
            json!({"root": root}),
            &["root"],
            true,
        ),
        tool(
            "related_history",
            "Past failures, lessons and fixes from the cortexOS record that mention a file or error, plus how a failing command was fixed before.",
            json!({"root": root,
                   "file": {"type": "string", "minLength": 1, "maxLength": 300},
                   "error": {"type": "string", "minLength": 1, "maxLength": 500},
                   "command": {"type": "string", "minLength": 1, "maxLength": 500},
                   "limit": limit(20, 5)}),
            &["root"],
            true,
        ),
    ]
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str], read_only: bool) -> Value {
    json!({
        "name": name, "description": description,
        "inputSchema": {"type": "object", "properties": properties, "required": required},
        "annotations": {"readOnlyHint": read_only, "destructiveHint": false, "openWorldHint": false}
    })
}

/// Runs one devtools tool. `None` when `name` is not a devtools tool.
pub fn call(record: &Record, name: &str, args: &Value) -> Option<Result<Value, String>> {
    Some(match name {
        "repo_map" => repo_map_tool(args),
        "symbol_search" => symbol_search_tool(args),
        "run_checks" if args["user_authorized"] != json!(true) => {
            Err("run_checks runs project code: ask the user, then pass user_authorized: true".into())
        }
        "run_checks" => run_checks_tool(args),
        "git_overview" => git_overview_tool(args),
        "related_history" => related_history_tool(record, args),
        _ => return None,
    })
}

/// Command line entry: `devtools <repo-map|symbol-search|run-checks|git-overview|related-history> <root> [args]`.
/// Flags `--name value` become arguments; a second positional is the symbol (symbol-search) or mode (run-checks).
pub fn cli(record: &Record, args: &[String]) -> Result<String, String> {
    const USAGE: &str = "usage: devtools <repo-map|symbol-search|run-checks|git-overview|related-history> <root> [symbol|mode] [--flag value]";
    let (name, rest) = args.split_first().ok_or(USAGE)?;
    let mut input = serde_json::Map::new();
    let mut positional = Vec::new();
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        match word.strip_prefix("--") {
            Some(flag) => {
                let value = words.next().ok_or(format!("--{flag} needs a value"))?;
                input.insert(flag.replace('-', "_"), value.parse::<u64>().map(Value::from).unwrap_or_else(|_| Value::from(value.as_str())));
            }
            None => positional.push(word.as_str()),
        }
    }
    let root = positional.first().ok_or(USAGE)?;
    input.insert("root".into(), json!(root));
    let tool = name.replace('-', "_");
    match tool.as_str() {
        "symbol_search" => {
            input.insert("symbol".into(), json!(positional.get(1).ok_or(USAGE)?));
        }
        "run_checks" => {
            // Typing the command is the user's own authorization.
            input.insert("user_authorized".into(), json!(true));
            if let Some(mode) = positional.get(1) {
                input.insert("mode".into(), json!(mode));
            }
        }
        _ => {}
    }
    let value = call(record, &tool, &Value::Object(input)).ok_or(USAGE)??;
    Ok(match (tool.as_str(), value.get("outline").and_then(Value::as_str)) {
        ("repo_map", Some(outline)) => outline.to_owned(),
        _ => serde_json::to_string_pretty(&value).map_err(|err| err.to_string())?,
    })
}

// ---- arguments and paths ----

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args[key].as_str().map(str::trim).filter(|text| !text.is_empty())
}

fn uint_arg(args: &Value, key: &str, default: u64, min: u64, max: u64) -> Result<u64, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value.as_u64().filter(|n| (min..=max).contains(n)).ok_or(format!("{key} must be an integer from {min} to {max}")),
    }
}

fn project_root(args: &Value) -> Result<PathBuf, String> {
    let raw = str_arg(args, "root").ok_or("Expected root, the project folder")?;
    let root = fs::canonicalize(raw).map_err(|err| format!("Cannot open project root {raw}: {err}"))?;
    if !root.is_dir() {
        return Err(format!("Project root is not a folder: {raw}"));
    }
    Ok(root)
}

/// A caller's path as a relative path inside `root`, or an error when it points outside.
fn relative_inside(root: &Path, given: &str) -> Result<String, String> {
    let path = Path::new(given);
    let rel = if path.is_absolute() {
        let full = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        full.strip_prefix(root).map(Path::to_path_buf).map_err(|_| format!("{given} is outside the project root"))?
    } else {
        if path.components().any(|part| matches!(part, Component::ParentDir | Component::Prefix(_) | Component::RootDir)) {
            return Err(format!("{given} must stay inside the project root"));
        }
        path.to_path_buf()
    };
    Ok(rel.components().filter_map(|part| part.as_os_str().to_str()).collect::<Vec<_>>().join("/"))
}

/// Source files under `root`, sorted, skipping hidden folders, build output and symlinks.
fn code_files(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(read) = fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = read.filter_map(Result::ok).collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            if out.len() >= MAX_FILES {
                return;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_symlink() {
                continue;
            } else if kind.is_dir() {
                if !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_str()) {
                    walk(&path, out);
                }
            } else if kind.is_file() && path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| CODE_EXTENSIONS.contains(&ext)) {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    walk(root, &mut files);
    files
}

fn rel_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

fn read_source(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if meta.len() > MAX_FILE_BYTES {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn clip(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        format!("{}…", text.chars().take(max_chars).collect::<String>())
    }
}

/// Declarations across languages. Groups: 1 indent, 2 keyword, 3 name.
fn decl_regex(name: Option<&str>) -> Regex {
    let name = name.unwrap_or(r"[A-Za-z_]\w*");
    Regex::new(&format!(
        r"^(\s*)(?:pub(?:\([^)]*\))?\s+)?(?:export\s+(?:default\s+)?)?(?:async\s+)?(fn|struct|enum|trait|type|mod|const|static|def|class|interface|func|function)\s+(?:\([^)]*\)\s*)?({name})\b"
    ))
    .expect("valid declaration pattern")
}

// ---- repo_map ----

fn repo_map_tool(args: &Value) -> Result<Value, String> {
    let root = project_root(args)?;
    let max_bytes = uint_arg(args, "max_bytes", 6000, 500, 20_000)? as usize;
    Ok(repo_map(&root, max_bytes))
}

fn repo_map(root: &Path, max_bytes: usize) -> Value {
    let decl = decl_regex(None);
    let mut outline = String::new();
    let mut truncated = false;
    for file in code_files(root) {
        let Some(text) = read_source(&file) else { continue };
        let items: Vec<String> = text
            .lines()
            .filter_map(|line| decl.captures(line))
            .filter(|caps| caps[1].is_empty())
            .map(|caps| format!("{} {}", &caps[2], &caps[3]))
            .collect();
        if items.is_empty() {
            continue;
        }
        let line = format!("{}: {}\n", rel_path(root, &file), items.join(", "));
        if outline.len() + line.len() > max_bytes {
            truncated = true;
            break;
        }
        outline.push_str(&line);
    }
    json!({"outline": outline, "truncated": truncated})
}

// ---- symbol_search ----

fn symbol_search_tool(args: &Value) -> Result<Value, String> {
    let root = project_root(args)?;
    let symbol = str_arg(args, "symbol").ok_or("Expected symbol")?;
    let limit = uint_arg(args, "limit", 50, 1, 200)? as usize;
    symbol_search(&root, symbol, limit)
}

fn symbol_search(root: &Path, symbol: &str, limit: usize) -> Result<Value, String> {
    let valid = Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*$").expect("valid identifier pattern");
    if !valid.is_match(symbol) {
        return Err(format!("{symbol} is not a plain identifier"));
    }
    let definition = decl_regex(Some(&regex::escape(symbol)));
    let word = Regex::new(&format!(r"\b{}\b", regex::escape(symbol))).expect("escaped word pattern");
    let mut definitions = Vec::new();
    let mut references = Vec::new();
    let mut truncated = false;
    for file in code_files(root) {
        let Some(text) = read_source(&file) else { continue };
        for (index, line) in text.lines().enumerate() {
            let is_definition = definition.is_match(line);
            if !is_definition && !word.is_match(line) {
                continue;
            }
            let hit = json!({"path": rel_path(root, &file), "line": index + 1, "text": clip(line.trim(), 160)});
            let bucket = if is_definition { &mut definitions } else { &mut references };
            if bucket.len() < limit {
                bucket.push(hit);
            } else {
                truncated = true;
            }
        }
    }
    Ok(json!({"symbol": symbol, "definitions": definitions, "references": references, "truncated": truncated}))
}

// ---- run_checks ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Runner {
    Cargo,
    Npm,
    Pytest,
    Go,
}

impl Runner {
    fn name(self) -> &'static str {
        match self {
            Runner::Cargo => "cargo",
            Runner::Npm => "npm",
            Runner::Pytest => "pytest",
            Runner::Go => "go",
        }
    }

    fn named(name: &str) -> Result<Runner, String> {
        [Runner::Cargo, Runner::Npm, Runner::Pytest, Runner::Go]
            .into_iter()
            .find(|runner| runner.name() == name)
            .ok_or_else(|| format!("Unknown runner {name}; use cargo, npm, pytest or go"))
    }
}

/// Runners whose manifest sits directly in `root`, in priority order.
fn detect(root: &Path) -> Vec<Runner> {
    let has = |names: &[&str]| names.iter().any(|name| root.join(name).is_file());
    let mut found = Vec::new();
    if has(&["Cargo.toml"]) {
        found.push(Runner::Cargo);
    }
    if has(&["package.json"]) {
        found.push(Runner::Npm);
    }
    if has(&["pyproject.toml", "setup.py", "setup.cfg", "pytest.ini", "tox.ini"]) {
        found.push(Runner::Pytest);
    }
    if has(&["go.mod"]) {
        found.push(Runner::Go);
    }
    found
}

fn npm_has_script(root: &Path, script: &str) -> bool {
    fs::read_to_string(root.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .is_some_and(|manifest| manifest["scripts"][script].is_string())
}

/// The argument vector for a runner's test or lint step. No shell is involved.
fn command_for(root: &Path, runner: Runner, lint: bool) -> Result<Vec<String>, String> {
    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    let argv: Vec<&str> = match (runner, lint) {
        (Runner::Cargo, false) => vec!["cargo", "test"],
        (Runner::Cargo, true) => vec!["cargo", "clippy", "--all-targets"],
        (Runner::Npm, false) if npm_has_script(root, "test") => vec![npm, "test"],
        (Runner::Npm, true) if npm_has_script(root, "lint") => vec![npm, "run", "lint"],
        (Runner::Npm, _) => return Err(format!("package.json has no \"{}\" script", if lint { "lint" } else { "test" })),
        (Runner::Pytest, false) => vec!["python3", "-m", "pytest", "-q"],
        (Runner::Pytest, true) => return Err("pytest has no lint mode here; use mode test".into()),
        (Runner::Go, false) => vec!["go", "test", "./..."],
        (Runner::Go, true) => vec!["go", "vet", "./..."],
    };
    Ok(argv.into_iter().map(str::to_owned).collect())
}

struct Run {
    exit_code: Option<i32>,
    timed_out: bool,
    output: String,
}

/// Reads a pipe to the end in the background, capped; the result arrives over a channel so a
/// grandchild holding the pipe open cannot block the caller.
fn read_stream(mut pipe: impl Read + Send + 'static) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = (&mut pipe).take(MAX_OUTPUT_BYTES).read_to_end(&mut buffer);
        let _ = io::copy(&mut pipe, &mut io::sink());
        let _ = sender.send(String::from_utf8_lossy(&buffer).into_owned());
    });
    receiver
}

fn run_with_timeout(root: &Path, argv: &[String], timeout: Duration) -> Result<Run, String> {
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("Cannot start {}: {err}", argv[0]))?;
    let stdout = read_stream(child.stdout.take().ok_or("no stdout pipe")?);
    let stderr = read_stream(child.stderr.take().ok_or("no stderr pipe")?);
    let started = Instant::now();
    let (exit_code, timed_out) = loop {
        if let Some(status) = child.try_wait().map_err(|err| err.to_string())? {
            break (status.code(), false);
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            break (None, true);
        }
        thread::sleep(Duration::from_millis(20));
    };
    let wait = Duration::from_secs(2);
    let output = format!(
        "{}{}",
        stdout.recv_timeout(wait).unwrap_or_default(),
        stderr.recv_timeout(wait).unwrap_or_default()
    );
    Ok(Run { exit_code, timed_out, output })
}

/// Lines that look like failures, capped; and whether the cap cut any.
fn failure_lines(output: &str) -> (Vec<String>, bool) {
    let mark = Regex::new(r"(?i:fail|error|panick|assert|traceback|exception)|^\s*E\s{2,}").expect("valid failure pattern");
    let lines: Vec<String> = output.lines().filter(|line| mark.is_match(line)).map(|line| clip(line.trim_end(), 240)).collect();
    let truncated = lines.len() > MAX_FAILURE_LINES;
    (lines.into_iter().take(MAX_FAILURE_LINES).collect(), truncated)
}

/// The last line that reads like a result ("test result: ok. 4 passed"), else the last line.
fn summary_line(output: &str) -> String {
    let result = Regex::new(r"(?i)test result|passed|failed|\bok\b|errors?\b|problems?").expect("valid summary pattern");
    let lines: Vec<&str> = output.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let chosen = lines.iter().rev().find(|line| result.is_match(line)).or(lines.last()).copied().unwrap_or("no output");
    clip(chosen, 240)
}

fn run_checks_tool(args: &Value) -> Result<Value, String> {
    let root = project_root(args)?;
    let runner = match str_arg(args, "runner") {
        Some(name) => Runner::named(name)?,
        None => *detect(&root).first().ok_or("No cargo, npm, pytest or go project in root (Cargo.toml, package.json, pyproject.toml, go.mod)")?,
    };
    let lint = match str_arg(args, "mode").unwrap_or("test") {
        "test" => false,
        "lint" => true,
        _ => return Err("mode must be test or lint".into()),
    };
    let argv = command_for(&root, runner, lint)?;
    let timeout = Duration::from_secs(uint_arg(args, "timeout_secs", 300, 1, 900)?);
    let started = Instant::now();
    let run = run_with_timeout(&root, &argv, timeout)?;
    let ok = !run.timed_out && run.exit_code == Some(0);
    let (failures, truncated) = if ok { (Vec::new(), false) } else { failure_lines(&run.output) };
    Ok(json!({
        "runner": runner.name(),
        "command": argv.join(" "),
        "ok": ok,
        "exit_code": run.exit_code,
        "timed_out": run.timed_out,
        "duration_ms": started.elapsed().as_millis() as u64,
        "summary": summary_line(&run.output),
        "failures": failures,
        "failures_truncated": truncated,
    }))
}

// ---- git_overview ----

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("Cannot run git: {err}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn git_overview_tool(args: &Value) -> Result<Value, String> {
    let root = project_root(args)?;
    let branch = git(&root, &["symbolic-ref", "--short", "-q", "HEAD"]).map(|text| text.trim().to_owned()).unwrap_or_default();
    let status = git(&root, &["status", "--porcelain"])?;
    let dirty: Vec<String> = status.lines().map(|line| clip(line, 200)).collect();
    let stat = git(&root, &["diff", "--stat"])?;
    let stat_lines: Vec<&str> = stat.lines().collect();
    let (diff_summary, files) = match stat_lines.split_last() {
        Some((last, files)) => (last.trim().to_owned(), files.iter().take(10).map(|line| clip(line.trim(), 200)).collect::<Vec<_>>()),
        None => (String::new(), Vec::new()),
    };
    let commits: Vec<String> = git(&root, &["log", "-n", "10", "--pretty=format:%h %s"])
        .unwrap_or_default()
        .lines()
        .map(|line| clip(line, 160))
        .collect();
    Ok(json!({
        "branch": if branch.is_empty() { "(detached)".to_owned() } else { branch },
        "dirty_count": dirty.len(),
        "dirty": dirty.into_iter().take(50).collect::<Vec<_>>(),
        "diff_stat": files,
        "diff_summary": diff_summary,
        "recent_commits": commits,
    }))
}

// ---- related_history ----

fn related_history_tool(record: &Record, args: &Value) -> Result<Value, String> {
    let root = project_root(args)?;
    let limit = uint_arg(args, "limit", 5, 1, 20)? as usize;
    let file = str_arg(args, "file").map(|file| relative_inside(&root, file)).transpose()?;
    let error = str_arg(args, "error");
    let command = str_arg(args, "command");
    if file.is_none() && error.is_none() && command.is_none() {
        return Err("Give file, error or command".into());
    }
    let needles: Vec<String> = file.iter().map(String::as_str).chain(error).map(str::to_lowercase).collect();
    let root_text = root.to_string_lossy().into_owned();

    let past_fix = match command {
        Some(command) => record.past_fix(command, Some(&root_text), unix_now()).map_err(|err| err.to_string())?,
        None => None,
    };
    let hint = past_fix.as_ref().map(fixes::hint_line);

    let mut events = Vec::new();
    if !needles.is_empty() {
        let filter = EventFilter { since: 0, limit: 500, ..Default::default() };
        for event in record.agent_events(&filter, true).map_err(|err| err.to_string())? {
            let text = event["text"].as_str().unwrap_or_default().to_lowercase();
            if needles.iter().any(|needle| text.contains(needle.as_str())) && events.len() < limit {
                let mut event = event;
                event["text"] = json!(clip(event["text"].as_str().unwrap_or_default(), 300));
                events.push(event);
            }
        }
    }
    Ok(json!({"past_fix": past_fix, "hint": hint, "events": events}))
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let full = dir.path().join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, text).unwrap();
        }
        dir
    }

    fn record() -> (tempfile::TempDir, Record) {
        let dir = tempfile::tempdir().unwrap();
        let record = Record::open(&dir.path().join("record.db")).unwrap();
        (dir, record)
    }

    #[test]
    fn repo_map_lists_top_level_items_and_respects_skips_and_cap() {
        let dir = fixture(&[
            ("src/lib.rs", "pub struct Store;\nfn helper() {}\nimpl Store {\n    pub fn open() {}\n}\n"),
            ("target/gen.rs", "fn generated() {}\n"),
            (".hidden/x.rs", "fn hidden() {}\n"),
            ("README.md", "fn not_code() {}\n"),
        ]);
        let map = repo_map(dir.path(), 6000);
        let outline = map["outline"].as_str().unwrap();
        assert_eq!(outline, "src/lib.rs: struct Store, fn helper\n");
        assert_eq!(map["truncated"], false);
        assert_eq!(repo_map(dir.path(), 10)["truncated"], true);
    }

    #[test]
    fn symbol_search_finds_definitions_and_references_and_rejects_non_identifiers() {
        let dir = fixture(&[("a.rs", "pub fn parse(x: u8) {}\nfn main() { parse(1); }\n"), ("b.py", "def parse(v):\n    return v\n")]);
        let found = symbol_search(dir.path(), "parse", 50).unwrap();
        let defs: Vec<&str> = found["definitions"].as_array().unwrap().iter().map(|h| h["path"].as_str().unwrap()).collect();
        assert_eq!(defs, ["a.rs", "b.py"]);
        assert_eq!(found["references"].as_array().unwrap().len(), 1);
        assert_eq!(found["references"][0]["line"], 2);
        assert!(symbol_search(dir.path(), "x.y", 50).is_err());
        assert!(symbol_search(dir.path(), "a b", 50).is_err());
    }

    #[test]
    fn paths_stay_inside_root() {
        let root = Path::new("/project");
        assert_eq!(relative_inside(root, "src/./lib.rs").unwrap(), "src/lib.rs");
        assert!(relative_inside(root, "../secret").is_err());
        assert!(relative_inside(root, "src/../../secret").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn walk_does_not_follow_symlinks_out_of_root() {
        let outside = fixture(&[("evil.rs", "pub fn leaked() {}\n")]);
        let dir = fixture(&[("ok.rs", "pub fn inside() {}\n")]);
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
        let map = repo_map(dir.path(), 6000);
        assert_eq!(map["outline"], "ok.rs: fn inside\n");
    }

    #[test]
    fn run_checks_needs_user_authorization_over_mcp() {
        let (_db, record) = record();
        let dir = fixture(&[("Cargo.toml", "[package]\n")]);
        let refused = call(&record, "run_checks", &json!({"root": dir.path()})).unwrap();
        assert!(refused.unwrap_err().contains("user_authorized"));
        assert!(call(&record, "repo_map", &json!({"root": dir.path()})).is_some());
        assert!(call(&record, "not_a_tool", &json!({})).is_none());
    }

    #[test]
    fn detects_runners_and_refuses_missing_scripts() {
        let dir = fixture(&[("Cargo.toml", ""), ("go.mod", "module x\n"), ("package.json", "{\"scripts\":{\"test\":\"x\"}}")]);
        assert_eq!(detect(dir.path()), [Runner::Cargo, Runner::Npm, Runner::Go]);
        assert_eq!(command_for(dir.path(), Runner::Cargo, false).unwrap(), ["cargo", "test"]);
        assert!(command_for(dir.path(), Runner::Npm, true).is_err());
        assert!(command_for(dir.path(), Runner::Pytest, true).is_err());
    }

    #[test]
    fn failure_filter_keeps_failing_lines_and_summary() {
        let output = "test a ... ok\ntest b ... FAILED\n\nthread 'b' panicked at src/x.rs:3\ntest result: FAILED. 1 passed; 1 failed\n";
        let (lines, truncated) = failure_lines(output);
        assert!(!truncated);
        assert_eq!(lines, ["test b ... FAILED", "thread 'b' panicked at src/x.rs:3", "test result: FAILED. 1 passed; 1 failed"]);
        assert_eq!(summary_line(output), "test result: FAILED. 1 passed; 1 failed");
    }

    #[cfg(unix)]
    #[test]
    fn process_runner_reports_exit_code_and_enforces_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let exit = run_with_timeout(dir.path(), &["sh".into(), "-c".into(), "echo boom >&2; exit 3".into()], Duration::from_secs(10)).unwrap();
        assert_eq!(exit.exit_code, Some(3));
        assert!(exit.output.contains("boom"));
        let started = Instant::now();
        let slow = run_with_timeout(dir.path(), &["sh".into(), "-c".into(), "sleep 10".into()], Duration::from_millis(300)).unwrap();
        assert!(slow.timed_out);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn git_overview_reports_branch_dirty_files_and_commits() {
        let dir = fixture(&[("a.txt", "one\n")]);
        let git_in = |args: &[&str]| {
            let status = Command::new("git").arg("-C").arg(dir.path()).args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).status().unwrap();
            assert!(status.success(), "git {args:?}");
        };
        git_in(&["init", "-q"]);
        git_in(&["add", "."]);
        git_in(&["commit", "-q", "-m", "first commit"]);
        fs::write(dir.path().join("a.txt"), "two\n").unwrap();
        let overview = git_overview_tool(&json!({"root": dir.path()})).unwrap();
        assert_eq!(overview["dirty_count"], 1);
        assert_eq!(overview["dirty"][0], " M a.txt");
        assert!(overview["recent_commits"][0].as_str().unwrap().ends_with("first commit"));
        assert!(git_overview_tool(&json!({"root": fixture(&[]).path()})).is_err());
    }

    #[test]
    fn related_history_finds_events_for_file_and_error() {
        let (_db, record) = record();
        let event = Event {
            kind: "failure",
            summary: "type mismatch in fixes",
            outcome: Some("failure"),
            files: vec!["src/fixes.rs"],
            commands: vec![],
            next_steps: Some("E0308 mismatched types: use Option"),
            project_path: None,
        };
        record.log_agent_event("test", &event, unix_now()).unwrap();
        let dir = fixture(&[("src/fixes.rs", "")]);
        let by_file = call(&record, "related_history", &json!({"root": dir.path(), "file": "src/fixes.rs"})).unwrap().unwrap();
        assert_eq!(by_file["events"].as_array().unwrap().len(), 1);
        assert_eq!(by_file["events"][0]["kind"], "failure");
        let by_error = call(&record, "related_history", &json!({"root": dir.path(), "error": "E0308 mismatched types"})).unwrap().unwrap();
        assert_eq!(by_error["events"].as_array().unwrap().len(), 1);
        let other = call(&record, "related_history", &json!({"root": dir.path(), "file": "src/other.rs"})).unwrap().unwrap();
        assert!(other["events"].as_array().unwrap().is_empty());
        assert!(call(&record, "related_history", &json!({"root": dir.path(), "file": "../x"})).unwrap().is_err());
    }
}
