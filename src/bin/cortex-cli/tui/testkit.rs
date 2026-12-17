//! Test helpers: a real `App` over a throwaway record, a way to feed it the same events a run
//! produces, and a text dump of the screen. `dump_screens` and `bench_frames` are ignored by
//! default: run them with `--ignored --nocapture` to see the screens and the timings.

use super::*;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use cortexos::cortex::models;

pub fn app() -> (App, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let record = Arc::new(Record::open(&dir.path().join("r.db")).unwrap());
    let mut config = Config::default();
    config.setup_done = true;
    config.models = vec![models::custom("opus", "claude", "opus"), models::custom("sonnet", "claude", "sonnet"), models::custom("codex-5", "codex", "gpt-5")];
    config.budget_usd_day = Some(5.0);
    let mut app = App::new(config, record, PathBuf::from("/work/cortexos"), vec![], None);
    app.branch = "main".into();
    app.day_spent = 1.29;
    app.stats_loaded = true;
    app.week = vec![0, 12_000, 40_000, 3_000, 90_000, 21_000, 58_000];
    (app, dir)
}

pub fn dump(app: &App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..height {
        let mut row = String::new();
        for x in 0..width {
            row.push_str(buffer[(x, y)].symbol());
        }
        out.push_str(row.trim_end());
        out.push('\n');
    }
    out
}

pub const ANSWER: &str = "## Result\n\nThe cache was keyed on the **path**, not the content, so a touched file went stale.\n\n- `store::get` now hashes the bytes\n- the old key stays readable for one release\n- 1 new test covers the rename case\n\n```rust\nfn key(bytes: &[u8]) -> u64 {\n    seahash::hash(bytes)\n}\n```\n\n| file | change |\n|---|---|\n| src/store.rs | hash by content |\n| tests/cache.rs | rename case |\n\n> Run `cargo test` to see it pass.\n\n1. read the diff\n2. approve it";

pub fn feed_run(app: &mut App, finish: bool) {
    app.apply_user("fix the stale cache bug in store.rs");
    for event in [
        Event::RunStarted { run: 1, level: Level::Heavy, score: 6, reasons: vec!["multi-file".into(), "needs a test".into()], mode: "balanced".into() },
        Event::Planned { subtasks: vec![("s1".into(), "find where the cache key is built".into(), 2), ("s2".into(), "change the key and add a test".into(), 3)] },
        Event::AgentStarted { agent: "s1".into(), role: "worker".into(), model: "sonnet".into(), level: 2, task: "find".into() },
        Event::Activity { agent: "s1".into(), kind: "read".into(), detail: "src/store.rs".into() },
        Event::Activity { agent: "s1".into(), kind: "search".into(), detail: "cache_key in src/".into() },
        Event::AgentDone { agent: "s1".into(), ok: true, text: "found".into(), tokens_in: 4200, tokens_out: 600, cost: 0.012, millis: 4100, cached: false },
        Event::AgentStarted { agent: "s2".into(), role: "worker".into(), model: "opus".into(), level: 3, task: "change".into() },
        Event::Activity { agent: "s2".into(), kind: "edit".into(), detail: "src/store.rs".into() },
        Event::Activity { agent: "s2".into(), kind: "shell".into(), detail: "cargo test cache".into() },
    ] {
        app.apply(event);
    }
    if finish {
        app.apply(Event::AgentDone { agent: "s2".into(), ok: true, text: "done".into(), tokens_in: 9000, tokens_out: 2200, cost: 0.19, millis: 21_000, cached: false });
        app.apply(Event::Finished { run: 1, ok: true, text: ANSWER.into(), cost: 0.202, baseline: 0.61, tokens: 16_000 });
    }
}

impl App {
    pub fn apply_user(&mut self, text: &str) {
        self.push(Item::User(text.into()));
        self.push(Item::Run(Box::new(Run { started: Instant::now(), ended: None, assessed: None, plan: vec![], agents: vec![], notes: vec![], memory: None, result: None, footer: None, totals: None })));
        self.running = true;
    }
}

fn long_app(runs: usize) -> (App, tempfile::TempDir) {
    let (mut app, dir) = app();
    for i in 0..runs {
        feed_run(&mut app, true);
        app.push(Item::Notice(format!("note {i}")));
        app.push(Item::Text(ANSWER.repeat(2)));
    }
    app.running = false;
    (app, dir)
}

#[test]
#[ignore]
fn dump_screens() {
    let (mut app, _dir) = app();
    app.anim_until = Instant::now();
    println!("=== welcome 100x30\n{}", dump(&app, 100, 30));
    let (mut app, _dir) = app_with_run();
    println!("=== run in progress 110x34\n{}", dump(&app, 110, 34));
    app.running = false;
    for event in [Event::AgentDone { agent: "s2".into(), ok: true, text: "done".into(), tokens_in: 9000, tokens_out: 2200, cost: 0.19, millis: 21_000, cached: false }, Event::Finished { run: 1, ok: true, text: ANSWER.into(), cost: 0.202, baseline: 0.61, tokens: 16_000 }] {
        app.apply(event);
    }
    println!("=== run finished 110x44\n{}", dump(&app, 110, 44));
    app.input.insert_str("/mo");
    app.refresh_popup();
    println!("=== popup 100x30\n{}", dump(&app, 100, 30));
    let (mut wide, _d) = app_with_run();
    wide.dash = Dash::On;
    println!("=== dashboard 150x34\n{}", dump(&wide, 150, 34));
}

fn app_with_run() -> (App, tempfile::TempDir) {
    let (mut app, dir) = app();
    app.anim_until = Instant::now();
    feed_run(&mut app, false);
    (app, dir)
}

#[test]
#[ignore]
fn bench_frames() {
    let (mut app, _dir) = long_app(60);
    app.anim_until = Instant::now();
    let lines = app.transcript(120).len();
    let time = |app: &App, n: u32| {
        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        terminal.draw(|f| app.draw(f)).unwrap();
        let start = Instant::now();
        for _ in 0..n { terminal.draw(|f| app.draw(f)).unwrap(); }
        start.elapsed().as_secs_f64() * 1000.0 / n as f64
    };
    println!("transcript: {} items, {lines} lines", app.items.len());
    println!("frame, long transcript, idle:    {:.3} ms", time(&app, 100));
    app.scroll = 500;
    println!("frame, long transcript, scrolled: {:.3} ms", time(&app, 100));
    app.scroll = 0;
    feed_run(&mut app, false);
    println!("frame, long transcript + live run: {:.3} ms", time(&app, 100));
}

#[test]
fn the_cached_window_matches_a_full_rebuild_and_wraps_once() {
    let (mut app, _dir) = long_app(6);
    app.anim_until = Instant::now();
    let width = 90;
    let full = app.transcript(width);
    for (height, scroll) in [(30, 0), (30, 7), (12, 100), (500, 0), (30, 100_000)] {
        let (window, used) = app.visible_lines(width, height, scroll);
        let max = full.len().saturating_sub(height);
        assert_eq!(used, scroll.min(max), "scroll is clamped to the top");
        let end = full.len() - used;
        let expected = &full[end.saturating_sub(height)..end];
        let text = |lines: &[Line]| lines.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect::<String>()).collect::<Vec<_>>();
        assert_eq!(text(&window), text(expected), "height {height} scroll {scroll}");
    }
    let misses = app.cache.borrow().misses;
    assert!(misses > 0);
    app.visible_lines(width, 30, 0);
    app.visible_lines(width, 30, 5);
    assert_eq!(app.cache.borrow().misses, misses, "a second frame at the same width re-wraps nothing");
    app.visible_lines(width + 1, 30, 0);
    assert!(app.cache.borrow().misses > misses, "a new width wraps again");
}

#[test]
fn only_finished_items_are_cached() {
    let (mut app, _dir) = app();
    feed_run(&mut app, false);
    app.visible_lines(80, 30, 0);
    let live = app.cache.borrow().misses;
    app.visible_lines(80, 30, 0);
    let again = app.cache.borrow().misses;
    assert_eq!(again, live, "the user line is cached after the first frame");
    let run_index = app.items.len() - 1;
    assert!(app.cache.borrow().lines.get(run_index).is_none_or(Option::is_none), "the live run is rebuilt every frame");
    app.apply(Event::AgentDone { agent: "s2".into(), ok: true, text: "done".into(), tokens_in: 1, tokens_out: 1, cost: 0.0, millis: 1, cached: false });
    app.apply(Event::Finished { run: 1, ok: true, text: "all done".into(), cost: 0.0, baseline: 0.0, tokens: 2 });
    app.visible_lines(80, 30, 0);
    let done = app.cache.borrow().misses;
    app.visible_lines(80, 30, 0);
    assert_eq!(app.cache.borrow().misses, done, "once finished it is cached too");
}

#[test]
fn finished_agents_collapse_after_three() {
    let (mut app, _dir) = app();
    app.apply_user("many");
    for i in 0..6 {
        let id = format!("s{i}");
        app.apply(Event::AgentStarted { agent: id.clone(), role: "worker".into(), model: "sonnet".into(), level: 2, task: format!("task {i}") });
        app.apply(Event::AgentDone { agent: id, ok: true, text: String::new(), tokens_in: 1000, tokens_out: 0, cost: 0.0, millis: 1, cached: false });
    }
    let shown = dump(&app, 100, 24);
    assert!(shown.contains("4 agents done"), "{shown}");
    assert!(shown.contains("task 5") && shown.contains("task 4") && !shown.contains("task 0"), "{shown}");
    app.verbose = true;
    assert!(dump(&app, 100, 40).contains("task 0"), "verbose shows every agent");
}

#[test]
fn every_screen_fits_in_small_and_large_windows() {
    for (w, h) in [(40, 12), (60, 20), (100, 30), (180, 50)] {
        let (mut app, _dir) = app();
        feed_run(&mut app, true);
        app.input.insert_str("a long prompt that wraps around the edge of a small window ".repeat(3).as_str());
        for screen in [dump(&app, w, h), { app.running = true; dump(&app, w, h) }] {
            assert!(screen.lines().count() <= h as usize);
            assert!(screen.lines().all(|l| l.chars().count() <= w as usize), "{w}x{h}");
        }
    }
}

#[test]
fn mono_theme_draws_without_colour_or_tint() {
    let (mut app, _dir) = app();
    app.theme = Theme::mono();
    feed_run(&mut app, true);
    let mut terminal = Terminal::new(TestBackend::new(100, 40)).unwrap();
    terminal.draw(|f| app.draw(f)).unwrap();
    let buffer = terminal.backend().buffer();
    for cell in buffer.content() {
        assert!(matches!(cell.bg, Color::Reset) && !matches!(cell.fg, Color::Rgb(..)), "{cell:?}");
    }
}

#[test]
fn long_keys_wide_text_and_tiny_windows_do_not_panic_or_overflow() {
    for (w, h) in [(20, 5), (12, 4), (10, 3), (24, 10), (40, 12)] {
        let (mut app, _dir) = app();
        app.table("t", vec![("a-very-long-key-name-that-goes-on-and-on-forever".into(), "日本語日本語日本語 😀😀😀 value value".into())]);
        app.items.push(Item::Shell { cmd: "echo 日本語日本語日本語日本語😀😀😀😀 abc".into(), out: "日本語".repeat(30), running: false });
        feed_run(&mut app, true);
        let screen = dump(&app, w, h);
        assert!(screen.lines().count() <= h as usize, "{w}x{h}");
        assert!(screen.lines().all(|l| unicode_width::UnicodeWidthStr::width(l) <= w as usize), "{w}x{h}:\n{screen}");
    }
}
