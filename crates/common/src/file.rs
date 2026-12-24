use fs2::FileExt;
use std::fs::{self, File, OpenOptions};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::error::IdenteditError;
use crate::path::PathValue;
#[cfg(windows)]
use crate::windows_file;

#[derive(Debug)]
pub struct ApplyFileLock {
    file: File,
}

impl Drop for ApplyFileLock {
    fn drop(&mut self) {
        // Close alone can leave a flock held by a child between fork and exec.
        let _ = FileExt::unlock(&self.file);
    }
}

#[derive(Clone, Copy)]
pub struct ApplyTarget<'a> {
    pub path: &'a Path,
    pub operand: &'a Path,
}

#[derive(Clone, Copy)]
pub enum LockMode {
    Shared,
    Exclusive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathFingerprint {
    #[cfg(unix)]
    pub device: u64,
    #[cfg(unix)]
    pub inode: u64,
    #[cfg(windows)]
    pub identity: windows_file::FileIdInfo,
    length: u64,
    // Rollback deliberately fails closed if a filesystem changes metadata across rename.
    modified_nanos: Option<u128>,
}

impl<'a> ApplyTarget<'a> {
    pub fn direct(path: &'a Path) -> Self {
        Self {
            path,
            operand: path,
        }
    }

    pub fn lock(self, mode: LockMode) -> Result<ApplyFileLock, IdenteditError> {
        self.lock_checked(mode, |_| Ok(()))
    }

    pub fn lock_checked<E: From<IdenteditError>>(
        self,
        mode: LockMode,
        check: impl FnOnce(&File) -> Result<(), E>,
    ) -> Result<ApplyFileLock, E> {
        let file = OpenOptions::new()
            .read(true)
            .write(matches!(mode, LockMode::Exclusive))
            .open(self.path)
            .map_err(|e| IdenteditError::io(self.operand, e))?;
        check(&file)?;
        match mode {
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
                    path: self.operand.to_owned(),
                }
            } else {
                IdenteditError::io(self.operand, error)
            }
        })?;
        Ok(ApplyFileLock { file })
    }

    pub fn fingerprint(self) -> Result<PathFingerprint, IdenteditError> {
        #[cfg(windows)]
        let file =
            windows_file::open_entry(self.path).map_err(|e| IdenteditError::io(self.operand, e))?;
        #[cfg(windows)]
        let metadata = file.metadata();
        #[cfg(not(windows))]
        let metadata = fs::symlink_metadata(self.path);
        let metadata = metadata.map_err(|e| IdenteditError::io(self.operand, e))?;
        if metadata.file_type().is_symlink() {
            return Err(IdenteditError::InvalidRequest {
                message: format!(
                    "Refusing to apply changes through symbolic link {}",
                    PathValue(self.operand)
                ),
            });
        }
        Ok(fingerprint(
            &metadata,
            #[cfg(windows)]
            windows_file::query_id(&file).map_err(|e| IdenteditError::io(self.operand, e))?,
        ))
    }
}

pub struct LockedOriginal {
    pub bytes: Vec<u8>,
    pub permissions: fs::Permissions,
    pub fingerprint: PathFingerprint,
}

impl ApplyFileLock {
    pub fn hard_link_count(&self) -> std::io::Result<u64> {
        #[cfg(unix)]
        return Ok(self.file.metadata()?.nlink());
        #[cfg(windows)]
        return windows_file::hard_link_count(&self.file);
        #[cfg(not(any(unix, windows)))]
        Err(std::io::ErrorKind::Unsupported.into())
    }

    pub fn read_original(&self, target: ApplyTarget<'_>) -> Result<LockedOriginal, IdenteditError> {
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
        let fingerprint = fingerprint(
            &metadata,
            #[cfg(windows)]
            windows_file::query_id(file).map_err(|e| IdenteditError::io(target.operand, e))?,
        );
        fingerprint.verify(target.operand, target.fingerprint()?)?;
        Ok(LockedOriginal {
            bytes,
            permissions: metadata.permissions(),
            fingerprint,
        })
    }
}

pub fn fingerprint(
    metadata: &fs::Metadata,
    #[cfg(windows)] identity: windows_file::FileIdInfo,
) -> PathFingerprint {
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
        #[cfg(windows)]
        identity,
        length: metadata.len(),
        modified_nanos,
    }
}

impl PathFingerprint {
    pub fn verify(&self, path: &Path, current: Self) -> Result<(), IdenteditError> {
        if current != *self {
            return Err(IdenteditError::PathChanged {
                path: path.to_owned(),
            });
        }
        Ok(())
    }
}

pub fn resolve_parent_directory(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

#[cfg(unix)]
pub fn open_parent_directory(path: &Path) -> Result<File, IdenteditError> {
    let parent = resolve_parent_directory(path);
    File::open(parent).map_err(|error| IdenteditError::io(parent, error))
}

pub fn sync_parent_directory(path: &Path) -> Result<(), IdenteditError> {
    #[cfg(unix)]
    {
        open_parent_directory(path)?
            .sync_all()
            .map_err(|error| IdenteditError::io(resolve_parent_directory(path), error))
    }

    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::{ApplyTarget, IdenteditError, LockMode};

    #[test]
    fn dropping_the_guard_releases_the_lock_even_if_a_descriptor_was_inherited() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let target = ApplyTarget::direct(file.path());
        for mode in [LockMode::Shared, LockMode::Exclusive] {
            let guard = target.lock(mode).unwrap();
            // Like a child between fork and exec, keep the same open file description alive.
            let inherited = guard.file.try_clone().unwrap();
            assert!(matches!(
                target.lock(LockMode::Exclusive),
                Err(IdenteditError::ResourceBusy { .. })
            ));

            drop(guard);
            target.lock(LockMode::Exclusive).unwrap();
            drop(inherited);
        }
    }
}
