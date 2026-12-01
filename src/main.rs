use std::env;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use herdr_snapshot::herdr::{invoke, parse_reachability};
use herdr_snapshot::snapshot::{Snapshot, compare, parse_lists, valid_session};
use herdr_snapshot::state::Store;

const HELP: &str = "herdr-snapshot — stable, content-free Herdr state changes

Usage: herdr-snapshot [OPTIONS]

  --session NAME     Herdr session (default: default; ignores inherited session)
  --state PATH       Snapshot file (default: user state directory, per session)
  --herdr PATH       Herdr executable (default: herdr from PATH)
  --timeout-ms MS    Timeout per Herdr command (default: 5000; 1..30000)
  --help, -h         Show this help
  --version, -V      Show version

Exit codes: 0 unchanged, 10 changed (JSON diff on stdout), 2 error.
First run is a change. No terminal content, labels or project paths are emitted.
";

struct Options {
    session: String,
    state: PathBuf,
    herdr: PathBuf,
    timeout: Duration,
}

fn options() -> Result<Option<Options>, String> {
    let mut session = "default".to_string();
    let mut state = None;
    let mut herdr = PathBuf::from("herdr");
    let mut timeout_ms = 5000;
    let mut arguments = env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--help" | "-h") => {
                print!("{HELP}");
                return Ok(None);
            }
            Some("--version" | "-V") => {
                println!("herdr-snapshot {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            Some("--session") => {
                session = arguments
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or("--session requires a name")?;
            }
            Some("--state") => {
                state = Some(PathBuf::from(
                    arguments.next().ok_or("--state requires a path")?,
                ));
            }
            Some("--herdr") => {
                herdr = PathBuf::from(arguments.next().ok_or("--herdr requires a path")?);
            }
            Some("--timeout-ms") => {
                timeout_ms = arguments
                    .next()
                    .and_then(|value| value.to_str().and_then(|text| text.parse::<u64>().ok()))
                    .filter(|value| (1..=30000).contains(value))
                    .ok_or("--timeout-ms must be an integer in 1..30000")?;
            }
            _ => return Err("unknown argument; use --help".into()),
        }
    }
    if !valid_session(&session) {
        return Err(
            "session must contain 1..64 ASCII letters, digits, underscores or hyphens".into(),
        );
    }
    let state = match state {
        Some(path) => path,
        None => default_state(&session)?,
    };
    Ok(Some(Options {
        session,
        state,
        herdr,
        timeout: Duration::from_millis(timeout_ms),
    }))
}

fn default_state(session: &str) -> Result<PathBuf, String> {
    let state_root = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    let root = match state_root {
        Some(path) => path,
        None => env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or("set HOME, XDG_STATE_HOME or --state")?
            .join(".local/state"),
    };
    Ok(root.join("herdr-snapshot").join(format!("{session}.json")))
}

fn run() -> Result<u8, String> {
    let Some(options) = options()? else {
        return Ok(0);
    };
    let store = Store::open(&options.state, &options.session)?;
    let status = invoke(
        &options.herdr,
        &options.session,
        &["status", "--json"],
        options.timeout,
    )?;
    let next = if parse_reachability(&status)? {
        let workspaces = invoke(
            &options.herdr,
            &options.session,
            &["workspace", "list"],
            options.timeout,
        )?;
        let tabs = invoke(
            &options.herdr,
            &options.session,
            &["tab", "list"],
            options.timeout,
        )?;
        let panes = invoke(
            &options.herdr,
            &options.session,
            &["pane", "list"],
            options.timeout,
        )?;
        parse_lists(&options.session, &workspaces, &tabs, &panes)?
    } else {
        let mut offline = store.previous().cloned().unwrap_or(Snapshot {
            schema_version: 1,
            session: options.session,
            reachable: false,
            entities: vec![],
        });
        offline.reachable = false;
        offline
    };
    let Some(diff) = compare(store.previous(), &next) else {
        return Ok(0);
    };
    let mut bytes = serde_json::to_vec(&diff).map_err(|_| "cannot encode diff")?;
    bytes.push(b'\n');
    store.save(&next)?;
    let mut stdout = std::io::stdout().lock();
    stdout
        .write_all(&bytes)
        .and_then(|()| stdout.flush())
        .map_err(|_| "cannot write diff to stdout; snapshot already saved")?;
    Ok(10)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("herdr-snapshot: {error}");
            ExitCode::from(2)
        }
    }
}
