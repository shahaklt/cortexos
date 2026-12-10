//! `cortex agents`: see what each agent is doing, and open one.

use cortexos::cortex::agents::{self, State};
use std::error::Error;
use std::time::Duration;

const HELP: &str = "cortex agents                   every recent agent, with a time bar and what it is doing
  cortex agents watch             the same, refreshed every second (Ctrl+C stops)
  cortex agents show <run> <id>   everything one agent did
  cortex agents open <run> <id>   follow one agent live in a new terminal window";

fn print_board() {
    let width = std::env::var("COLUMNS").ok().and_then(|c| c.parse().ok()).unwrap_or(110);
    let board = agents::board(8);
    if board.is_empty() {
        println!("no agent has run yet");
    }
    for (_, line) in agents::rows(&board, width) {
        println!("{line}");
    }
}

fn find(args: &[&str]) -> Result<agents::Agent, Box<dyn Error>> {
    let run: i64 = args.first().ok_or("which run? see `cortex agents`")?.parse()?;
    let id = args.get(1).copied();
    agents::board(usize::MAX).into_iter().find(|a| a.run == run && id.is_none_or(|i| a.id == i)).ok_or_else(|| "no such agent; see `cortex agents`".into())
}

/// Opens a Terminal window (macOS) that follows one agent.
pub fn open_window(run: i64, id: &str) -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err(format!("run in another terminal: cortex agents show {run} {id}"));
    }
    // The command is typed into a shell inside an AppleScript string, so only plain names go in.
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Err("that agent's name cannot be passed to a terminal".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.display().to_string();
    if exe.contains(['"', '\'', '\\']) {
        return Err("cortex is installed under a path with quotes in it".into());
    }
    let script = format!("tell application \"Terminal\"\nactivate\ndo script \"'{exe}' agents follow {run} {id}\"\nend tell");
    std::process::Command::new("osascript").args(["-e", &script]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map(|_| ()).map_err(|e| e.to_string())
}

pub fn run(args: &[&str]) -> Result<(), Box<dyn Error>> {
    match args.first().copied() {
        None | Some("list") => print_board(),
        Some("watch") => loop {
            print!("\x1b[2J\x1b[H");
            print_board();
            std::thread::sleep(Duration::from_secs(1));
        },
        Some("show") => println!("{}", agents::story(&find(&args[1..])?).join("\n")),
        Some("follow") => {
            let mut shown = 0;
            loop {
                let a = find(&args[1..])?;
                let lines = agents::story(&a);
                // The heading changes as time passes; only new lines below it are printed.
                for line in lines.iter().skip(shown) {
                    println!("{line}");
                }
                shown = lines.len();
                if a.state != State::Working {
                    println!("{:?}", a.state);
                    break;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
        Some("open") => {
            let a = find(&args[1..])?;
            open_window(a.run, &a.id)?;
        }
        _ => println!("{HELP}"),
    }
    Ok(())
}
