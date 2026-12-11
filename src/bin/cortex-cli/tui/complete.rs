//! Autocomplete for the prompt: `/commands` and their arguments, `@files`.

use std::path::Path;

/// name, argument hint, description. A command with an argument hint waits for the argument.
pub const COMMANDS: &[(&str, &str, &str)] = &[
    ("help", "", "Commands and keyboard shortcuts"),
    ("clear", "", "Clear the screen and start a fresh conversation"),
    ("model", "[id [reasoning]|auto]", "Pin one model for everything, or let cortex choose (auto)"),
    ("models", "[detect]", "List your models; detect finds newly installed ones"),
    ("mode", "[eco|balanced|max]", "How hard to save usage: eco, balanced or max"),
    ("route", "<prompt>", "Score a prompt and show which models would take it"),
    ("me", "[set <key> <value>|forget <key>|on|off]", "What cortexOS knows about you, and what it sends to agents"),
    ("terse", "[off|lite|full]", "Reply style for agents: full (default), lite or off"),
    ("savings", "", "Measured usage next to estimated token savings"),
    ("setup", "", "Ask the first-run questions again"),
    ("usage", "[days]", "What agents used and what routing saved (also /cost, /stats)"),
    ("budget", "<dollars|off>", "Daily cap in API-equivalent dollars"),
    ("dash", "[auto|on|off]", "Live dashboard: usage, models, who fetches what"),
    ("verbose", "", "Show every fetch and each agent's full output (Ctrl+O)"),
    ("resume", "[number]", "Past runs; put one back in the prompt"),
    ("memory", "[topic]", "What the shared cortexOS memory holds for a topic"),
    ("handoff", "", "The last handoff left for this project"),
    ("skills", "[words]", "Your synced skills"),
    ("skill", "<name>", "Attach a synced skill to the next task"),
    ("context", "[on|off]", "Carry the previous exchange into the next task"),
    ("compact", "", "Forget the previous exchange to save tokens"),
    ("diff", "", "git diff --stat for this folder"),
    ("status", "", "Folder, branch, mode, models and today's spend"),
    ("doctor", "", "Check logins, API-key safety and the shared record"),
    ("setup", "", "Guided first run: recording, agents, logins, backup (asks in a terminal)"),
    ("today", "", "One screen: recent work, open promises, last handoff"),
    ("todo", "[add|list|done]", "Todos and reminders, with a notification when due"),
    ("connect", "[list|status|add|remove|sync|send|mcp]", "Opt-in sources: GitHub, calendar, feeds, folders, Slack, Discord"),
    ("theme", "[dark|light|mono]", "Change the colours"),
    ("agents", "", "What each agent is doing, over time; open one"),
    ("backup", "[plan|status|now]", "Encrypted copy of your files to an external drive"),
    ("power", "[on|off]", "Let agents run any command and use the web without asking"),
    ("approval", "[plan|ask|edits|auto]", "How edits are approved (Ctrl+G cycles)"),
    ("approve", "[file...]", "Apply the held changes (all, or just the named files)"),
    ("reject", "", "Discard the held changes"),
    ("held", "[file]", "Show the held changes and their diff"),
    ("permissions", "[acceptEdits|plan]", "Let agents edit files, or keep them read-only"),
    ("plan", "", "Read-only mode: agents may look but not edit"),
    ("review", "", "Review the uncommitted changes"),
    ("copy", "", "Copy the last answer to the clipboard"),
    ("export", "[file]", "Save this conversation as markdown"),
    ("cd", "<folder>", "Work in another folder"),
    ("login", "", "How to log in to the agent CLIs"),
    ("continue", "", "Continue the last cancelled or crashed run"),
    ("forecast", "", "Spend pace and when today's budget runs out"),
    ("night", "[on|off|ideas|report|review|keep N|discard N|skip]", "Overnight: continue unfinished projects with leftover usage"),
    ("update", "[check]", "Update cortex-cli to the newest release"),
    ("harder", "", "Score prompts a little harder from now on"),
    ("easier", "", "Score prompts a little easier from now on"),
    ("exit", "", "Leave cortex-cli (also /quit, Ctrl+D)"),
];

/// Names that run another command.
pub fn resolve(name: &str) -> &str {
    match name {
        "new" | "reset" => "clear",
        "quit" | "q" => "exit",
        "cost" | "stats" => "usage",
        "why" => "route",
        "dashboard" => "dash",
        "upgrade" => "update",
        other => other,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Command,
    Argument,
    File,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub insert: String,
    pub label: String,
    pub desc: String,
    /// The command takes no argument, so choosing it can run it.
    pub complete: bool,
}

#[derive(Clone, Debug)]
pub struct Popup {
    pub kind: Kind,
    /// The characters `start..end` of the prompt are replaced by the chosen entry.
    pub start: usize,
    pub end: usize,
    pub items: Vec<Entry>,
}

pub struct Context<'a> {
    pub models: Vec<String>,
    pub skills: &'a [String],
    pub runs: &'a [(i64, String)],
    pub cwd: &'a Path,
    /// Files in the changes currently held for approval.
    pub held: &'a [String],
}

fn rank(candidates: Vec<Entry>, query: &str) -> Vec<Entry> {
    let query = query.to_lowercase();
    let (mut starts, mut contains): (Vec<Entry>, Vec<Entry>) = (Vec::new(), Vec::new());
    for entry in candidates {
        let label = entry.label.to_lowercase();
        if label.starts_with(&query) {
            starts.push(entry);
        } else if label.contains(&query) {
            contains.push(entry);
        }
    }
    starts.extend(contains);
    starts
}

fn entry(insert: &str, desc: &str) -> Entry {
    Entry { insert: insert.into(), label: insert.into(), desc: desc.into(), complete: true }
}

fn arguments(command: &str, context: &Context) -> Vec<Entry> {
    let list = |values: &[&str]| values.iter().map(|v| entry(v, "")).collect::<Vec<_>>();
    match command {
        "mode" => vec![entry("eco", "start a level lower, escalate on failure"), entry("balanced", "right-size each task"), entry("max", "a level higher for quality")],
        "model" => std::iter::once(entry("auto", "let cortex choose per task")).chain(context.models.iter().map(|m| entry(m, "pin for everything"))).collect(),
        "models" => list(&["detect"]),
        "dash" => vec![entry("auto", "show while agents work"), entry("on", "always show"), entry("off", "hide")],
        "theme" => list(&["dark", "light", "mono"]),
        "backup" => vec![entry("plan", "what would be copied"), entry("status", "last backup"), entry("now", "copy what changed")],
        "power" => vec![entry("on", "agents act without asking (full account reach)"), entry("off", "agents ask as usual")],
        "approval" => vec![entry("plan", "read-only: agents look, never edit"), entry("ask", "changes wait in a branch until you approve the diff"), entry("edits", "agents edit; you see the diff afterwards"), entry("auto", "edits, then commit when tests pass (undo: git revert)")],
        "approve" | "held" => context.held.iter().map(|f| entry(f, "held change")).collect(),
        "permissions" => vec![entry("acceptEdits", "agents edit files"), entry("plan", "read-only")],
        "context" => list(&["on", "off"]),
        "terse" => vec![entry("off", "normal replies, no style instruction"), entry("lite", "concise, full sentences"), entry("full", "terse: no filler, fragments fine")],
        "me" => list(&["view", "set", "forget", "on", "off"]),
        "night" => list(&["on", "off", "ideas", "report", "review", "keep", "discard", "skip", "wake"]),
        "usage" => list(&["7", "30", "branches"]),
        "update" => list(&["check"]),
        "todo" => list(&["add", "list", "done"]),
        "connect" => list(&["list", "status", "add", "remove", "sync", "send", "mcp"]),
        "skill" | "skills" => context.skills.iter().map(|s| entry(s, "skill")).collect(),
        "resume" => context.runs.iter().map(|(id, task)| Entry { insert: id.to_string(), label: id.to_string(), desc: task.clone(), complete: true }).collect(),
        "cd" => files("", context.cwd, true),
        _ => Vec::new(),
    }
}

/// Entries of a folder for a typed path (relative to the working folder), folders first.
fn files(typed: &str, cwd: &Path, only_dirs: bool) -> Vec<Entry> {
    let (dir_part, name_part) = typed.rsplit_once('/').map_or(("", typed), |(d, n)| (d, n));
    let home = || std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    // `dir_part` is what stands before the last slash; "/" alone has an empty one, so root needs its own case.
    let base = if typed.starts_with("~/") && !typed[2..].contains('/') {
        home()
    } else if let Some(rest) = typed.strip_prefix("~/") {
        home().join(rest.rsplit_once('/').map_or("", |(d, _)| d))
    } else if typed.starts_with('/') {
        std::path::PathBuf::from(if dir_part.is_empty() { "/" } else { dir_part })
    } else {
        cwd.join(dir_part)
    };
    let Ok(read) = std::fs::read_dir(&base) else { return Vec::new() };
    let prefix = name_part.to_lowercase();
    let mut found: Vec<(bool, String)> = read
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let hidden = name.starts_with('.') && !prefix.starts_with('.');
            let noise = matches!(name.as_str(), "node_modules" | "target" | "__pycache__");
            let dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            (!hidden && !noise && name.to_lowercase().starts_with(&prefix) && (dir || !only_dirs)).then_some((dir, name))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.to_lowercase().cmp(&b.1.to_lowercase())));
    found
        .into_iter()
        .take(60)
        .map(|(dir, name)| {
            let path = if !typed.contains('/') { name.clone() } else if dir_part.is_empty() { format!("/{name}") } else { format!("{dir_part}/{name}") };
            let shown = if dir { format!("{path}/") } else { path };
            Entry { insert: shown.clone(), label: shown, desc: if dir { "folder".into() } else { String::new() }, complete: false }
        })
        .collect()
}

pub fn compute(chars: &[char], cursor: usize, context: &Context) -> Option<Popup> {
    let before = &chars[..cursor.min(chars.len())];
    let start = before.iter().rposition(|c| c.is_whitespace()).map_or(0, |i| i + 1);
    let token: String = before[start..].iter().collect();
    // @file anywhere
    if let Some(typed) = token.strip_prefix('@') {
        let items = files(typed, context.cwd, false).into_iter().map(|mut e| { e.insert = format!("@{}", e.insert); e }).collect::<Vec<_>>();
        return (!items.is_empty()).then_some(Popup { kind: Kind::File, start, end: cursor, items });
    }
    // /command at the very start
    if start == 0 && token.starts_with('/') {
        let candidates: Vec<Entry> = COMMANDS
            .iter()
            .map(|(name, args, desc)| Entry { insert: format!("/{name}"), label: format!("/{name}"), desc: if args.is_empty() { (*desc).into() } else { format!("{args}  {desc}") }, complete: args.is_empty() })
            .collect();
        let items = rank(candidates, &token);
        return (!items.is_empty()).then_some(Popup { kind: Kind::Command, start: 0, end: cursor, items });
    }
    // an argument of a /command on the first line
    let first_len = chars.iter().take_while(|c| !c.is_whitespace()).count();
    let first: String = chars[..first_len].iter().collect();
    if first.starts_with('/') && start > first_len {
        let command = resolve(first.trim_start_matches('/'));
        if command == "cd" {
            let items = files(&token, context.cwd, true);
            return (!items.is_empty()).then_some(Popup { kind: Kind::File, start, end: cursor, items });
        }
        // Only the first argument is offered, except where several make sense: otherwise a finished
        // "/mode eco " would pop the list up again and Enter would paste a second value.
        let words_before = chars[first_len..start].iter().collect::<String>().split_whitespace().count();
        if words_before >= 1 && command != "approve" {
            return None;
        }
        let items = rank(arguments(command, context), &token);
        return (!items.is_empty()).then_some(Popup { kind: Kind::Argument, start, end: cursor, items });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn popup(text: &str, context: &Context) -> Option<Popup> {
        let chars: Vec<char> = text.chars().collect();
        compute(&chars, chars.len(), context)
    }

    #[test]
    fn commands_complete_by_prefix_then_substring() {
        let dir = tempfile::tempdir().unwrap();
        let context = Context { models: vec![], skills: &[], runs: &[], cwd: dir.path(), held: &[] };
        let all = popup("/", &context).unwrap();
        assert_eq!(all.items.len(), COMMANDS.len());
        let m = popup("/mo", &context).unwrap();
        let labels: Vec<&str> = m.items.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(&labels[..3], &["/model", "/models", "/mode"], "{labels:?}");
        assert!(popup("/zzzz", &context).is_none());
        assert!(popup("hello /mo", &context).is_none(), "commands only at the start");
        assert_eq!(resolve("cost"), "usage");
        assert_eq!(resolve("why"), "route");
    }

    #[test]
    fn arguments_complete_from_models_skills_and_choices() {
        let dir = tempfile::tempdir().unwrap();
        let skills = vec!["pdf-tools".to_owned(), "notes".to_owned()];
        let context = Context { models: vec!["claude-haiku".into(), "codex".into()], skills: &skills, runs: &[(7, "fix the bug".into())], cwd: dir.path(), held: &[] };
        let mode = popup("/mode e", &context).unwrap();
        assert_eq!((mode.kind.clone(), mode.items[0].insert.as_str(), mode.start), (Kind::Argument, "eco", 6));
        assert_eq!(popup("/model c", &context).unwrap().items.len(), 2);
        assert_eq!(popup("/skill pdf", &context).unwrap().items[0].insert, "pdf-tools");
        assert_eq!(popup("/resume ", &context).unwrap().items[0].desc, "fix the bug");
    }

    #[test]
    fn at_mentions_complete_files_and_folders() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src/deep")).unwrap();
        std::fs::write(dir.path().join("src/main.rs"), "").unwrap();
        std::fs::write(dir.path().join("README.md"), "").unwrap();
        std::fs::create_dir_all(dir.path().join("node_modules")).unwrap();
        let context = Context { models: vec![], skills: &[], runs: &[], cwd: dir.path(), held: &[] };
        let top = popup("look at @", &context).unwrap();
        let names: Vec<&str> = top.items.iter().map(|e| e.insert.as_str()).collect();
        assert_eq!(names, vec!["@src/", "@README.md"], "folders first, no node_modules");
        assert_eq!(top.start, 8);
        let inner = popup("see @src/m", &context).unwrap();
        assert_eq!(inner.items[0].insert, "@src/main.rs");
        assert!(popup("see @nothing", &context).is_none());
    }

    #[test]
    fn a_finished_argument_does_not_reopen_the_list_and_root_paths_list_root() {
        let dir = tempfile::tempdir().unwrap();
        let held = vec!["a.rs".to_owned(), "b.rs".to_owned()];
        let context = Context { models: vec![], skills: &[], runs: &[], cwd: dir.path(), held: &held };
        assert!(popup("/mode eco ", &context).is_none(), "one value is enough");
        assert!(popup("/approval ", &context).is_some());
        assert_eq!(popup("/approve ", &context).unwrap().items.len(), 2);
        assert_eq!(popup("/approve a.rs ", &context).unwrap().items.len(), 2, "approve takes several files");
        let root = popup("@/", &context).unwrap();
        assert!(root.items.iter().any(|e| e.insert == "@/usr/" || e.insert == "@/tmp/" || e.insert == "@/etc/"), "{:?}", root.items.iter().map(|e| &e.insert).collect::<Vec<_>>());
        assert_eq!(popup("@/usr/b", &context).unwrap().items[0].insert, "@/usr/bin/");
    }
}
