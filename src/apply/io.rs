use std::fs::{self, File, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use fs2::FileExt;

use crate::error::IdenteditError;
use crate::hash::{ContentHash, hash_bytes};

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
pub(super) struct ApplyFileLock {
    file: File,
}

impl Drop for ApplyFileLock {
    fn drop(&mut self) {
        // Close alone can leave a flock held by a child between fork and exec.
        let _ = FileExt::unlock(&self.file);
    }
}

#[derive(Clone, Copy)]
pub(super) struct ApplyTarget<'a> {
    pub(super) path: &'a Path,
    pub(super) operand: &'a Path,
}

#[derive(Clone, Copy)]
pub(super) enum LockMode {
    #[cfg(any(test, feature = "guarded"))]
    Shared,
    Exclusive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AtomicWritePhase {
    TempWritten,
    TempSynced,
    Renamed,
}

#[derive(Debug)]
pub(super) enum AtomicWriteFailure {
    NotCommitted {
        error: Box<IdenteditError>,
    },
    Committed {
        error: Box<IdenteditError>,
        rollback_guard: ApplyGuardState,
    },
}

impl From<IdenteditError> for AtomicWriteFailure {
    fn from(error: IdenteditError) -> Self {
        Self::NotCommitted {
            error: Box::new(error),
        }
    }
}

impl AtomicWriteFailure {
    pub(super) fn into_parts(self) -> (IdenteditError, Option<ApplyGuardState>) {
        match self {
            Self::NotCommitted { error } => (*error, None),
            Self::Committed {
                error,
                rollback_guard,
            } => (*error, Some(rollback_guard)),
        }
    }

    fn into_error(self) -> IdenteditError {
        self.into_parts().0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ApplyGuardState {
    pub(super) path_fingerprint: PathFingerprint,
    pub(super) source_hash: ContentHash,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PathFingerprint {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    length: u64,
    // Rollback deliberately fails closed if a filesystem changes metadata across rename.
    modified_nanos: Option<u128>,
}

pub(super) fn acquire_apply_lock(path: &Path) -> Result<ApplyFileLock, IdenteditError> {
    ApplyTarget::direct(path).lock(LockMode::Exclusive)
}

impl<'a> ApplyTarget<'a> {
    pub(super) fn direct(path: &'a Path) -> Self {
        Self {
            path,
            operand: path,
        }
    }

    pub(super) fn lock(self, mode: LockMode) -> Result<ApplyFileLock, IdenteditError> {
        self.lock_checked(mode, |_| Ok(()))
    }

    pub(super) fn lock_checked(
        self,
        mode: LockMode,
        check: impl FnOnce(&File) -> Result<(), IdenteditError>,
    ) -> Result<ApplyFileLock, IdenteditError> {
        let file = OpenOptions::new()
            .read(true)
            .write(matches!(mode, LockMode::Exclusive))
            .open(self.path)
            .map_err(|e| IdenteditError::io(self.operand, e))?;
        check(&file)?;
        match mode {
            #[cfg(any(test, feature = "guarded"))]
            LockMode::Shared => FileExt::try_lock_shared(&file),
            LockMode::Exclusive => FileExt::try_lock_exclusive(&file),
        }
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::WouldBlock
                || error
                    .raw_os_error()
                    .is_some_and(|code| Some(code) == fs2::lock_contended_error().raw_os_error())
            {
                IdenteditError::ResourceBusy {
                    path: self.operand.display().to_string(),
                }
            } else {
                IdenteditError::io(self.operand, error)
            }
        })?;
        Ok(ApplyFileLock { file })
    }

    fn fingerprint(self) -> Result<PathFingerprint, IdenteditError> {
        let metadata =
            fs::symlink_metadata(self.path).map_err(|e| IdenteditError::io(self.operand, e))?;
        if metadata.file_type().is_symlink() {
            return Err(IdenteditError::InvalidRequest {
                message: format!(
                    "Refusing to apply changes through symbolic link '{}'",
                    self.operand.display()
                ),
            });
        }
        Ok(fingerprint(&metadata))
    }
}

impl ApplyFileLock {
    pub(super) fn read_original(
        &self,
        target: ApplyTarget<'_>,
    ) -> Result<(Vec<u8>, fs::Metadata), IdenteditError> {
        use std::io::{Read, Seek};

        // A second handle cannot read an exclusively locked region on Windows.
        let mut file = &self.file;
        let metadata = file
            .metadata()
            .map_err(|e| IdenteditError::io(target.operand, e))?;
        let mut bytes = Vec::new();
        file.rewind()
            .and_then(|()| file.read_to_end(&mut bytes))
            .map_err(|e| IdenteditError::io(target.operand, e))?;
        if fingerprint(&metadata) != target.fingerprint()? {
            return Err(IdenteditError::PathChanged {
                path: target.operand.display().to_string(),
            });
        }
        Ok((bytes, metadata))
    }
}

pub(super) fn capture_path_fingerprint(path: &Path) -> Result<PathFingerprint, IdenteditError> {
    ApplyTarget::direct(path).fingerprint()
}

pub(super) fn fingerprint(metadata: &fs::Metadata) -> PathFingerprint {
    let modified_nanos = metadata
        .modified()
        .ok()
        .and_then(|timestamp| timestamp.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos());

    PathFingerprint {
        #[cfg(unix)]
        device: metadata.dev(),
        #[cfg(unix)]
        inode: metadata.ino(),
        length: metadata.len(),
        modified_nanos,
    }
}

pub(super) fn capture_apply_guard_state(path: &Path) -> Result<ApplyGuardState, IdenteditError> {
    let path_fingerprint = capture_path_fingerprint(path)?;
    let source_bytes = fs::read(path).map_err(|error| IdenteditError::io(path, error))?;
    Ok(ApplyGuardState {
        path_fingerprint,
        source_hash: hash_bytes(&source_bytes),
    })
}

pub(super) fn verify_apply_guard_state(
    path: &Path,
    expected: &ApplyGuardState,
) -> Result<(), IdenteditError> {
    let current_fingerprint = capture_path_fingerprint(path)?;
    if current_fingerprint != expected.path_fingerprint {
        return Err(IdenteditError::PathChanged {
            path: path.display().to_string(),
        });
    }

    let current_bytes = fs::read(path).map_err(|error| IdenteditError::io(path, error))?;
    let current_hash = hash_bytes(&current_bytes);
    if current_hash != expected.source_hash {
        return Err(IdenteditError::FilePreconditionFailed {
            path: path.display().to_string(),
            expected_hash: expected.source_hash.to_string(),
            actual_hash: current_hash.to_string(),
        });
    }

    Ok(())
}

pub(super) fn write_text_atomically(
    path: &Path,
    contents: &str,
    expected_guard: Option<&ApplyGuardState>,
) -> Result<(), IdenteditError> {
    write_text_atomically_tracked(path, contents, expected_guard)
        .map(|_| ())
        .map_err(AtomicWriteFailure::into_error)
}

pub(super) fn write_text_atomically_tracked(
    path: &Path,
    contents: &str,
    expected_guard: Option<&ApplyGuardState>,
) -> Result<ApplyGuardState, AtomicWriteFailure> {
    write_text_atomically_with_hook_and_guard(path, contents, expected_guard, |_| Ok(()))
}

#[cfg(test)]
pub(super) fn write_text_atomically_with_hook<F>(
    path: &Path,
    contents: &str,
    phase_hook: F,
) -> Result<(), IdenteditError>
where
    F: FnMut(AtomicWritePhase) -> std::io::Result<()>,
{
    write_text_atomically_with_hook_and_guard(path, contents, None, phase_hook)
        .map(|_| ())
        .map_err(AtomicWriteFailure::into_error)
}

#[cfg(test)]
pub(super) fn write_text_atomically_with_hook_and_rename<F, R>(
    path: &Path,
    contents: &str,
    phase_hook: F,
    mut rename_file: R,
) -> Result<(), IdenteditError>
where
    F: FnMut(AtomicWritePhase) -> std::io::Result<()>,
    R: FnMut(&Path, &Path) -> std::io::Result<()>,
{
    write_text_atomically_with_hook_guard_and_rename(
        ApplyTarget::direct(path),
        contents,
        None,
        phase_hook,
        |from, to| rename_file(from, to).map_err(|e| IdenteditError::io(to, e)),
    )
    .map(|_| ())
    .map_err(AtomicWriteFailure::into_error)
}

#[cfg(test)]
pub(super) fn write_text_atomically_tracked_with_hook<F>(
    path: &Path,
    contents: &str,
    expected_guard: Option<&ApplyGuardState>,
    phase_hook: F,
) -> Result<ApplyGuardState, AtomicWriteFailure>
where
    F: FnMut(AtomicWritePhase) -> std::io::Result<()>,
{
    write_text_atomically_with_hook_and_guard(path, contents, expected_guard, phase_hook)
}

fn write_text_atomically_with_hook_and_guard<F>(
    path: &Path,
    contents: &str,
    expected_guard: Option<&ApplyGuardState>,
    phase_hook: F,
) -> Result<ApplyGuardState, AtomicWriteFailure>
where
    F: FnMut(AtomicWritePhase) -> std::io::Result<()>,
{
    write_text_atomically_with_hook_guard_and_rename(
        ApplyTarget::direct(path),
        contents,
        expected_guard,
        phase_hook,
        |from, to| fs::rename(from, to).map_err(|e| IdenteditError::io(to, e)),
    )
}

pub(super) fn write_text_atomically_with_hook_guard_and_rename<F, R>(
    target: ApplyTarget<'_>,
    contents: &str,
    expected_guard: Option<&ApplyGuardState>,
    mut phase_hook: F,
    mut rename_file: R,
) -> Result<ApplyGuardState, AtomicWriteFailure>
where
    F: FnMut(AtomicWritePhase) -> std::io::Result<()>,
    R: FnMut(&Path, &Path) -> Result<(), IdenteditError>,
{
    let ApplyTarget { path, operand } = target;
    let target_permissions = fs::metadata(path)
        .map_err(|error| IdenteditError::io(operand, error))?
        .permissions();
    let (temp_path, mut temp_file) = create_temp_file_adjacent(path)?;
    let mut committed_guard = None;

    let result = (|| -> Result<ApplyGuardState, IdenteditError> {
        temp_file
            .write_all(contents.as_bytes())
            .map_err(|error| IdenteditError::io(&temp_path, error))?;
        phase_hook(AtomicWritePhase::TempWritten)
            .map_err(|error| IdenteditError::io(operand, error))?;

        temp_file
            .sync_all()
            .map_err(|error| IdenteditError::io(&temp_path, error))?;
        phase_hook(AtomicWritePhase::TempSynced)
            .map_err(|error| IdenteditError::io(operand, error))?;

        if let Some(guard_state) = expected_guard {
            verify_apply_guard_state(path, guard_state)?;
        }

        fs::set_permissions(&temp_path, target_permissions.clone())
            .map_err(|error| IdenteditError::io(&temp_path, error))?;
        let rollback_guard = ApplyGuardState {
            path_fingerprint: capture_path_fingerprint(&temp_path)?,
            source_hash: hash_bytes(contents.as_bytes()),
        };
        drop(temp_file);

        rename_file(&temp_path, path)?;
        committed_guard = Some(rollback_guard.clone());
        phase_hook(AtomicWritePhase::Renamed)
            .map_err(|error| IdenteditError::io(operand, error))?;

        sync_parent_directory(path)?;
        Ok(rollback_guard)
    })();

    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }

    result.map_err(|error| match committed_guard {
        Some(rollback_guard) => AtomicWriteFailure::Committed {
            error: Box::new(error),
            rollback_guard,
        },
        None => AtomicWriteFailure::NotCommitted {
            error: Box::new(error),
        },
    })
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

fn resolve_parent_directory(path: &Path) -> PathBuf {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

pub(super) fn sync_parent_directory(path: &Path) -> Result<(), IdenteditError> {
    #[cfg(unix)]
    {
        let parent = resolve_parent_directory(path);
        let directory_handle =
            File::open(&parent).map_err(|error| IdenteditError::io(&parent, error))?;
        directory_handle
            .sync_all()
            .map_err(|error| IdenteditError::io(&parent, error))
    }

    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::{ApplyTarget, IdenteditError, LockMode, acquire_apply_lock};

    #[test]
    fn dropping_the_guard_releases_the_lock_even_if_a_descriptor_was_inherited() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let target = ApplyTarget::direct(file.path());
        for mode in [LockMode::Shared, LockMode::Exclusive] {
            let guard = target.lock(mode).unwrap();
            // Like a child between fork and exec, keep the same open file description alive.
            let inherited = guard.file.try_clone().unwrap();
            assert!(matches!(
                acquire_apply_lock(file.path()),
                Err(IdenteditError::ResourceBusy { .. })
            ));

            drop(guard);
            acquire_apply_lock(file.path()).unwrap();
            drop(inherited);
        }
    }
}
