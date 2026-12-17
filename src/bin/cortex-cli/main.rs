//! cortex-cli: a coding-agent TUI that combines your models. One orchestrator plans, each subtask
//! goes to the cheapest model that can do it, and every agent shares one memory: the cortexOS
//! record. It runs on your subscriptions (the agent CLIs' own logins), never API keys.

mod agents_cmd;
mod backup_cmd;
#[cfg(unix)]
mod sky_cmd;
mod tui;

use cortexos::Record;
use cortexos::cortex::difficulty::{Signals, assess};
use cortexos::cortex::models::Config;
use cortexos::cortex::orchestrate::{self, Event};
use std::error::Error;
use std::path::PathBuf;
use std::sync::mpsc::channel;

const USAGE: &str = "cortex-cli: combine your models, one shared memory, spend as little usage as possible

  cortex-cli                      open the TUI
  cortex-cli run <task> [--mode eco|balanced|max] [--model ID [--reasoning EFFORT]] [--json]
                                  run one task and print the result (agents and usage on stderr)
  cortex-cli route <prompt>       how a prompt would be scored and which models would take it
  cortex-cli models               your models, their levels and rates
  cortex-cli models on|off <id>   enable or disable one
  cortex-cli models add <id> <claude|codex|gemini|agy|opencode|ollama> [model]
                                  add a model by provider; opencode takes provider/model, ollama a local tag
  cortex-cli mode [eco|balanced|max]
                                  eco starts a level lower and escalates on failure; max goes a level up
  cortex-cli budget <dollars|off> a daily cap, in API-equivalent dollars, checked before each run
  cortex-cli usage [days] [--json]
                                  what every agent used, which model took which level of work, and what routing saved (default 7 days)
  cortex-cli bias <number>        make prompts score harder (+) or easier (-)
  cortex-cli update [check]       install the newest release (or just check); also runs by itself once a day
  cortex-cli auto-update install|notify|off
                                  what the daily check does (default install)
  cortex-cli night [on|off|status|ideas|run|report|skip WORD|wake HH:MM]\n                                  while you sleep, continue unfinished projects with leftover usage\n  cortex-cli pilot [start|once|status|orders|skills|playbooks|plan|add|run|swarm|arena|go|retry|drop|event|log|stop|reset|mode]\n                                  work through a backlog on its own: skills with schedule:, orders, parallel stages\n  cortex-cli agents [watch|show|open <run> <id>]
                                  what each agent is doing, over time
  cortex-cli tag               tag every node with a small local model
  cortex-cli nodes <words>     one-line lookup by topic or keyword
  cortex-cli backup [plan|to|now|status|skip|restore]
                                  encrypted copy of your files to an external drive
  cortex-cli me [set <key> <value> | forget <key> | on | off]
                                  what cortexOS knows about you, and what it sends to agents
  cortex-cli terse [off|lite|full] reply style for agents (default full; a project's .cortex.json can override it)
  cortex-cli savings [days] [--json]
                                  measured usage next to estimated savings (default 7 days)
  cortex-cli setup                the first-run questions again (needs a terminal; never runs with --json)
  cortex-cli mcp                  serve the cortex tools over MCP (for Claude Code and its phone Remote Control)\n  cortex-cli phone [print]        register that server with Claude Code so your phone session can use cortex\n  cortex-cli power [on|off]       let agents run any command and use the web without asking \n  cortex-cli persist [N]          tries per task before giving up (default 5; each retry takes a new angle)\n  cortex-cli resume               continue the last cancelled or crashed run\n  cortex-cli forecast             spend pace and when today's budget runs out\n  cortex-cli branches [days]      spend per git branch (cost per feature)\n  cortex-cli local [pull MODEL]   local models for routing and read-only work (Ollama)
  cortex-cli setup                guided first run: background recording, agents, logins, backup
  cortex-cli doctor [--fix]       check PATH, agents, record health and permissions (--fix repairs what it can)
  cortex-cli today                one screen: recent work, open promises, last handoff
  cortex-cli completions zsh|bash|fish
                                  print shell completions
  cortex-cli todo add <text> [--due <unix|+2h>] | todo list [open|done|all] | todo done <id>
                                  todos and reminders (a desktop notification when due)
  cortex-cli fetch on|off|status | fetch <url> [--max-bytes N]
                                  read a web page as text; off until you turn it on
  cortex-cli read <path>          read a local document (txt, md, pdf, docx) as text
  cortex-cli export <md|json|csv> <path> (--query <fts> | --from <unix> --to <unix>) [--limit N]
                                  save matching records to a new file (never overwrites)
  cortex-cli connect list|status  opt-in sources: GitHub, calendar, feeds, folders, Slack, Discord
  cortex-cli connect add github | calendar|feed|slack|discord NAME URL|- | folder NAME PATH
  cortex-cli connect remove NAME | sync [NAME] | send NAME MESSAGE
  cortex-cli connect mcp add|list|remove ...   register MCP servers with your agents
  cortex-cli devtools <repo-map|symbol-search|run-checks|git-overview|related-history> <root> [symbol]
                                  look at a project without a full read (run-checks runs its tests)
  cortex-cli sky [start|stop|status|say <text>|listen|log|bench|set]
                                  talk to your desktop (OpenSky) and to cortex: `sky say open downloads`, `sky listen`
  cortex-cli config               where the config lives

Models run through your own logins (claude, codex, gemini) or a local Ollama. API keys in your
environment are removed from the agents it starts, so usage never turns into API billing.";

pub fn open_record() -> Result<Record, Box<dyn Error>> {
    Ok(Record::open(&cortexos::record_location::default_record_path()?)?)
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

fn main() {
    if let Err(error) = real_main() {
        eprintln!("cortex-cli: {error}");
        std::process::exit(1);
    }
}

fn real_main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| arguments.iter().position(|a| a == name).and_then(|i| arguments.get(i + 1)).cloned();
    let plain: Vec<&str> = {
        let mut out = Vec::new();
        let mut skip = false;
        for word in arguments.iter().skip(1) {
            if skip { skip = false; continue; }
            if matches!(word.as_str(), "--mode" | "--model" | "--reasoning") { skip = true; continue; }
            if !word.starts_with("--") { out.push(word.as_str()); }
        }
        out
    };
    let json = arguments.iter().any(|a| a == "--json");
    let mut config = Config::load()?;
    #[cfg(unix)]
    if arguments.first().map(String::as_str) == Some("sky") {
        return sky_cmd::run(&arguments[1..], &mut config);
    }
    match arguments.first().map(String::as_str) {
        None | Some("tui") => return tui::run(config),
        Some("help" | "--help" | "-h") => println!("{USAGE}"),
        Some("update" | "upgrade") => {
            let outcome = cortexos::update::update(plain.first().copied() != Some("check"))?;
            println!("{}", outcome.describe());
        }
        Some("auto-update") => {
            if let Some(mode) = plain.first() {
                if !matches!(*mode, "install" | "notify" | "off") { return Err("auto-update is install, notify or off".into()); }
                config.auto_update = (*mode).to_owned();
                config.save()?;
            }
            println!("{}", config.auto_update);
        }
        Some("night") => night_command(&mut config, &plain, json)?,
        Some("local") => {
            const PICKS: [(&str, &str, &str); 4] = [
                ("qwen2.5-coder:1.5b", "1 GB", "the router: labels every request in ~0.3 s"),
                ("qwen2.5-coder:7b", "4.7 GB", "worker for read-only work: questions, summaries, reviews, commit messages"),
                ("qwen2.5-coder:14b", "9 GB", "stronger local worker (wants 24 GB+ RAM)"),
                ("llama3.2:3b", "2 GB", "lighter all-round worker for small machines"),
            ];
            let have = cortexos::cortex::router::installed_models();
            if plain.first() == Some(&"pull") {
                let name = plain.get(1).ok_or("local pull <model>")?;
                let status = std::process::Command::new("ollama").args(["pull", name]).status().map_err(|_| "ollama is not installed: get it from https://ollama.com/download")?;
                if status.success() { println!("pulled {name}. Run `cortex-cli models detect` to add it."); }
            } else {
                println!("ollama: {}", if have.is_empty() { "not running, or no models (install from https://ollama.com/download)" } else { "running" });
                for (name, size, why) in PICKS {
                    println!("{} {name:<20} {size:>7}  {why}", if have.iter().any(|h| h == name) { "●" } else { "○" });
                }
                println!("router model: {}  (on: {})", config.router_model, config.router);
                println!("get one:  cortex-cli local pull <model>   then   cortex-cli models detect");
            }
        }
        Some("version" | "--version" | "-V") => println!("cortex-cli {}", env!("CARGO_PKG_VERSION")),
        Some("config") => println!("{}", Config::path()?.display()),
        Some("route") => {
            let prompt = plain.join(" ");
            let mut a = assess(&prompt, &Signals::default(), config.bias);
            let routed = cortexos::cortex::router::route(&config, &prompt, &a);
            if !routed.note.is_empty() { a.reasons.insert(0, format!("{}: {}", routed.by, routed.note)); }
            a.level = routed.level;
            let worker = config.pick_for(a.level, &[], routed.edits).map(|m| m.id.clone());
            let planner = (a.level >= cortexos::cortex::difficulty::Level::Heavy).then(|| config.pick_orchestrator(a.level).map(|m| m.id.clone())).flatten();
            if json {
                println!("{}", serde_json::json!({"score": a.score, "level": a.level, "reasons": a.reasons, "worker": worker, "planner": planner, "mode": config.mode}));
            } else {
                println!("difficulty {} / 100 → {} ({}) · {}", a.score, a.level.name(), config.mode, if routed.edits { "edits files" } else { "read-only" });
                for reason in &a.reasons { println!("  {reason}"); }
                println!("planner: {}", planner.as_deref().unwrap_or("none (this task goes straight to one agent)"));
                println!("worker:  {}", worker.as_deref().unwrap_or("no enabled model"));
            }
        }
        Some("models") => match (plain.first().copied(), plain.get(1)) {
            (Some("add"), Some(id)) => {
                let provider = *plain.get(2).ok_or("Usage: models add <id> <provider> [model]")?;
                if !["claude", "codex", "gemini", "agy", "opencode", "ollama"].contains(&provider) {
                    return Err(format!("Unknown provider {provider}; expected claude, codex, gemini, agy, opencode or ollama").into());
                }
                if config.get(id).is_some() { return Err(format!("{id} already exists").into()); }
                config.models.push(cortexos::cortex::models::custom(id, provider, plain.get(3).copied().unwrap_or_default()));
                config.save()?;
                println!("added {id} ({provider})");
            }
            (Some(state @ ("on" | "off")), Some(id)) => {
                let model = config.models.iter_mut().find(|m| m.id == **id).ok_or("No such model")?;
                model.enabled = state == "on";
                config.save()?;
                println!("{id}: {state}");
            }
            _ if json => {
                let mut output = serde_json::to_value(&config)?;
                output["codex_catalog"] = serde_json::to_value(&config.codex_catalog)?;
                output["codex_discovery_error"] = serde_json::to_value(&config.codex_discovery_error)?;
                println!("{}", serde_json::to_string_pretty(&output)?);
            }
            _ => {
                if let Some(error) = &config.codex_discovery_error { eprintln!("Codex discovery: {error}"); }
                if config.models.is_empty() {
                    println!("No models found. Log in to an agent CLI (claude, codex or gemini) or start Ollama, then delete {} to detect again.", Config::path()?.display());
                }
                for m in &config.models {
                    println!("{} {:<16} {:<7} levels {}-{}  ${:.2}/${:.2} per Mtok{}{}", if m.enabled { "●" } else { "○" }, m.id, m.provider, m.min_level, m.max_level, m.in_per_mtok, m.out_per_mtok, if m.orchestrator { "  orchestrator" } else { "" }, if m.edits { "  edits files" } else { "" });
                    let reasoning = config.codex_reasoning(&m.id);
                    if !reasoning.is_empty() { println!("  {reasoning}"); }
                }
            }
        },
        Some("mode") => {
            if let Some(mode) = plain.first() {
                if !matches!(*mode, "eco" | "balanced" | "max") { return Err("Mode is eco, balanced or max".into()); }
                config.mode = (*mode).to_owned();
                config.save()?;
            }
            println!("{}", config.mode);
        }
        Some("budget") => {
            match plain.first().copied() {
                Some("off") => config.budget_usd_day = None,
                Some(amount) => config.budget_usd_day = Some(amount.parse()?),
                None => {}
            }
            config.save()?;
            println!("{}", config.budget_usd_day.map_or("off".into(), |b| format!("${b:.2} a day")));
        }
        Some("bias") => {
            if let Some(number) = plain.first() { config.bias = number.parse()?; config.save()?; }
            println!("{}", config.bias);
        }
        Some("forecast") => {
            let f = cortexos::cortex::forecast::forecast(&open_record()?, &config, now());
            println!("{}", cortexos::cortex::forecast::describe(&f, now(), cortexos::habits::local_utc_offset_minutes()));
        }
        Some("approval") => {
            if let Some(mode) = plain.first() {
                if !config.set_approval(mode) { return Err("Approval is plan, ask, edits or auto".into()); }
                config.save()?;
            }
            println!("{}", config.approval);
        }
        Some(verb @ ("held" | "approve" | "reject")) => {
            use cortexos::cortex::held;
            let Some(h) = held::find(None) else { println!("nothing is held for approval"); return Ok(()); };
            let files: Vec<String> = plain.iter().map(|f| f.to_string()).collect();
            match verb {
                "held" => println!("run {}: {}\n{}", h.run, h.task, match files.first() { Some(f) => held::diff(&h, Some(f)), None => held::stat(&h) }),
                "approve" => println!("{}", held::approve(&h, &files)?),
                _ => println!("{}", held::reject(&h)),
            }
        }
        Some("agents") => agents_cmd::run(&plain)?,
        Some("tag") => {
            let record = open_record()?;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            let model = cortexos::node_tags::model();
            println!("tagging with {}", model.as_deref().unwrap_or("rules only (no local model running)"));
            let pass = record.tag_nodes(model.as_deref(), 100_000, now, &mut || None, &|done, total| eprintln!("  {done} / {total}")).map_err(|e| e.to_string())?;
            println!("{} by model, {} by rules", pass.by_model, pass.by_rules);
        }
        Some("nodes") => {
            for n in open_record()?.nodes(&plain.join(" "), 40).map_err(|e| e.to_string())? {
                println!("#{} [{}] {} | {}", n.id, n.topic, n.summary, n.tags);
            }
        }
        Some("backup") => backup_cmd::run(&plain)?,
        #[cfg(not(unix))]
        Some("sky") => return Err("sky needs macOS or Linux".into()),
        Some("mcp") => {
            let stdin = std::io::stdin();
            cortexos::cortex::remote::serve(&cortexos::cortex::remote::exec_self, stdin.lock(), std::io::stdout())?;
        }
        Some("phone") => {
            // Registers this binary as an MCP server in Claude Code, so a Claude Code session you
            // reach from your phone (Remote Control) can use every cortex tool on this computer.
            let exe = std::env::current_exe()?.canonicalize()?;
            let exe = exe.to_string_lossy().into_owned();
            if plain.first() == Some(&"print") {
                println!("claude mcp add --scope user cortex -- {exe} mcp");
            } else {
                let out = std::process::Command::new("claude").args(["mcp", "add", "--scope", "user", "cortex", "--", &exe, "mcp"]).output().map_err(|e| format!("could not run claude: {e}. Run this yourself: claude mcp add --scope user cortex -- {exe} mcp"))?;
                println!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
                println!("next: on this computer run `claude remote-control` (or /remote-control inside Claude Code), open that session on your phone, and ask it to use the cortex tools.");
            }
        }
        Some("power") => {
            match plain.first().copied() {
                Some("on") => { config.power = true; config.save()?; println!("power on: agents may run any command, install tools and use the web without asking. They can change or delete anything your user account can. `cortex power off` undoes it. Plan mode stays read-only."); }
                Some("off") => { config.power = false; config.save()?; println!("power off"); }
                _ => println!("power: {} · retries: {} attempts per task (`cortex persist N`)", if config.power { "on" } else { "off" }, config.persist.attempts),
            }
        }
        Some("persist") => {
            if let Some(n) = plain.first() {
                config.persist.attempts = n.parse::<u32>().ok().filter(|n| (1..=20).contains(n)).ok_or("persist takes a number from 1 to 20 (1 turns retries off)")?;
                config.save()?;
            }
            println!("{} attempts per task", config.persist.attempts);
        }
        Some("pilot") => {
            let record = open_record()?;
            let project = std::env::current_dir()?;
            if plain.first() == Some(&"mode") {
                let mode = plain.get(1).copied().filter(|m| matches!(*m, "auto" | "supervised" | "manual")).ok_or("pilot mode auto|supervised|manual")?;
                config.pilot.mode = mode.to_owned();
                config.save()?;
                println!("pilot mode: {mode}");
            } else {
                let rest: Vec<&str> = arguments[1..].iter().map(String::as_str).collect();
                println!("{}", cortexos::cortex::pilot::command(&record, &config, &project, &rest, &|m| eprintln!("{m}"))?);
            }
        }
        Some("cloud") => cloud_command(&open_record()?, &plain, json, &flag).map_err(|e| e.to_string())?,
        Some("me") => {
            let path = open_record()?.profile_path();
            println!("{}", cortexos::cortex::prefs::me_command(&path, &plain)?);
        }
        Some("terse") => {
            let arg = plain.first().copied().unwrap_or("");
            let message = cortexos::cortex::prefs::style_command(&mut config, arg)?;
            if !arg.is_empty() { config.save()?; }
            println!("{message}");
        }
        Some("savings") => {
            let days: i64 = plain.first().map(|d| d.parse()).transpose()?.unwrap_or(7);
            let record = open_record()?;
            let report = cortexos::cortex::prefs::savings_report(&record, &record.savings_path(), now() - days * 86_400)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report.json())?);
            } else {
                println!("measured (provider usage, last {days} days)");
                for (name, value) in &report.measured { println!("  {name:<44} {value}"); }
                println!("estimated (characters / 4, not provider numbers)");
                for (name, value) in &report.estimated { println!("  {name:<44} {value}"); }
            }
        }
        Some("setup") => {
            use std::io::{BufRead, IsTerminal, Write};
            // Questions only in a real terminal: scripts and --json never wait for an answer.
            if json || !std::io::stdin().is_terminal() {
                println!("setup asks questions in a terminal: run `cortex-cli setup` there. Nothing was changed.");
            } else {
                let path = open_record()?.profile_path();
                let mut profile = cortexos::cortex::profile::Profile::load(&path)?;
                let mut lines = std::io::stdin().lock().lines();
                for (step, question) in cortexos::cortex::prefs::SETUP_QUESTIONS.iter().enumerate() {
                    println!("{question}");
                    print!("> ");
                    std::io::stdout().flush()?;
                    let answer = lines.next().transpose()?.unwrap_or_default();
                    println!("  {}", cortexos::cortex::prefs::answer_setup(&mut config, &mut profile, step, &answer));
                }
                cortexos::cortex::prefs::finish_setup(&mut config);
                config.save()?;
                profile.save(&path)?;
                println!("setup done. Change these later with `cortex-cli terse` and `cortex-cli me`.");
            }
        }
        Some("cache") => {
            let rows = open_record()?.cortex_cache_report(10)?;
            if json { println!("{}", serde_json::to_string_pretty(&rows)?); } else if rows.is_empty() { println!("no runs recorded yet"); } else {
                println!("{:>6} {:>8}  {:<24} {}", "run", "prefix", "changed since last run", "cache hit");
                for r in rows {
                    let changed = r["changed"].as_array().map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
                    let changed = if r["first_in_project"] == true { "(first run here)".to_owned() } else if changed.is_empty() { "nothing: prefix identical".to_owned() } else { changed };
                    let hit = r["hit_percent"].as_i64().map_or("n/a (provider does not report)".to_owned(), |h| format!("{h}%"));
                    println!("{:>6} {:>7}t  {:<24} {}", r["run"], r["prefix_tokens"], changed, hit);
                }
                println!("A changed brief or handoff means the provider's prompt cache starts cold for the next run; rules and extra context rarely change.");
            }
        }
        Some("locks") => {
            let rows = open_record()?.locks(None, now())?;
            if rows.is_empty() { println!("no files are locked"); }
            for (path, holder, age) in rows { println!("{path:<40} {holder}  ({age}s)"); }
        }
        Some("focus") => {
            let task = plain.join(" ");
            for f in cortexos::cortex::focus::files(&std::env::current_dir()?, &task, 10) { println!("{f}"); }
        }
        Some("decisions") => {
            let cwd = std::env::current_dir()?;
            let record = open_record()?;
            let project = cwd.to_str().and_then(|p| record.resolve_project(p).ok().flatten());
            let hits = cortexos::cortex::decisions::conflicts(&record, project, &plain.join(" "), now());
            if hits.is_empty() { println!("no recorded decision conflicts with that"); }
            for h in hits { println!("{h}"); }
        }
        Some("distill") => {
            let made = cortexos::cortex::distill::run(&open_record()?, &config, now());
            if made.is_empty() { println!("no kind of task has been solved three times yet"); }
            for name in made { println!("wrote skill {name}"); }
        }
        Some("replay") => {
            use cortexos::cortex::replay;
            let Some(run) = plain.first().and_then(|r| r.parse::<i64>().ok()) else {
                let runs = replay::runs();
                if runs.is_empty() { println!("no run logs yet"); } else { println!("runs with a log: {}", runs.iter().take(15).map(i64::to_string).collect::<Vec<_>>().join(", ")); }
                return Ok(());
            };
            let lines = replay::load_any(&open_record()?, run)?;
            let arg = |name: &str| std::env::args().skip_while(|a| a != name).nth(1);
            if let Some(step) = arg("--step") {
                println!("{}", replay::detail(&lines, step.parse()?).ok_or("no such step")?);
            } else if let Some(wave) = arg("--from") {
                let cp = replay::checkpoint_at(&lines, wave.parse()?).ok_or("no checkpoint with that number (0 is right after planning)")?;
                let cp = replay::restart_point(cp, arg("--sub").as_deref(), &arg("--say").unwrap_or_default())?;
                let (tx, rx) = channel();
                let printer = std::thread::spawn(move || for event in rx { if let Event::Note(n) = event { eprintln!("  ! {n}"); } });
                let result = orchestrate::resume_from(&open_record()?, &config, &std::env::current_dir()?, &tx, cp);
                drop(tx);
                let _ = printer.join();
                println!("{}", result?.text);
            } else {
                println!("{}", replay::render(&lines));
                println!("\n--step N shows one step in full; --from W [--sub ID] [--say \"new instruction\"] restarts after checkpoint W");
            }
        }
        Some("branches") => {
            let days: i64 = plain.first().map(|d| d.parse()).transpose()?.unwrap_or(30);
            let rows = open_record()?.cortex_by_branch(now() - days * 86_400)?;
            if json { println!("{}", serde_json::to_string_pretty(&rows)?); } else if rows.is_empty() { println!("no runs on a git branch in the last {days} days"); } else {
                println!("{:<32} {:>5} {:>9} {:>10} {:>9}", "branch", "runs", "tokens", "api-equiv", "saved");
                for r in rows { println!("{:<32} {:>5} {:>9} {:>10} {:>9}", r["branch"].as_str().unwrap_or("?"), r["runs"], r["tokens"], format!("${:.2}", r["cost_usd"].as_f64().unwrap_or(0.0)), format!("${:.2}", r["saved_usd"].as_f64().unwrap_or(0.0))); }
            }
        }
        Some("usage") => {
            let days: i64 = plain.first().map(|d| d.parse()).transpose()?.unwrap_or(7);
            let report = open_record()?.cortex_usage(now() - days * 86_400, 10)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                let t = &report["totals"];
                println!("last {days} days: {} runs, {} agent calls, {} tokens in, {} out", t["runs"], t["calls"], t["tokens_in"], t["tokens_out"]);
                println!("API-equivalent cost ${:.2}; the same work on your strongest model: ${:.2}; saved ${:.2}; cache hits {}", t["cost_usd"].as_f64().unwrap_or(0.0), t["baseline_usd"].as_f64().unwrap_or(0.0), t["saved_usd"].as_f64().unwrap_or(0.0), t["cache_hits"]);
                for m in report["by_model"].as_array().into_iter().flatten() {
                    println!("  {:<16} {:>4} calls  {:>8} in {:>7} out  ${:.2}", m["model"].as_str().unwrap_or("?"), m["calls"], m["tokens_in"], m["tokens_out"], m["cost_usd"].as_f64().unwrap_or(0.0));
                }
                println!("\nby level (1 trivial .. 4 very hard), role and model:");
                for r in report["by_route"].as_array().into_iter().flatten() {
                    println!("  L{} {:<12} {:<16} {:>4} calls  {:>8} in {:>7} out  ${:.2}  failed {}  cached {}", r["level"], r["role"].as_str().unwrap_or("?"), r["model"].as_str().unwrap_or("?"), r["calls"], r["tokens_in"], r["tokens_out"], r["cost_usd"].as_f64().unwrap_or(0.0), r["failed"], r["cached"]);
                }
                println!("\nrecent runs (task → agents):");
                for run in report["recent_runs"].as_array().into_iter().flatten() {
                    println!("  #{} L{} {}: {}", run["id"], run["level"], run["status"].as_str().unwrap_or("?"), run["task"].as_str().unwrap_or("").chars().take(90).collect::<String>());
                    for a in run["agents"].as_array().into_iter().flatten() {
                        println!("      {:<12} {:<16} L{}  {:>7} in {:>6} out  ${:.3}  {}", a["role"].as_str().unwrap_or("?"), a["model"].as_str().unwrap_or("?"), a["level"], a["tokens_in"], a["tokens_out"], a["cost_usd"].as_f64().unwrap_or(0.0), a["status"].as_str().unwrap_or("?"));
                    }
                }
            }
        }
        Some(command @ ("run" | "resume")) => {
            let task = plain.join(" ");
            for name in ["--model", "--reasoning"] {
                if arguments.iter().any(|arg| arg == name)
                    && flag(name).is_none_or(|value| value.starts_with("--"))
                {
                    return Err(format!("{name} requires a value").into());
                }
            }
            let model = flag("--model");
            let effort = flag("--reasoning");
            if model.is_some() || effort.is_some() {
                config.select_model(model.as_deref().unwrap_or("auto"), effort.as_deref())?;
            }
            if let Some(mode) = flag("--mode") {
                if !matches!(mode.as_str(), "eco" | "balanced" | "max") { return Err("Mode is eco, balanced or max".into()); }
                config.mode = mode;
            }
            let record = open_record()?;
            let (tx, rx) = channel();
            let cwd: PathBuf = std::env::current_dir()?;
            let printer = std::thread::spawn(move || {
                for event in rx {
                    match event {
                        Event::RunStarted { level, score, mode, .. } => eprintln!("◆ difficulty {score} → {} · {mode}", level.name()),
                        Event::Planned { subtasks } => for (id, task, level) in subtasks { eprintln!("  ▸ {id} (L{level}) {task}") },
                        Event::AgentStarted { agent, model, level, .. } => eprintln!("  … {agent} on {model} (L{level})"),
                        Event::AgentDone { agent, ok, tokens_in, tokens_out, cached, .. } => eprintln!("  {} {agent}: {tokens_in} in / {tokens_out} out{}", if ok { "✓" } else { "✗" }, if cached { " (cached)" } else { "" }),
                        Event::Activity { agent, kind, detail } if kind != "usage" => eprintln!("    ⎿ {agent}: {kind} {detail}"),
                        Event::Activity { .. } => {}
                        Event::Note(note) => eprintln!("  ! {note}"),
                        Event::Finished { cost, baseline, tokens, .. } => eprintln!("◆ {tokens} tokens · API-equivalent ${cost:.3} · saved ${:.3}", (baseline - cost).max(0.0)),
                    }
                }
            });
            let result = if command == "resume" { orchestrate::resume(&record, &config, &cwd, &tx) } else { cortexos::cortex::persist::run(&record, &config, &task, &cwd, &tx) };
            drop(tx);
            let _ = printer.join();
            let result = result?;
            if json {
                println!("{}", serde_json::json!({"ok": result.ok, "level": result.level, "text": result.text, "cost_usd": result.cost, "baseline_usd": result.baseline, "tokens_in": result.tokens_in, "tokens_out": result.tokens_out, "run_id": result.run_id}));
            } else {
                println!("{}", result.text);
            }
            if !result.ok { std::process::exit(2); }
        }
        Some("setup" | "doctor" | "today" | "completions") => {
            let out = cortexos::onboarding::cli(&open_record()?, &arguments)?;
            if !out.is_empty() { println!("{out}"); }
        }
        Some("todo" | "fetch" | "read" | "export") => println!("{}", cortexos::toolbox::cli(&open_record()?, &arguments)?),
        Some("connect") => println!("{}", cortexos::connectors::cli(&open_record()?, &arguments[1..])?),
        Some("devtools") => println!("{}", cortexos::devtools::cli(&open_record()?, &arguments[1..])?),
        Some(other) => return Err(format!("Unknown command {other}. Try `cortex-cli help`.").into()),
    }
    Ok(())
}


/// `cortex-cli cloud ...`
fn cloud_command(record: &cortexos::Record, plain: &[&str], json: bool, flag: &dyn Fn(&str) -> Option<String>) -> cortexos::source::SourceResult<()> {
            let sub = plain.first().copied().unwrap_or("status");
            match sub {
                "setup" => {
                    let endpoint = flag("--endpoint").or_else(|| flag("--account").map(|a| format!("https://{a}.r2.cloudflarestorage.com"))).ok_or("cloud setup --account <R2 account id> --bucket <name> --key-id <access key id>   (or --endpoint <url> for another S3 service)")?;
                    let bucket = flag("--bucket").ok_or("--bucket is required")?;
                    let access = flag("--key-id").ok_or("--key-id is required")?;
                    let secret = match std::env::var("CORTEX_R2_SECRET") { Ok(s) => s, Err(_) => cortexos::backup::read_passphrase("R2 secret access key: ")? };
                    let passphrase = cortexos::backup::read_passphrase("Encryption passphrase (12+ characters; the cloud never sees it, and it cannot be recovered): ")?;
                    let store = cortexos::s3::S3 { endpoint: endpoint.clone(), bucket: bucket.clone(), region: "auto".into(), access: access.clone(), secret: secret.clone() };
                    println!("{}", record.cloud_setup(&store, &endpoint, &bucket, &access, &secret, &passphrase)?);
                    let report = record.cloud_sync(&store)?;
                    println!("first sync: pushed {} segment(s), pulled {} segment(s)", report.pushed_segments, report.pulled_segments);
                }
                "sync" => {
                    let report = record.cloud_sync(&record.cloud_store()?)?;
                    if json { println!("{}", serde_json::to_string_pretty(&report)?); } else if let Some(why) = report.skipped { println!("skipped: {why}"); } else {
                        println!("pushed {} entries in {} segment(s); pulled {} entries, {} change(s) from {} segment(s)", report.pushed_entries, report.pushed_segments, report.pulled_entries, report.pulled_changes, report.pulled_segments);
                    }
                }
                "fetch" | "pin" => {
                    let name = plain.get(1).ok_or("cloud fetch <blob name>")?;
                    let store = record.cloud_store()?;
                    let path = if sub == "pin" { record.cloud_pin(&store, name)? } else { record.cloud_fetch(&store, name)? };
                    println!("{}", path.display());
                }
                "release" => println!("{}", if record.cloud_release(plain.get(1).ok_or("cloud release <blob name>")?)? { "local copy removed (it stays in the cloud)" } else { "no local copy" }),
                "set" => { record.cloud_set_option(plain.get(1).ok_or("cloud set keep-local on|off | cap <GB> | cache <GB>")?, plain.get(2).unwrap_or(&""))?; println!("saved"); }
                "off" => { record.cloud_disable()?; println!("cloud sync off on this device (the bucket is untouched)"); }
                _ => {
                    let s = record.cloud_status();
                    if json { println!("{}", serde_json::to_string_pretty(&s)?); } else if !s.configured { println!("cloud sync is not set up: `cortex-cli cloud setup --account <id> --bucket <name> --key-id <id>`"); } else {
                        let gb = |b: u64| format!("{:.2} GB", b as f64 / 1_073_741_824.0);
                        let when = s.last_sync.map_or("never".to_owned(), |t| format!("{} min ago", (now() - t) / 60));
                        println!("bucket {} · last sync {when}", s.bucket);
                        println!("storage   {} of {} cap (free plan {})", gb(s.storage_bytes), gb(s.storage_cap), gb(cortexos::cloud::FREE_STORAGE));
                        println!("writes    {} of {} free this month", s.writes_month, cortexos::cloud::FREE_WRITES);
                        println!("reads     {} of {} free this month", s.reads_month, cortexos::cloud::FREE_READS);
                        println!("local cache {} of {} ({} pinned)", gb(s.cache_bytes), gb(s.cache_cap), s.pinned);
                        for (name, seq) in s.peers { println!("peer {name}: synced to segment {seq}"); }
                    }
                }
            }
    Ok(())
}

/// `cortex-cli night ...`: also used by the TUI's /night.
pub fn night_command(config: &mut cortexos::cortex::models::Config, plain: &[&str], json: bool) -> Result<(), Box<dyn Error>> {
    use cortexos::night;
    match plain.first().copied() {
        Some("on") | Some("off") => {
            config.night.enabled = plain[0] == "on";
            config.save()?;
            println!("night mode: {}", if config.night.enabled { format!("on, {} to {}", config.night.start, config.night.wake) } else { "off".into() });
            if config.night.enabled { println!("keep this computer awake and plugged in overnight; cortexOS starts the run by itself. `cortex-cli night ideas` shows what it would pick."); }
        }
        Some("skip") => {
            let word = plain[1..].join(" ");
            if word.is_empty() { return Err("night skip <project name or folder>".into()); }
            config.night.skip.push(word.clone());
            config.save()?;
            println!("night mode will leave alone anything matching \"{word}\"");
        }
        Some("wake") => {
            let time = plain.get(1).ok_or("night wake HH:MM")?;
            if night::minutes(time).is_none() { return Err("time is HH:MM, like 07:00".into()); }
            config.night.wake = (*time).to_owned();
            config.save()?;
            println!("usage is left alone from {} on", config.night.wake);
        }
        Some("ideas") => {
            let record = open_record()?;
            let ideas = night::mine(&record, config, now());
            if json { println!("{}", serde_json::to_string_pretty(&ideas)?); } else if ideas.is_empty() { println!("nothing unfinished found (needs cortexOS projects with a git folder)"); } else {
                for i in ideas { println!("{:>3}  {}  {}\n       {}", i.score, i.project, i.path, i.why.join("; ")); }
            }
        }
        Some("report") => println!("{}", night::latest_report()?),
        Some("review") => {
            use std::io::BufRead;
            let tasks = night::review()?;
            for (n, t, stat) in &tasks { println!("{n}. [{}] {} {}  {}", t.status, if t.ok { "✓" } else { "✗" }, t.project, stat); }
            let pending: Vec<_> = tasks.iter().filter(|(_, t, _)| t.status == "pending").collect();
            if pending.is_empty() { println!("nothing left to review"); }
            for (n, t, stat) in pending {
                eprint!("{n}. {} ({stat}): [k]eep, [d]iscard, [s]kip? ", t.project);
                let mut line = String::new();
                std::io::stdin().lock().read_line(&mut line)?;
                match line.trim() { "k" => println!("{}", night::decide(*n, true)?), "d" => println!("{}", night::decide(*n, false)?), _ => {} }
            }
        }
        Some(verb @ ("keep" | "discard")) => {
            let n: usize = plain.get(1).and_then(|n| n.parse().ok()).ok_or("night keep|discard <number from `night review`>")?;
            println!("{}", night::decide(n, verb == "keep")?);
        }
        Some("run") => {
            let record = std::sync::Arc::new(open_record()?);
            let dry = std::env::args().any(|a| a == "--dry-run");
            let report = night::run(&record, config, &night::Options { dry_run: dry, wake_at: None }, &|m| eprintln!("night: {m}"))?;
            println!("{report}");
        }
        _ => {
            let n = &config.night;
            println!("night mode: {}  ({} to {}, up to {} tasks, {} h usage windows)", if n.enabled { "on" } else { "off" }, n.start, n.wake, n.max_tasks, n.window_hours);
            println!("never touches: {}", if n.skip.is_empty() { "(nothing skipped)".into() } else { n.skip.join(", ") });
            println!("commands: on, off, ideas, run [--dry-run], report, review, keep N, discard N, skip <word>, wake HH:MM");
        }
    }
    Ok(())
}
