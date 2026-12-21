use crate::legacy::error::IdenteditError;
use crate::legacy::hash::{ContentHash, hash_bytes};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) use identedit_common::file::{ApplyFileLock, ApplyTarget, PathFingerprint};
use identedit_common::file::{LockMode, resolve_parent_directory};

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(super) fn sync_parent_directory(path: &Path) -> Result<(), IdenteditError> {
    Ok(identedit_common::file::sync_parent_directory(path)?)
}

pub(super) fn acquire_apply_lock(path: &Path) -> Result<ApplyFileLock, IdenteditError> {
    let target = ApplyTarget::direct(path);
    target.fingerprint()?;
    Ok(target.lock(LockMode::Exclusive)?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AtomicWritePhase {
    TempWritten,
    TempSynced,
    Renamed,
}

#[derive(Debug)]
pub(super) struct AtomicWriteFailure {
    pub(super) error: Box<IdenteditError>,
    pub(super) installed: Option<PathFingerprint>,
}

impl From<IdenteditError> for AtomicWriteFailure {
    fn from(error: IdenteditError) -> Self {
        Self {
            error: Box::new(error),
            installed: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ApplyGuardState {
    path_fingerprint: PathFingerprint,
    pub(super) source_hash: ContentHash,
}

impl ApplyGuardState {
    pub(super) fn new(bytes: &[u8], path_fingerprint: PathFingerprint) -> Self {
        Self {
            path_fingerprint,
            source_hash: hash_bytes(bytes),
        }
    }

    pub(super) fn verify_locked(
        &self,
        path: &Path,
        lock: &ApplyFileLock,
    ) -> Result<(), IdenteditError> {
        let original = lock.read_original(ApplyTarget::direct(path))?;
        self.path_fingerprint.verify(path, original.fingerprint)?;
        let current = hash_bytes(&original.bytes);
        if current != self.source_hash {
            return Err(IdenteditError::FilePreconditionFailed {
                path: path.display().to_string(),
                expected_hash: self.source_hash.to_string(),
                actual_hash: current.to_string(),
            });
        }
        Ok(())
    }
}

pub(super) fn write_text_atomically(
    target: ApplyTarget<'_>,
    contents: &str,
    restore_permissions: Option<&fs::Permissions>,
    mut phase_hook: impl FnMut(AtomicWritePhase) -> std::io::Result<()>,
    verify: impl FnOnce() -> Result<(), IdenteditError>,
    rename_file: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<PathFingerprint, AtomicWriteFailure> {
    let ApplyTarget { path, operand } = target;
    let permissions = match restore_permissions {
        Some(original) => original.clone(),
        None => fs::metadata(path)
            .map_err(|e| IdenteditError::io(operand, e))?
            .permissions(),
    };
    let (temp_path, mut temp_file) = create_temp_file_adjacent(path)?;

    let staged = (|| -> Result<PathFingerprint, IdenteditError> {
        temp_file
            .write_all(contents.as_bytes())
            .map_err(|error| IdenteditError::io(&temp_path, error))?;
        phase_hook(AtomicWritePhase::TempWritten)
            .map_err(|error| IdenteditError::io(operand, error))?;

        temp_file
            .set_permissions(permissions)
            .map_err(|error| IdenteditError::io(&temp_path, error))?;
        temp_file
            .sync_all()
            .map_err(|error| IdenteditError::io(&temp_path, error))?;
        phase_hook(AtomicWritePhase::TempSynced)
            .map_err(|error| IdenteditError::io(operand, error))?;

        drop(temp_file);
        let rollback_guard = ApplyTarget::direct(&temp_path).fingerprint()?;

        verify()?;
        rename_file(&temp_path, path).map_err(|error| IdenteditError::io(operand, error))?;
        Ok(rollback_guard)
    })();

    let installed = staged.inspect_err(|_| {
        let _ = fs::remove_file(&temp_path);
    })?;
    if let Err(error) = phase_hook(AtomicWritePhase::Renamed)
        .map_err(|error| IdenteditError::io(operand, error))
        .and_then(|()| sync_parent_directory(path))
    {
        return Err(AtomicWriteFailure {
            error: Box::new(error),
            installed: Some(installed),
        });
    }
    Ok(installed)
}

fn create_temp_file_adjacent(path: &Path) -> Result<(PathBuf, File), IdenteditError> {
    let parent = resolve_parent_directory(path);
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("identedit-target");

    for _ in 0..64 {
        let counter = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let temp_name = format!(".{file_name}.identedit-tmp-{nanos}-{counter}");
        let temp_path = parent.join(temp_name);

        match OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp_path)
        {
            Ok(file) => return Ok((temp_path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(IdenteditError::io(&temp_path, error)),
        }
    }

    Err(IdenteditError::InvalidRequest {
        message: format!(
            "Failed to allocate an adjacent temporary file for '{}'",
            path.display()
        ),
    })
}
