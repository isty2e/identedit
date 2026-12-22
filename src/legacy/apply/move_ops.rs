use std::collections::{BTreeMap, BTreeSet};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::ffi::CString;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::legacy::changeset::{ChangeOp, FileChange, FileMoveOperationRef};
use crate::legacy::error::IdenteditError;
use crate::legacy::hash::ContentHash;

use super::io::{ApplyFileLock, ApplyGuardState, ApplyTarget, acquire_apply_lock};

#[derive(Debug, Clone)]
pub(super) struct NormalizedMoveEdge {
    source: PathBuf,
    destination: PathBuf,
    expected_file_hash: ContentHash,
}

pub(super) fn validate_move_operation_constraints(
    changesets: &[FileChange],
) -> Result<Vec<NormalizedMoveEdge>, IdenteditError> {
    let mut moves = Vec::new();
    for change in changesets {
        if let Some(operation) = validate_file_move_operation_constraints(change)? {
            moves.push((&change.file, operation));
        }
    }

    let mut edges = Vec::with_capacity(moves.len());
    for (source, operation) in moves {
        edges.push(NormalizedMoveEdge {
            source: normalize_move_source_path(source)?,
            destination: normalize_move_destination_path(operation.destination)?,
            expected_file_hash: operation.expected_file_hash.clone(),
        });
    }
    move_execution_order(&edges)
}

fn validate_file_move_operation_constraints(
    changeset: &FileChange,
) -> Result<Option<FileMoveOperationRef<'_>>, IdenteditError> {
    let mut moves = changeset
        .operations
        .iter()
        .filter_map(ChangeOp::as_file_move);
    let Some(operation) = moves.next() else {
        return Ok(None);
    };
    if moves.next().is_some() {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Only one move operation is allowed per file: '{}'",
                changeset.file.display()
            ),
        });
    }
    if changeset.operations.len() != 1 {
        return Err(IdenteditError::InvalidRequest {
            message: "Move cannot be combined with content-edit operations for the same file"
                .to_string(),
        });
    }
    validate_move_preview(changeset, operation.preview, operation.destination)?;
    changeset.validate_file_hash_conjunction()?;
    Ok(Some(operation))
}

fn validate_move_preview(
    changeset: &FileChange,
    move_preview: &crate::legacy::changeset::MovePreview,
    destination: &Path,
) -> Result<(), IdenteditError> {
    if move_preview.from != changeset.file || move_preview.to != destination {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Move preview mismatch for '{}': expected move.from='{}' and move.to='{}'",
                changeset.file.display(),
                changeset.file.display(),
                destination.display(),
            ),
        });
    }

    Ok(())
}

fn move_execution_order(
    edges: &[NormalizedMoveEdge],
) -> Result<Vec<NormalizedMoveEdge>, IdenteditError> {
    let mut by_source = BTreeMap::new();
    let mut destinations = BTreeMap::new();
    for edge in edges {
        if edge.source == edge.destination {
            return Err(IdenteditError::InvalidRequest {
                message: format!(
                    "Move self-move is not supported: '{}' -> '{}'",
                    edge.source.display(),
                    edge.destination.display()
                ),
            });
        }

        if let Some(previous) = by_source.insert(&edge.source, edge) {
            return Err(IdenteditError::InvalidRequest {
                message: format!(
                    "Duplicate move source path is not supported: '{}' maps to both '{}' and '{}'",
                    edge.source.display(),
                    previous.destination.display(),
                    edge.destination.display()
                ),
            });
        }
        if let Some(previous) = destinations.insert(&edge.destination, &edge.source) {
            return Err(IdenteditError::InvalidRequest {
                message: format!(
                    "Duplicate move destination path is not supported: '{}' is targeted by both '{}' and '{}'",
                    edge.destination.display(),
                    previous.display(),
                    edge.source.display()
                ),
            });
        }
    }
    for edge in by_source.values() {
        if move_path_exists(&edge.destination)? && !by_source.contains_key(&edge.destination) {
            return Err(move_destination_exists_error(&edge.destination));
        }
    }

    // Unique sources and destinations leave only disjoint chains or cycles.
    // Choose the least ready path first, then reverse to move into vacancies.
    let mut ready: BTreeSet<_> = by_source
        .keys()
        .copied()
        .filter(|source| !destinations.contains_key(source))
        .collect();
    let mut order = Vec::with_capacity(edges.len());
    while let Some(source) = ready.pop_first() {
        let edge = by_source[source];
        if by_source.contains_key(&edge.destination) {
            ready.insert(&edge.destination);
        }
        order.push(edge.clone());
    }
    if order.len() != edges.len() {
        return Err(IdenteditError::InvalidRequest {
            message: "Move graph contains a cycle; move operations must form an acyclic chain"
                .to_string(),
        });
    }
    order.reverse();
    Ok(order)
}

fn normalize_move_source_path(path: &Path) -> Result<PathBuf, IdenteditError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| IdenteditError::io(path, error))?;
    if metadata.is_symlink() {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Refusing to move through symbolic link '{}'; name the file to move directly",
                path.display()
            ),
        });
    }

    fs::canonicalize(path).map_err(|error| IdenteditError::io(path, error))
}

fn normalize_move_destination_path(path: &Path) -> Result<PathBuf, IdenteditError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_symlink() => Err(move_destination_exists_error(path)),
        Ok(_) => fs::canonicalize(path).map_err(|error| IdenteditError::io(path, error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let absolute = if path.is_absolute() {
                path.to_path_buf()
            } else {
                std::env::current_dir()
                    .map_err(|current_dir_error| {
                        IdenteditError::io(Path::new("."), current_dir_error)
                    })?
                    .join(path)
            };
            Ok(normalize_lexical_path(&absolute))
        }
        Err(error) => Err(IdenteditError::io(path, error)),
    }
}

fn normalize_lexical_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }

    if normalized.as_os_str().is_empty() {
        path.to_path_buf()
    } else {
        normalized
    }
}

fn move_destination_exists_error(path: &Path) -> IdenteditError {
    IdenteditError::InvalidRequest {
        message: format!("Destination path already exists: '{}'", path.display()),
    }
}

fn move_path_exists(path: &Path) -> Result<bool, IdenteditError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(IdenteditError::io(path, error)),
    }
}

#[derive(Debug)]
pub(super) struct MovePreflightPlan {
    pub(super) source: PathBuf,
    pub(super) destination: PathBuf,
    guard_state: ApplyGuardState,
    lock_guard: ApplyFileLock,
}

pub(super) fn preflight_move_plans(
    execution_order: Vec<NormalizedMoveEdge>,
) -> Result<Vec<MovePreflightPlan>, IdenteditError> {
    let mut lock_order: Vec<_> = execution_order.into_iter().enumerate().collect();
    lock_order.sort_unstable_by(|(_, a), (_, b)| a.source.cmp(&b.source));

    let mut plans = BTreeMap::new();
    for (position, edge) in lock_order {
        let lock_guard = acquire_apply_lock(&edge.source)?;
        let original = lock_guard.read_original(ApplyTarget::direct(&edge.source))?;
        let guard_state = ApplyGuardState::new(&original.bytes, original.fingerprint);
        if guard_state.source_hash != edge.expected_file_hash {
            return Err(IdenteditError::FilePreconditionFailed {
                path: edge.source.display().to_string(),
                expected_hash: edge.expected_file_hash.to_string(),
                actual_hash: guard_state.source_hash.to_string(),
            });
        }
        plans.insert(
            position,
            MovePreflightPlan {
                source: edge.source,
                destination: edge.destination,
                guard_state,
                lock_guard,
            },
        );
    }
    Ok(plans.into_values().collect())
}

pub(super) fn commit_move_plans(
    plans: &[MovePreflightPlan],
    mut after_verify: impl FnMut() -> Result<(), IdenteditError>,
    mut rename: impl FnMut(&Path, &Path) -> io::Result<()>,
    mut sync: impl FnMut(&Path) -> Result<(), IdenteditError>,
) -> Result<(), (IdenteditError, &[MovePreflightPlan])> {
    let mut installed = 0;
    let result = (|| {
        for plan in plans {
            plan.guard_state
                .verify_locked(&plan.source, &plan.lock_guard)?;
            after_verify()?;
            if move_path_exists(&plan.destination)? {
                return Err(move_destination_exists_error(&plan.destination));
            }
            rename(&plan.source, &plan.destination).map_err(|error| {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    move_destination_exists_error(&plan.destination)
                } else {
                    IdenteditError::io(&plan.source, error)
                }
            })?;
            installed += 1;
            sync(&plan.source)?;
            sync(&plan.destination)?;
        }
        Ok(())
    })();
    result.map_err(|error| (error, &plans[..installed]))
}

#[cfg(target_os = "linux")]
pub(super) fn rename_file_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    let source = path_to_c_string(source)?;
    let destination = path_to_c_string(destination)?;
    // SAFETY: both pointers reference live, NUL-terminated path buffers for the duration
    // of the syscall, and renameat2 does not retain either pointer.
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            destination.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(target_os = "macos")]
pub(super) fn rename_file_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    let source = path_to_c_string(source)?;
    let destination = path_to_c_string(destination)?;
    // SAFETY: both pointers reference live, NUL-terminated path buffers for the duration
    // of the call, and renamex_np does not retain either pointer.
    let result =
        unsafe { libc::renamex_np(source.as_ptr(), destination.as_ptr(), libc::RENAME_EXCL) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn path_to_c_string(path: &Path) -> io::Result<CString> {
    use std::os::unix::ffi::OsStrExt;

    CString::new(path.as_os_str().as_bytes()).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Path contains an interior NUL byte: '{}'", path.display()),
        )
    })
}

#[cfg(windows)]
pub(super) fn rename_file_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};

    let source = path_to_windows_wide(source)?;
    let destination = path_to_windows_wide(destination)?;
    // Omitting MOVEFILE_REPLACE_EXISTING makes destination creation an atomic failure.
    // SAFETY: both pointers reference live, NUL-terminated UTF-16 buffers for the call.
    let result = unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_WRITE_THROUGH,
        )
    };
    if result != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
fn path_to_windows_wide(path: &Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;

    const LEGACY_MAX_PATH: usize = 248;
    const VERBATIM_PREFIX: &[u16] = &[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    const NT_PREFIX: &[u16] = &[b'\\' as u16, b'?' as u16, b'?' as u16, b'\\' as u16];
    const DEVICE_PREFIX: &[u16] = &[b'\\' as u16, b'\\' as u16, b'.' as u16, b'\\' as u16];
    const UNC_PREFIX: &[u16] = &[
        b'\\' as u16,
        b'\\' as u16,
        b'?' as u16,
        b'\\' as u16,
        b'U' as u16,
        b'N' as u16,
        b'C' as u16,
        b'\\' as u16,
    ];
    const UNC_PATH_PREFIX: &[u16] = &[b'\\' as u16, b'\\' as u16];

    let absolute = std::path::absolute(path)?;
    let mut encoded = absolute.as_os_str().encode_wide().collect::<Vec<_>>();
    if encoded.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Path contains an interior NUL byte: '{}'", path.display()),
        ));
    }

    if encoded.len() + 1 >= LEGACY_MAX_PATH
        && !encoded.starts_with(VERBATIM_PREFIX)
        && !encoded.starts_with(NT_PREFIX)
    {
        if encoded.starts_with(DEVICE_PREFIX) {
            encoded.splice(..DEVICE_PREFIX.len(), VERBATIM_PREFIX.iter().copied());
        } else if encoded.starts_with(UNC_PATH_PREFIX) {
            encoded.splice(..UNC_PATH_PREFIX.len(), UNC_PREFIX.iter().copied());
        } else {
            encoded.splice(..0, VERBATIM_PREFIX.iter().copied());
        }
    }

    encoded.push(0);
    Ok(encoded)
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos", windows)))]
mod rename_no_replace_tests {
    use std::fs;

    use tempfile::tempdir;

    use super::rename_file_no_replace;

    #[test]
    fn rename_file_no_replace_moves_to_missing_destination() {
        let workspace = tempdir().expect("tempdir should be created");
        let source = workspace.path().join("source.txt");
        let destination = workspace.path().join("destination.txt");
        fs::write(&source, "source").expect("source should be written");

        rename_file_no_replace(&source, &destination).expect("move should succeed");

        assert!(!source.exists());
        assert_eq!(
            fs::read_to_string(&destination).expect("destination should be readable"),
            "source"
        );
    }

    #[test]
    fn rename_file_no_replace_preserves_existing_destination() {
        let workspace = tempdir().expect("tempdir should be created");
        let source = workspace.path().join("source.txt");
        let destination = workspace.path().join("destination.txt");
        fs::write(&source, "source").expect("source should be written");
        fs::write(&destination, "destination").expect("destination should be written");

        rename_file_no_replace(&source, &destination)
            .expect_err("existing destination must make the move fail");

        assert_eq!(
            fs::read_to_string(&source).expect("source should remain readable"),
            "source"
        );
        assert_eq!(
            fs::read_to_string(&destination).expect("destination should remain readable"),
            "destination"
        );
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(super) fn rename_file_no_replace(_source: &Path, _destination: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "atomic no-replace file moves are unsupported on this platform",
    ))
}

pub(super) fn rollback_committed_moves(
    installed: &[MovePreflightPlan],
) -> Result<(), IdenteditError> {
    for plan in installed.iter().rev() {
        plan.guard_state
            .verify_locked(&plan.destination, &plan.lock_guard)?;
        if move_path_exists(&plan.source)? {
            return Err(IdenteditError::InvalidRequest {
                message: format!(
                    "Move rollback source path already exists: '{}'",
                    plan.source.display()
                ),
            });
        }
        rename_file_no_replace(&plan.destination, &plan.source).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                IdenteditError::InvalidRequest {
                    message: format!(
                        "Move rollback source path already exists: '{}'",
                        plan.source.display()
                    ),
                }
            } else {
                IdenteditError::io(&plan.destination, error)
            }
        })?;
        super::io::sync_parent_directory(&plan.source)?;
        super::io::sync_parent_directory(&plan.destination)?;
    }

    Ok(())
}

#[cfg(all(test, unix))]
mod endpoint_tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use tempfile::tempdir;

    use super::{IdenteditError, normalize_move_destination_path, normalize_move_source_path};

    #[test]
    fn move_endpoint_normalization_rejects_final_links() {
        let workspace = tempdir().unwrap();
        let real_file = workspace.path().join("file.txt");
        fs::write(&real_file, "contents").unwrap();

        for (name, target) in [
            ("file-link.txt", real_file),
            ("dangling-link.txt", workspace.path().join("missing.txt")),
        ] {
            let link = workspace.path().join(name);
            symlink(target, &link).unwrap();

            for result in [
                normalize_move_source_path(&link),
                normalize_move_destination_path(&link),
            ] {
                assert!(matches!(
                    result,
                    Err(IdenteditError::InvalidRequest { message })
                        if message.contains(link.to_str().unwrap())
                ));
            }
        }
    }

    #[test]
    fn move_source_normalization_preserves_directory_requirement() {
        let workspace = tempdir().unwrap();
        fs::write(workspace.path().join("file.txt"), "contents").unwrap();

        for spelling in ["file.txt/", "file.txt/."] {
            assert!(normalize_move_source_path(&workspace.path().join(spelling)).is_err());
        }
    }
}
