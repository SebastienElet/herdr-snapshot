use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;

pub const MAX_BYTES: u64 = 8 * 1024 * 1024;

struct RunningChild(Child);

impl Drop for RunningChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn invoke(
    executable: &Path,
    session: &str,
    arguments: &[&str],
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    let mut output = tempfile::tempfile().map_err(|_| "cannot capture Herdr response")?;
    let writer = output
        .try_clone()
        .map_err(|_| "cannot capture Herdr response")?;
    let child = Command::new(executable)
        .args(["--session", session])
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(writer)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("cannot start Herdr executable ({:?})", error.kind()))?;
    let mut child = RunningChild(child);
    let start = Instant::now();
    loop {
        if output
            .metadata()
            .map_err(|_| "cannot inspect Herdr response")?
            .len()
            > MAX_BYTES
        {
            return Err("Herdr response exceeds size limit".into());
        }
        if let Some(status) = child.0.try_wait().map_err(|_| "cannot wait for Herdr")? {
            if !status.success() {
                return Err("Herdr command failed".into());
            }
            break;
        }
        if start.elapsed() >= timeout {
            return Err("Herdr command timeout".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    output
        .seek(SeekFrom::Start(0))
        .map_err(|_| "cannot read Herdr response")?;
    let mut bytes = Vec::new();
    output
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read Herdr response")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("Herdr response exceeds size limit".into());
    }
    Ok(bytes)
}

#[derive(Deserialize)]
struct Status {
    server: Server,
}

#[derive(Deserialize)]
struct Server {
    running: bool,
    compatible: Option<bool>,
}

pub fn parse_reachability(bytes: &[u8]) -> Result<bool, String> {
    let status: Status =
        serde_json::from_slice(bytes).map_err(|_| "invalid Herdr status response")?;
    if status.server.running && status.server.compatible != Some(true) {
        return Err("incompatible Herdr server".into());
    }
    Ok(status.server.running)
}
