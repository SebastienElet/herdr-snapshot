use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::herdr::MAX_BYTES;
use crate::snapshot::{Snapshot, valid_session};

#[derive(Debug)]
pub struct Store {
    path: PathBuf,
    session: String,
    previous: Option<Snapshot>,
    _lock: File,
}

impl Store {
    pub fn open(path: &Path, session: &str) -> Result<Self, String> {
        if !valid_session(session) || path.file_name().is_none() {
            return Err("invalid state path or session".into());
        }
        let parent = parent(path);
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(parent)
            .map_err(|_| "cannot create state directory")?;
        let mut lock_path = path.as_os_str().to_os_string();
        lock_path.push(".lock");
        let lock_path = Path::new(&lock_path);
        regular_or_missing(lock_path)?;
        let mut options = OpenOptions::new();
        options.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let lock = options
            .open(lock_path)
            .map_err(|_| "cannot open state lock")?;
        lock.try_lock()
            .map_err(|_| "state is locked or locking is unavailable")?;
        regular_or_missing(path)?;
        let previous = match File::open(path) {
            Ok(file) => {
                let mut bytes = Vec::new();
                file.take(MAX_BYTES + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| "cannot read previous snapshot")?;
                if bytes.len() as u64 > MAX_BYTES {
                    return Err("previous snapshot exceeds size limit".into());
                }
                let snapshot: Snapshot = serde_json::from_slice(&bytes)
                    .map_err(|_| "invalid previous snapshot; move it aside to reinitialize")?;
                snapshot.validate()?;
                if snapshot.session != session {
                    return Err("state file belongs to another session".into());
                }
                Some(snapshot)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err("cannot read previous snapshot".into()),
        };
        Ok(Self {
            path: path.into(),
            session: session.into(),
            previous,
            _lock: lock,
        })
    }

    pub fn previous(&self) -> Option<&Snapshot> {
        self.previous.as_ref()
    }

    pub fn save(&self, snapshot: &Snapshot) -> Result<(), String> {
        snapshot.validate()?;
        if snapshot.session != self.session {
            return Err("state file belongs to another session".into());
        }
        let mut bytes = serde_json::to_vec(snapshot).map_err(|_| "cannot encode snapshot")?;
        bytes.push(b'\n');
        if bytes.len() as u64 > MAX_BYTES {
            return Err("snapshot exceeds size limit".into());
        }
        let mut temporary = tempfile::NamedTempFile::new_in(parent(&self.path))
            .map_err(|_| "cannot create temporary snapshot")?;
        temporary
            .write_all(&bytes)
            .map_err(|_| "cannot write snapshot")?;
        temporary
            .as_file()
            .sync_all()
            .map_err(|_| "cannot sync snapshot")?;
        regular_or_missing(&self.path)?;
        temporary
            .persist(&self.path)
            .map_err(|_| "cannot replace snapshot")?;
        Ok(())
    }
}

fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn regular_or_missing(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err("state and lock paths must be regular files".into()),
    }
}
