use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::invalid;
use crate::checksum::{Checksum, ExpectedHash};
use crate::error::IdenteditError;
use identedit_common::file::resolve_parent_directory;
use identedit_common::path::{PathValue, validate_spelling};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum LiveIdentity {
    #[cfg(unix)]
    Unix(u64, u64),
    #[cfg(any(windows, test))]
    Windows(u64, [u8; 16]),
}

#[cfg(any(windows, test))]
impl LiveIdentity {
    pub(crate) fn windows((volume, id): (u64, [u8; 16])) -> Option<Self> {
        // MS-FSCC §2.1.10: all zeros or all ones mean no unique 128-bit ID.
        (id != [0; 16] && id != [0xff; 16]).then_some(Self::Windows(volume, id))
    }
}

#[derive(Debug, PartialEq, Eq, Hash)]
pub(super) enum DuplicateKey {
    File(LiveIdentity),
    #[cfg(any(not(unix), test))]
    Path(PathBuf),
}

#[cfg(any(windows, test))]
fn windows_duplicate_key(path: &Path, id: (u64, [u8; 16])) -> std::io::Result<DuplicateKey> {
    match LiveIdentity::windows(id) {
        Some(id) => Ok(DuplicateKey::File(id)),
        None => fs::canonicalize(path).map(DuplicateKey::Path),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BaseToken(ExpectedHash);

impl fmt::Display for BaseToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.compact().fmt(f)
    }
}

impl Serialize for BaseToken {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl std::str::FromStr for BaseToken {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let checksum = match value.strip_prefix("v1:") {
            Some(hex) => ExpectedHash::parse_full(hex),
            None => ExpectedHash::parse_compact(value),
        };
        checksum.map(Self).ok_or(
            "Expected 8 hex digits or v1: followed by 64 hex digits. Run identedit read again and use the returned base",
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SourceVersion(blake3::Hash);

impl SourceVersion {
    pub(crate) fn token(self) -> BaseToken {
        BaseToken(ExpectedHash::Compact(Checksum::of(self.0)))
    }

    pub(crate) fn matches(self, expected: BaseToken) -> bool {
        expected.0.matches(self.0)
    }

    pub(crate) fn reference_input(self) -> String {
        format!("v1:{}", self.0)
    }

    pub(crate) fn for_bytes(resolved: &Path, bytes: &[u8]) -> Self {
        let mut hash = blake3::Hasher::new_derive_key("identedit source base v1");
        for part in [resolved.as_os_str().as_encoded_bytes(), bytes] {
            hash.update(&(part.len() as u64).to_le_bytes());
            hash.update(part);
        }
        Self(hash.finalize())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    pub(crate) file: PathValue,
    cwd: Option<OsString>,
    #[serde(with = "native_path")]
    pub(crate) resolved: PathBuf,
}

// A UTF-8 operand can traverse a working directory or a link with a non-UTF-8 target.
mod native_path {
    use super::*;

    pub(super) fn serialize<S: serde::Serializer>(path: &Path, s: S) -> Result<S::Ok, S::Error> {
        path.as_os_str().serialize(s)
    }

    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<PathBuf, D::Error> {
        OsString::deserialize(d).map(PathBuf::from)
    }
}

// Path::components drops interior `.` segments and trailing separators. Inspect
// the original spelling after the Windows prefix, which can contain `.` itself.
fn spelled_segments(path: &Path) -> impl DoubleEndedIterator<Item = &[u8]> {
    let prefix_len = match path.components().next() {
        Some(Component::Prefix(prefix)) => prefix.as_os_str().len(),
        _ => 0,
    };
    path.as_os_str().as_encoded_bytes()[prefix_len..]
        .split(|&b| std::path::is_separator(char::from(b)))
}

fn entry_name(path: &Path) -> Option<&OsStr> {
    let name = path.file_name()?;
    #[cfg(windows)]
    if name.as_encoded_bytes().contains(&b':') {
        // An alternate data stream is not a separate directory entry.
        return None;
    }
    (spelled_segments(path).next_back()? == name.as_encoded_bytes()).then_some(name)
}

pub(super) fn resolve_entry(path: &Path) -> io::Result<PathBuf> {
    let name = entry_name(path)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Expected a file name"))?;
    let parent = resolve_parent_directory(path);

    // Joining to a canonical Windows parent switches to verbatim path semantics.
    // Refuse the split if the whole operand would select a different entry.
    #[cfg(windows)]
    if std::path::absolute(path)?.as_os_str() != std::path::absolute(parent)?.join(name).as_os_str()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Resolving the parent separately changes the Windows file path",
        ));
    }

    // Resolve `..` through directory links without following the final entry.
    Ok(fs::canonicalize(parent)?.join(name))
}

fn validate_location(path: &Path) -> Result<(), IdenteditError> {
    validate_spelling(path.as_os_str()).map_err(invalid)?;
    if !path.is_absolute() || spelled_segments(path).any(|part| matches!(part, b"." | b"..")) {
        return Err(invalid(
            "Expected an absolute location without . or .. in plan",
        ));
    }
    Ok(())
}

impl Binding {
    pub(super) fn validate(&self) -> Result<(), IdenteditError> {
        validate_location(&self.resolved)?;
        if let Some(cwd) = &self.cwd {
            validate_location(Path::new(cwd))?;
        }
        let name = entry_name(&self.file);
        if name.is_none()
            || entry_name(&self.resolved) != name
            || self.file.is_relative() != self.cwd.is_some()
        {
            return Err(invalid("Invalid file binding in plan"));
        }
        Ok(())
    }

    pub(crate) fn version_mismatch(&self) -> IdenteditError {
        IdenteditError::FilePreconditionFailed {
            path: self.file.clone(),
        }
    }

    pub(crate) fn require_single_link(&self, count: io::Result<u64>) -> Result<(), IdenteditError> {
        let source = match count {
            Ok(1) => return Ok(()),
            Ok(0) => io::Error::other(
                "observed 0 links; the file may have been replaced or the count may be unsupported",
            ),
            Ok(count) => {
                return Err(IdenteditError::HardLinked {
                    path: self.file.clone(),
                    count,
                });
            }
            Err(error) => error,
        };
        Err(IdenteditError::LinkCountUnavailable {
            path: self.file.clone(),
            source,
        })
    }

    pub(super) fn check_plan_links(&self) -> Result<(), IdenteditError> {
        #[cfg(windows)]
        let file = identedit_common::windows_file::open_entry(&self.resolved)
            .map_err(|e| IdenteditError::io(&self.file, e))?;
        #[cfg(windows)]
        let metadata = file.metadata();
        #[cfg(not(windows))]
        let metadata = fs::symlink_metadata(&self.resolved);
        let metadata = metadata.map_err(|e| IdenteditError::io(&self.file, e))?;
        if !metadata.is_file() {
            return Err(IdenteditError::changed(&self.file));
        }

        #[cfg(unix)]
        let count = Ok(std::os::unix::fs::MetadataExt::nlink(&metadata));
        #[cfg(windows)]
        let count = identedit_common::windows_file::hard_link_count(&file);
        #[cfg(not(any(unix, windows)))]
        let count = Err(io::ErrorKind::Unsupported.into());
        self.require_single_link(count)
    }

    pub(super) fn resolve(file: &Path) -> Result<Self, IdenteditError> {
        let cwd = if file.is_absolute() {
            None
        } else {
            Some(std::env::current_dir().map_err(|e| IdenteditError::io(Path::new("."), e))?)
        };
        let resolved = resolve_entry(file).map_err(|error| match error.kind() {
            io::ErrorKind::InvalidInput => invalid(error.to_string()),
            _ => IdenteditError::io(file, error),
        })?;
        let metadata = fs::symlink_metadata(&resolved).map_err(|e| IdenteditError::io(file, e))?;
        if !metadata.is_file() {
            return Err(invalid(
                "Expected a regular file, not a symbolic link or directory",
            ));
        }
        Ok(Self {
            file: PathValue(file.as_os_str().to_owned()),
            cwd: cwd.map(PathBuf::into_os_string),
            resolved,
        })
    }

    pub(super) fn read_bytes(&self) -> Result<Vec<u8>, IdenteditError> {
        fs::read(&self.resolved).map_err(|e| IdenteditError::io(&self.file, e))
    }

    pub(crate) fn same_location(&self, other: &Self) -> bool {
        self.resolved.as_os_str() == other.resolved.as_os_str()
    }

    pub(crate) fn recheck(&self) -> Result<(), IdenteditError> {
        let current = Self::resolve(&self.file)?;
        if self.cwd != current.cwd || !self.same_location(&current) {
            return Err(IdenteditError::changed(&self.file));
        }
        Ok(())
    }

    pub(crate) fn recheck_location(&self) -> Result<(), IdenteditError> {
        if !self.same_location(&Self::resolve(&self.resolved)?) {
            return Err(IdenteditError::changed(&self.resolved));
        }
        Ok(())
    }

    #[cfg(unix)]
    pub(super) fn duplicate_key(
        &self,
        opened: Option<&fs::File>,
    ) -> Result<DuplicateKey, IdenteditError> {
        use std::os::unix::fs::MetadataExt;
        let metadata = match opened {
            Some(file) => file.metadata(),
            None => fs::symlink_metadata(&self.resolved),
        }
        .map_err(|e| IdenteditError::io(&self.file, e))?;
        Ok(DuplicateKey::File(LiveIdentity::Unix(
            metadata.dev(),
            metadata.ino(),
        )))
    }

    #[cfg(windows)]
    pub(super) fn duplicate_key(
        &self,
        opened: Option<&fs::File>,
    ) -> Result<DuplicateKey, IdenteditError> {
        use identedit_common::windows_file::{open_entry, query_id};
        match opened {
            Some(file) => query_id(file),
            None => open_entry(&self.resolved).and_then(|file| query_id(&file)),
        }
        .and_then(|id| windows_duplicate_key(&self.resolved, id))
        .map_err(|e| IdenteditError::io(&self.file, e))
    }

    #[cfg(not(any(unix, windows)))]
    pub(super) fn duplicate_key(
        &self,
        _opened: Option<&fs::File>,
    ) -> Result<DuplicateKey, IdenteditError> {
        fs::canonicalize(&self.resolved)
            .map(DuplicateKey::Path)
            .map_err(|e| IdenteditError::io(&self.file, e))
    }
}

#[derive(Debug)]
pub(crate) struct SourceSnapshot {
    pub(crate) binding: Binding,
    pub(crate) bytes: Vec<u8>,
    pub(crate) base: SourceVersion,
}

impl SourceSnapshot {
    pub(crate) fn read(file: &Path) -> Result<Self, IdenteditError> {
        let binding = Binding::resolve(file)?;
        let bytes = binding.read_bytes()?;
        binding.recheck()?;
        Ok(Self::from_bytes(binding, bytes))
    }

    pub(crate) fn from_bytes(binding: Binding, bytes: Vec<u8>) -> Self {
        let base = SourceVersion::for_bytes(&binding.resolved, &bytes);
        Self {
            binding,
            bytes,
            base,
        }
    }

    pub(crate) fn text(&self) -> Result<&str, IdenteditError> {
        std::str::from_utf8(&self.bytes)
            .map_err(|_| invalid("Expected UTF-8 text; check the file encoding or use read --base-only for a byte version"))
    }

    pub(crate) fn check(&self, expected: BaseToken) -> Result<(), IdenteditError> {
        if !self.base.matches(expected) {
            return Err(self.binding.version_mismatch());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_duplicate_checks_ignore_unavailable_file_ids() {
        let dir = tempfile::tempdir().unwrap();
        let [a, b] = ["a", "b"].map(|name| dir.path().join(name));
        for path in [&a, &b] {
            fs::write(path, "same").unwrap();
        }
        fs::create_dir(dir.path().join("sub")).unwrap();
        let alias = dir.path().join("sub/../a");
        let key = |path: &Path, id| windows_duplicate_key(path, (42, id)).unwrap();
        for unknown in [[0; 16], [0xff; 16]] {
            assert_ne!(key(&a, unknown), key(&b, unknown));
            assert_eq!(key(&a, unknown), key(&alias, unknown));
        }
        let valid = 1_u128.to_le_bytes();
        assert_eq!(key(&a, valid), key(&b, valid));
    }

    #[test]
    fn base_tracks_full_bytes_and_path_but_not_inode() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a");
        let other = dir.path().join("b");
        let bytes = b"first\r\nsecond\n\xff";
        fs::write(&file, bytes).unwrap();
        fs::write(&other, bytes).unwrap();
        let read = SourceSnapshot::read(&file).unwrap();
        assert_eq!(read.bytes, bytes);
        assert!(
            SourceSnapshot::read(&other)
                .unwrap()
                .check(read.base.token())
                .is_err()
        );
        fs::write(&file, b"first\nsecond\n\xff").unwrap();
        assert!(
            SourceSnapshot::read(&file)
                .unwrap()
                .check(read.base.token())
                .is_err()
        );
        fs::remove_file(&file).unwrap();
        fs::rename(&other, &file).unwrap();
        read.binding.recheck().unwrap();
        SourceSnapshot::read(&file)
            .unwrap()
            .check(read.base.token())
            .unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn follow_parent_links_but_refuse_redirection_and_leaf_links() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in ["one", "two"] {
            fs::create_dir_all(root.join(name).join("nested")).unwrap();
            fs::write(root.join(name).join("a"), b"same").unwrap();
        }
        let alias = root.join("alias");
        symlink("one/nested", &alias).unwrap();
        let file = alias.join("../a");
        let read = SourceSnapshot::read(&file).unwrap();
        SourceSnapshot::read(&root.join("one/a"))
            .unwrap()
            .check(read.base.token())
            .unwrap();
        fs::remove_file(&alias).unwrap();
        symlink("two/nested", &alias).unwrap();
        assert!(read.binding.recheck().is_err());
        assert!(
            SourceSnapshot::read(&file)
                .unwrap()
                .check(read.base.token())
                .is_err()
        );
        let leaf = root.join("leaf");
        symlink("one/a", &leaf).unwrap();
        assert!(SourceSnapshot::read(&leaf).is_err());
        fs::remove_file(root.join("one/a")).unwrap();
        assert!(SourceSnapshot::read(&leaf).is_err());
    }
}
