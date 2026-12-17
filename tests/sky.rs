//! `cortex-cli sky` end to end, with a stand-in for OpenSky so it needs no desktop, model or microphone.

#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Output};

fn fake_opensky(root: &Path) {
    std::fs::create_dir_all(root.join("bin")).unwrap();
    std::fs::create_dir_all(root.join("node_modules/koffi")).unwrap();
    std::fs::write(
        root.join("bin/opensky-cli.js"),
        "require('readline').createInterface({input:process.stdin}).on('line',l=>{\
         console.log(JSON.stringify({type:'action',steps:[{action:'type',text:l}]}));\
         console.log(JSON.stringify({type:'done',text:'Done'}))})",
    )
    .unwrap();
}

struct Sandbox {
    data: tempfile::TempDir,
    runtime: tempfile::TempDir,
    opensky: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Sandbox {
        let sandbox = Sandbox { data: tempfile::tempdir().unwrap(), runtime: tempfile::tempdir().unwrap(), opensky: tempfile::tempdir().unwrap() };
        fake_opensky(sandbox.opensky.path());
        sandbox
    }

    fn sky(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_cortex-cli"))
            .arg("sky")
            .args(args)
            .env("CORTEXOS_DATA_HOME", self.data.path())
            .env("TMPDIR", self.runtime.path())
            .env("OPENSKY_DIR", self.opensky.path())
            .output()
            .unwrap()
    }
}

impl Drop for Sandbox {
    /// A failed assertion must not leave a daemon (and its stand-in OpenSky) running.
    fn drop(&mut self) {
        let _ = self.sky(&["stop"]);
    }
}

fn text(output: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))
}

#[test]
fn a_command_runs_in_the_warm_session_and_lands_in_the_record() {
    if !Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success()) {
        return;
    }
    let sandbox = Sandbox::new();
    // The first command starts the session by itself; the typed text must not reach the record.
    let first = sandbox.sky(&["say", "--route", "desktop", "--json", "type", "hunter2"]);
    assert!(first.status.success(), "{}", text(&first));
    let line: serde_json::Value = serde_json::from_slice(first.stdout.split(|b| *b == b'\n').rfind(|l| !l.is_empty()).unwrap()).unwrap();
    assert_eq!(line["route"], "desktop");
    assert_eq!(line["ok"], true);
    assert_eq!(line["actions"][0], "type(12 chars)");

    let second = sandbox.sky(&["say", "--route", "desktop", "--json", "scroll"]);
    assert!(second.status.success(), "{}", text(&second));

    let status = text(&sandbox.sky(&["status"]));
    assert!(status.contains("running"), "{status}");
    assert!(status.contains("2 requests"), "both commands went through one session: {status}");

    let log = text(&sandbox.sky(&["log"]));
    assert!(log.contains("type (7 chars)") && log.contains("scroll"), "{log}");
    assert!(!log.contains("hunter2"), "typed text is never stored: {log}");

    let dry = sandbox.sky(&["say", "--dry-run", "--route", "task", "fix", "the", "build"]);
    assert!(text(&dry).contains("route    task"), "{}", text(&dry));

    let stopped = text(&sandbox.sky(&["stop"]));
    assert!(stopped.contains("stopped"), "{stopped}");
    assert!(text(&sandbox.sky(&["status"])).contains("stopped"));
}

#[test]
fn nothing_installed_says_how_to_get_opensky() {
    let sandbox = Sandbox::new();
    std::fs::remove_dir_all(sandbox.opensky.path().join("bin")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_cortex-cli"))
        .args(["sky", "say", "--route", "desktop", "scroll"])
        .env("CORTEXOS_DATA_HOME", sandbox.data.path())
        .env("TMPDIR", sandbox.runtime.path())
        .env("OPENSKY_DIR", sandbox.opensky.path())
        .env("HOME", sandbox.data.path())
        .env("PATH", "/usr/bin:/bin")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(text(&output).contains("git clone https://github.com/saadkamal/opensky"), "{}", text(&output));
}
