//! The agent view: what every agent is doing, and was doing at each moment, read from the run logs
//! that `replay` appends to live. It covers runs from any process on this computer (the TUI,
//! `cortex run`, pilot, the phone), since they all write the same logs.

use super::replay;
use serde_json::Value;

/// A run with no finish line and nothing written for this long was interrupted.
const STALE_MS: i64 = 30 * 60 * 1000;

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Working,
    Done,
    Failed,
    Stopped,
}

#[derive(Debug, Clone)]
pub struct Step {
    pub at: i64,
    pub what: String,
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct Agent {
    pub run: i64,
    pub id: String,
    pub model: String,
    pub role: String,
    pub task: String,
    pub state: State,
    pub started: i64,
    pub ended: i64,
    pub steps: Vec<Step>,
    pub answer: String,
}

impl Agent {
    /// What it is doing now, or did last.
    pub fn doing(&self) -> String {
        match (&self.state, self.steps.last()) {
            (State::Working, Some(s)) => format!("{} {}", s.what, s.detail),
            (State::Working, None) => "thinking".into(),
            (State::Done, _) => "finished".into(),
            (State::Failed, _) => format!("failed: {}", self.answer),
            (State::Stopped, _) => "interrupted".into(),
        }
        .replace('\n', " ")
    }
}

fn parse_agents(run: i64, lines: &[Value], now: i64) -> Vec<Agent> {
    let mut agents: Vec<Agent> = Vec::new();
    let mut finished = false;
    for line in lines {
        let s = |k: &str| line[k].as_str().unwrap_or_default().to_owned();
        let t = line["t"].as_i64().unwrap_or(0);
        let id = s("agent");
        match line["kind"].as_str().unwrap_or_default() {
            "agent_start" => agents.push(Agent { run, id, model: s("model"), role: s("role"), task: s("task"), state: State::Working, started: t, ended: t, steps: Vec::new(), answer: String::new() }),
            "activity" if s("what") != "usage" => {
                if let Some(a) = agents.iter_mut().rev().find(|a| a.id == id && a.state == State::Working) {
                    a.steps.push(Step { at: t, what: s("what"), detail: s("detail") });
                    a.ended = t;
                }
            }
            "agent_done" => {
                if let Some(a) = agents.iter_mut().rev().find(|a| a.id == id && a.state == State::Working) {
                    a.state = if line["ok"].as_bool().unwrap_or(false) { State::Done } else { State::Failed };
                    a.answer = s("text");
                    a.ended = t;
                }
            }
            "finish" => finished = true,
            _ => {}
        }
    }
    let quiet = lines.last().and_then(|l| l["t"].as_i64()).is_none_or(|t| now - t > STALE_MS);
    for a in agents.iter_mut().filter(|a| a.state == State::Working) {
        if finished || quiet {
            a.state = State::Stopped;
        } else {
            a.ended = now;
        }
    }
    agents
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or_default()
}

/// Agents from the newest `runs` runs: those working first, then the most recent.
pub fn board(runs: usize) -> Vec<Agent> {
    let now = now_ms();
    let mut all: Vec<Agent> = replay::runs().into_iter().take(runs).flat_map(|run| parse_agents(run, &replay::load(run).unwrap_or_default(), now)).collect();
    all.sort_by_key(|a| (a.state != State::Working, std::cmp::Reverse(a.started)));
    all
}

fn clip(text: &str, n: usize) -> String {
    if text.chars().count() <= n { text.to_owned() } else { format!("{}…", text.chars().take(n.saturating_sub(1)).collect::<String>()) }
}

fn span(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    if s >= 3600 { format!("{}h{:02}m", s / 3600, s % 3600 / 60) } else if s >= 60 { format!("{}m{:02}s", s / 60, s % 60) } else { format!("{s}s") }
}

/// Where each agent of one run was busy, on a shared time axis `cells` wide.
fn bar(a: &Agent, from: i64, to: i64, cells: usize) -> String {
    let length = (to - from).max(1);
    let cell = |t: i64| (((t - from).max(0) * cells as i64) / length).min(cells as i64 - 1) as usize;
    let (first, last) = (cell(a.started), cell(a.ended));
    (0..cells).map(|i| if i < first || i > last { '·' } else if a.steps.iter().any(|s| cell(s.at) == i) { '█' } else { '▒' }).collect()
}

/// The board as lines: a time bar per agent (shared axis within its run), state, and what it is doing.
/// Each line carries the index into `agents`, or none for a run heading.
pub fn rows(agents: &[Agent], width: usize) -> Vec<(Option<usize>, String)> {
    let mut out = Vec::new();
    let mut run = None;
    let cells = (width / 4).clamp(10, 40);
    for (i, a) in agents.iter().enumerate() {
        let same: Vec<&Agent> = agents.iter().filter(|o| o.run == a.run).collect();
        let from = same.iter().map(|o| o.started).min().unwrap_or(a.started);
        let to = same.iter().map(|o| o.ended).max().unwrap_or(a.ended);
        if run != Some(a.run) {
            run = Some(a.run);
            out.push((None, format!("run {} · {} · started {} ago", a.run, span(to - from), span(now_ms() - from))));
        }
        let mark = match a.state { State::Working => '●', State::Done => '✓', State::Failed => '✗', State::Stopped => '○' };
        let head = format!("{mark} {:<10} {:<14} {} ", clip(&a.id, 10), clip(&a.model, 14), bar(a, from, to, cells));
        let room = width.saturating_sub(head.chars().count());
        out.push((Some(i), format!("{head}{}", clip(&a.doing(), room))));
    }
    out
}

/// Everything one agent did, step by step, with the time into its work.
pub fn story(a: &Agent) -> Vec<String> {
    let mut out = vec![format!("run {} · {} · {} · {} · {:?} after {}", a.run, a.id, a.role, a.model, a.state, span(a.ended - a.started)), format!("task: {}", a.task), String::new()];
    out.extend(a.steps.iter().map(|s| format!("+{:>7}  {:<8} {}", span(s.at - a.started), s.what, s.detail.replace('\n', " "))));
    if !a.answer.is_empty() {
        out.push(String::new());
        out.extend(a.answer.lines().map(str::to_owned));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_log_becomes_agents_with_what_they_are_doing() {
        let lines = vec![
            json!({"kind": "agent_start", "agent": "a", "model": "haiku", "role": "worker", "task": "read it", "t": 1000}),
            json!({"kind": "agent_start", "agent": "b", "model": "opus", "role": "worker", "task": "fix it", "t": 1000}),
            json!({"kind": "activity", "agent": "b", "what": "read", "detail": "src/main.rs", "t": 3000}),
            json!({"kind": "activity", "agent": "b", "what": "usage", "detail": "1 2", "t": 3500}),
            json!({"kind": "agent_done", "agent": "a", "ok": true, "text": "done", "t": 2000}),
        ];
        let live = parse_agents(7, &lines, 4000);
        assert_eq!((live[0].state.clone(), live[1].state.clone()), (State::Done, State::Working));
        assert_eq!(live[1].doing(), "read src/main.rs");
        assert_eq!(parse_agents(7, &lines, 4000 + STALE_MS)[1].state, State::Stopped);
        let shown = rows(&live, 100);
        assert_eq!(shown.len(), 3, "a run heading and two agents");
        assert!(shown[2].1.contains("read src/main.rs"), "{}", shown[2].1);
        assert!(story(&live[1]).iter().any(|l| l.contains("src/main.rs")));
    }
}
