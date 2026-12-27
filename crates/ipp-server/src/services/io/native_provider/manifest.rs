//! Host-authorized revision manifests and immutable implementation snapshots.

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

pub(super) struct RevisionSnapshot {
    pub library: PathBuf,
    pub input: Arc<Vec<u8>>,
    directory: PathBuf,
}

impl RevisionSnapshot {
    pub(super) fn read(root: &Path, revision: &str) -> Result<Self, String> {
        let text = fs::read_to_string(root.join(format!("{revision}.provider")))
            .map_err(|error| format!("Resource revision {revision} is unavailable: {error}"))?;
        let lines: Vec<_> = text.lines().collect();
        if lines.len() != 2 || lines.iter().any(|line| line.is_empty()) {
            return Err("Provider manifest requires library and input paths on two lines".into());
        }
        let library = root.join(lines[0]);
        let input = Arc::new(fs::read(root.join(lines[1])).map_err(|error| error.to_string())?);
        let file_name = library
            .file_name()
            .ok_or("Provider library has no file name")?;
        let directory = private_directory()?;
        let destination = directory.join(file_name);
        let snapshot = Self {
            library: destination,
            input,
            directory,
        };
        // Snapshot into a unique path: platform loaders must not reuse a handle
        // for the builder's mutable output file. Atomic publication of build
        // output/manifests is the trusted publisher's responsibility.
        let bytes = fs::read(library).map_err(|error| error.to_string())?;
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&snapshot.library)
            .map_err(|error| error.to_string())?;
        file.write_all(&bytes).map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        drop(file);
        Ok(snapshot)
    }
}

impl Drop for RevisionSnapshot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

pub(super) fn valid_revision(revision: &str) -> bool {
    !revision.is_empty()
        && revision
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
}

fn private_directory() -> Result<PathBuf, String> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    for _ in 0..64 {
        let nonce = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("ipp-provider-{}-{nonce}", std::process::id()));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("Cannot allocate a private provider snapshot directory".into())
}
