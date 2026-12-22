use std::fs;
use std::io;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use tempfile::tempdir;

use super::super::io::{ApplyTarget, AtomicWritePhase, write_text_atomically};
use crate::legacy::error::IdenteditError;

fn assert_only_files(dir: &Path, expected: &[&str]) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    entries.sort();
    assert_eq!(entries, expected);
}

#[test]
fn atomic_write_failure_reports_only_visible_replacements_and_leaves_no_temp_files() {
    use AtomicWritePhase::{Renamed, TempSynced, TempWritten};
    for failure in [None, Some(TempWritten), Some(TempSynced), Some(Renamed)] {
        let dir = tempdir().unwrap();
        let file = dir.path().join("target.txt");
        fs::write(&file, "old").unwrap();
        let result = write_text_atomically(
            ApplyTarget::direct(&file),
            "new",
            None,
            |phase| {
                if Some(phase) == failure {
                    Err(io::Error::other("interrupted"))
                } else {
                    Ok(())
                }
            },
            || Ok(()),
            |from, to| fs::rename(from, to),
        );

        let visible = failure.is_none() || failure == Some(Renamed);
        let guard = match failure {
            None => Some(result.unwrap()),
            Some(_) => {
                let failed = result.unwrap_err();
                assert!(
                    matches!(*failed.error, IdenteditError::Io { source, .. } if source.kind() == io::ErrorKind::Other)
                );
                failed.installed
            }
        };
        assert_eq!(guard.is_some(), visible);
        if let Some(guard) = guard {
            assert_eq!(guard, ApplyTarget::direct(&file).fingerprint().unwrap());
        }
        assert_eq!(
            fs::read_to_string(file).unwrap(),
            if visible { "new" } else { "old" }
        );
        assert_only_files(dir.path(), &["target.txt"]);
    }
}

#[cfg(unix)]
#[test]
fn replacement_preserves_mode_without_reopening_the_staged_file_for_reading() {
    for mode in [0o000, 0o111, 0o444, 0o751] {
        let dir = tempdir().unwrap();
        let file = dir.path().join("target");
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
        write_text_atomically(
            ApplyTarget::direct(&file),
            "",
            None,
            |_| Ok(()),
            || Ok(()),
            |from, to| fs::rename(from, to),
        )
        .unwrap();
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            mode
        );
        assert_eq!(fs::metadata(&file).unwrap().len(), 0);
    }
}

#[cfg(unix)]
#[test]
fn permission_failure_leaves_the_target_untouched() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("target.txt");
    fs::write(&file, "old").unwrap();
    let permissions = fs::metadata(dir.path()).unwrap().permissions();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
    let result = write_text_atomically(
        ApplyTarget::direct(&file),
        "new",
        None,
        |_| Ok(()),
        || Ok(()),
        |from, to| fs::rename(from, to),
    );
    fs::set_permissions(dir.path(), permissions).unwrap();

    assert!(
        matches!(*result.unwrap_err().error, IdenteditError::Io { source, .. } if source.kind() == io::ErrorKind::PermissionDenied)
    );
    assert_eq!(fs::read_to_string(file).unwrap(), "old");
    assert_only_files(dir.path(), &["target.txt"]);
}

#[test]
fn rename_failure_preserves_a_concurrent_directory_and_cleans_the_temp_file() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("target.txt");
    let backup = dir.path().join("backup.txt");
    fs::write(&file, "old").unwrap();
    let failed = write_text_atomically(
        ApplyTarget::direct(&file),
        "new",
        None,
        |_| Ok(()),
        || Ok(()),
        |from, to| {
            fs::rename(to, &backup)?;
            fs::create_dir(to)?;
            fs::rename(from, to)
        },
    )
    .unwrap_err();
    assert!(matches!(*failed.error, IdenteditError::Io { .. }));
    assert!(failed.installed.is_none());
    assert_eq!(fs::read_to_string(backup).unwrap(), "old");
    assert!(file.is_dir());
    assert_only_files(dir.path(), &["backup.txt", "target.txt"]);
}

#[cfg(unix)]
#[test]
fn cross_device_rename_failure_preserves_contents_and_os_error() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("target.txt");
    fs::write(&file, "old").unwrap();
    let failed = write_text_atomically(
        ApplyTarget::direct(&file),
        "new",
        None,
        |_| Ok(()),
        || Ok(()),
        |_, _| Err(io::Error::from_raw_os_error(libc::EXDEV)),
    )
    .unwrap_err();
    assert!(
        matches!(*failed.error, IdenteditError::Io { source, .. } if source.raw_os_error() == Some(libc::EXDEV))
    );
    assert!(failed.installed.is_none());
    assert_eq!(fs::read_to_string(file).unwrap(), "old");
    assert_only_files(dir.path(), &["target.txt"]);
}
