use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use herdr_snapshot::herdr::{invoke, parse_reachability};

static EXECUTABLE_FIXTURES: Mutex<()> = Mutex::new(());

#[test]
fn distinguishes_observed_unreachable_session_from_invalid_tool_response() {
    assert!(parse_reachability(include_bytes!("fixtures/status.json")).unwrap());
    assert!(parse_reachability(br#"{"server":{"running":true,"compatible":true}}"#).unwrap());
    assert!(!parse_reachability(br#"{"server":{"running":false}}"#).unwrap());
    for input in [
        br#"{"server":{"running":true,"compatible":false}}"#.as_slice(),
        b"{}",
        b"null",
        b"PRIVATE_CONTENT",
    ] {
        assert!(parse_reachability(input).is_err());
    }
}

#[test]
fn missing_executable_is_an_error_without_echoing_path() {
    let _fixture_guard = EXECUTABLE_FIXTURES.lock().unwrap();
    let error = invoke(
        Path::new("/nonexistent/PRIVATE_CONTENT"),
        "default",
        &["status", "--json"],
        Duration::from_secs(1),
    )
    .unwrap_err();
    assert!(!error.contains("PRIVATE_CONTENT"));
    assert!(error.contains("NotFound"));
}

#[cfg(unix)]
fn executable(body: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("herdr");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    (dir, path)
}

#[cfg(unix)]
#[test]
fn forwards_explicit_session_and_read_only_arguments() {
    let _fixture_guard = EXECUTABLE_FIXTURES.lock().unwrap();
    let (_dir, path) = executable("printf '%s\\n' \"$@\"");
    let bytes = invoke(&path, "example", &["pane", "list"], Duration::from_secs(1)).unwrap();
    assert_eq!(bytes, b"--session\nexample\npane\nlist\n");
}

#[cfg(unix)]
#[test]
fn refuses_failure_timeout_and_oversized_output_without_leaking_diagnostics() {
    let _fixture_guard = EXECUTABLE_FIXTURES.lock().unwrap();
    let (_dir, failed) = executable("printf 'PRIVATE_CONTENT' >&2; exit 1");
    assert!(
        !invoke(
            &failed,
            "default",
            &["status", "--json"],
            Duration::from_secs(1)
        )
        .unwrap_err()
        .contains("PRIVATE_CONTENT")
    );
    let (_dir, hung) = executable("while :; do :; done");
    let start = std::time::Instant::now();
    assert!(
        invoke(
            &hung,
            "default",
            &["status", "--json"],
            Duration::from_millis(50)
        )
        .unwrap_err()
        .contains("timeout")
    );
    assert!(start.elapsed() < Duration::from_secs(2));
    let (_dir, oversized) = executable("head -c 9000000 /dev/zero");
    assert!(
        invoke(
            &oversized,
            "default",
            &["pane", "list"],
            Duration::from_secs(2)
        )
        .unwrap_err()
        .contains("limit")
    );
}
