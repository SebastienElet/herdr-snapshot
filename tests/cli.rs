#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Output};
use std::sync::{Mutex, MutexGuard};

use serde_json::{Value, json};

static EXECUTABLE_FIXTURES: Mutex<()> = Mutex::new(());

struct Scenario {
    directory: tempfile::TempDir,
    _fixture_guard: MutexGuard<'static, ()>,
}

impl Scenario {
    fn new() -> Self {
        let fixture_guard = EXECUTABLE_FIXTURES.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            (
                "workspace-list.json",
                include_bytes!("fixtures/workspace-list.json").as_slice(),
            ),
            (
                "tab-list.json",
                include_bytes!("fixtures/tab-list.json").as_slice(),
            ),
            (
                "pane-list.json",
                include_bytes!("fixtures/pane-list.json").as_slice(),
            ),
            (
                "status.json",
                br#"{"server":{"running":true,"compatible":true}}"#.as_slice(),
            ),
        ] {
            fs::write(directory.path().join(name), bytes).unwrap();
        }
        let executable = directory.path().join("herdr");
        fs::write(
            &executable,
            r#"#!/bin/sh
root=${0%/*}
printf '%s\n' "$*" >> "$root/trace"
[ "$1" = '--session' ] || exit 2
if [ -f "$root/fail" ]; then
    printf 'PRIVATE_CONTENT /private/project' >&2
    exit 1
fi
case "$3 $4" in
    'status --json') cat "$root/status.json" ;;
    'workspace list'|'tab list'|'pane list') cat "$root/$3-$4.json" ;;
    *) exit 2 ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(executable, fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            directory,
            _fixture_guard: fixture_guard,
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_herdr-snapshot"));
        command
            .current_dir(self.directory.path())
            .env("XDG_STATE_HOME", self.directory.path().join("state"))
            .env("HERDR_SESSION", "inherited-session")
            .arg("--herdr")
            .arg(self.directory.path().join("herdr"));
        command
    }

    fn run(&self) -> Output {
        self.command().output().unwrap()
    }

    fn state(&self) -> std::path::PathBuf {
        self.directory
            .path()
            .join("state/herdr-snapshot/default.json")
    }
}

fn assert_code(output: &Output, code: i32) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn first_run_changes_second_run_is_silent_then_reports_signal_and_removal() {
    let scenario = Scenario::new();
    let initial = scenario.run();
    assert_code(&initial, 10);
    let diff: Value = serde_json::from_slice(&initial.stdout).unwrap();
    assert_eq!(diff["initial"], true);
    assert_eq!(diff["added"].as_array().unwrap().len(), 6);
    let before = fs::read(scenario.state()).unwrap();
    let unchanged = scenario.run();
    assert_code(&unchanged, 0);
    assert!(unchanged.stdout.is_empty());
    assert!(unchanged.stderr.is_empty());
    assert_eq!(fs::read(scenario.state()).unwrap(), before);
    let path = scenario.directory.path().join("pane-list.json");
    let mut panes: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    panes["result"]["panes"][0]["agent_status"] = json!("blocked");
    panes["result"]["panes"][0]["terminal_title"] = json!("PRIVATE_CONTENT /private/project");
    fs::write(&path, serde_json::to_vec(&panes).unwrap()).unwrap();
    let changed = scenario.run();
    assert_code(&changed, 10);
    let diff: Value = serde_json::from_slice(&changed.stdout).unwrap();
    assert_eq!(diff["transitions"][0]["after"]["agent_status"], "blocked");
    assert!(
        !String::from_utf8(changed.stdout)
            .unwrap()
            .contains("PRIVATE_CONTENT")
    );
    assert!(
        !fs::read_to_string(scenario.state())
            .unwrap()
            .contains("PRIVATE_CONTENT")
    );
    panes["result"]["panes"].as_array_mut().unwrap().pop();
    fs::write(&path, serde_json::to_vec(&panes).unwrap()).unwrap();
    let removed = scenario.run();
    assert_code(&removed, 10);
    let diff: Value = serde_json::from_slice(&removed.stdout).unwrap();
    assert_eq!(diff["removed"][0]["pane_id"], "w2:p1");
    let trace = fs::read_to_string(scenario.directory.path().join("trace")).unwrap();
    assert!(trace.lines().all(|line| {
        [
            "--session default status --json",
            "--session default workspace list",
            "--session default tab list",
            "--session default pane list",
        ]
        .contains(&line)
    }));
}

#[test]
fn unreachable_is_a_change_retains_last_known_topology_and_recovers() {
    let scenario = Scenario::new();
    assert_code(&scenario.run(), 10);
    fs::write(
        scenario.directory.path().join("status.json"),
        br#"{"server":{"running":false}}"#,
    )
    .unwrap();
    let offline = scenario.run();
    assert_code(&offline, 10);
    let diff: Value = serde_json::from_slice(&offline.stdout).unwrap();
    assert_eq!(diff["reachability"], json!({"before":true,"after":false}));
    assert!(diff["removed"].as_array().unwrap().is_empty());
    assert_code(&scenario.run(), 0);
    fs::write(
        scenario.directory.path().join("status.json"),
        br#"{"server":{"running":true,"compatible":true}}"#,
    )
    .unwrap();
    assert_code(&scenario.run(), 10);
}

#[test]
fn tool_protocol_and_storage_errors_preserve_last_snapshot_and_stdout_is_empty() {
    for failure in ["command", "protocol", "state", "directory"] {
        let scenario = Scenario::new();
        assert_code(&scenario.run(), 10);
        let before = fs::read(scenario.state()).unwrap();
        match failure {
            "command" => fs::write(scenario.directory.path().join("fail"), b"").unwrap(),
            "protocol" => fs::write(
                scenario.directory.path().join("pane-list.json"),
                b"PRIVATE_CONTENT",
            )
            .unwrap(),
            "state" => fs::write(scenario.state(), b"PRIVATE_CONTENT").unwrap(),
            _ => {
                fs::remove_file(scenario.state()).unwrap();
                fs::create_dir(scenario.state()).unwrap();
            }
        }
        let output = scenario.run();
        assert_code(&output, 2);
        assert!(output.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&output.stderr).contains("PRIVATE_CONTENT"));
        if failure == "command" || failure == "protocol" {
            assert_eq!(fs::read(scenario.state()).unwrap(), before);
        }
        if failure == "state" {
            assert_eq!(fs::read(scenario.state()).unwrap(), b"PRIVATE_CONTENT");
        }
    }
}

#[test]
fn explicit_session_and_state_override_defaults_and_invalid_arguments_fail() {
    let scenario = Scenario::new();
    let state = scenario.directory.path().join("custom.json");
    let output = scenario
        .command()
        .arg("--session")
        .arg("example")
        .arg("--state")
        .arg(&state)
        .output()
        .unwrap();
    assert_code(&output, 10);
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(state).unwrap()).unwrap()["session"],
        "example"
    );
    assert!(!scenario.state().exists());
    for args in [
        vec!["--unknown"],
        vec!["--session"],
        vec!["--session", "../private"],
        vec!["--timeout-ms", "0"],
    ] {
        let output = scenario.command().args(args).output().unwrap();
        assert_code(&output, 2);
        assert!(output.stdout.is_empty());
    }
    assert_code(&scenario.command().arg("--help").output().unwrap(), 0);
}

#[test]
fn empty_session_and_initially_unreachable_session_still_initialize_once() {
    for offline in [false, true] {
        let scenario = Scenario::new();
        if offline {
            fs::write(
                scenario.directory.path().join("status.json"),
                br#"{"server":{"running":false}}"#,
            )
            .unwrap();
        } else {
            for field in ["workspaces", "tabs", "panes"] {
                let file = match field {
                    "workspaces" => "workspace-list.json",
                    "tabs" => "tab-list.json",
                    _ => "pane-list.json",
                };
                fs::write(
                    scenario.directory.path().join(file),
                    serde_json::to_vec(&json!({"result": {field: []}})).unwrap(),
                )
                .unwrap();
            }
        }
        let output = scenario.run();
        assert_code(&output, 10);
        let diff: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(diff["initial"], true);
        assert!(diff["added"].as_array().unwrap().is_empty());
        assert_code(&scenario.run(), 0);
    }
}
