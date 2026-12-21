use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::invalid;
use crate::error::IdenteditError;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BaseToken(blake3::Hash);

impl fmt::Display for BaseToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "v1:{}", self.0)
    }
}

impl std::str::FromStr for BaseToken {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let hash = value
            .strip_prefix("v1:")
            .and_then(|hex| blake3::Hash::from_hex(hex).ok());
        hash.map(Self)
            .ok_or("Expected a base token from guarded read")
    }
}

impl BaseToken {
    pub(crate) fn for_bytes(resolved: &Path, bytes: &[u8]) -> Self {
        let mut hash = blake3::Hasher::new_derive_key("identedit source base v1");
        for part in [resolved.as_os_str().as_encoded_bytes(), bytes] {
            hash.update(&(part.len() as u64).to_le_bytes());
            hash.update(part);
        }
        Self(hash.finalize())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    pub(crate) file: PathBuf,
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

pub(crate) fn report_path<S: serde::Serializer>(path: &Path, s: S) -> Result<S::Ok, S::Error> {
    match path.to_str() {
        Some(text) => s.serialize_str(text),
        None => path.as_os_str().serialize(s),
    }
}

// Resolve '..' through the filesystem, including preceding directory links, but
// keep the final entry itself. Path::file_name alone strips a trailing '/' or '/.'.
pub(super) fn resolve_entry(path: &Path) -> std::io::Result<PathBuf> {
    let name = path
        .file_name()
        .filter(|name| {
            path.as_os_str()
                .as_encoded_bytes()
                .ends_with(name.as_encoded_bytes())
        })
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "Expected a file name")
        })?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(fs::canonicalize(parent)?.join(name))
}

impl Binding {
    pub(super) fn validate(&self) -> Result<(), IdenteditError> {
        if !self.resolved.is_absolute()
            || self.file.file_name().is_none()
            || self.resolved.file_name() != self.file.file_name()
            || self.file.is_relative() != self.cwd.is_some()
            || self
                .cwd
                .as_ref()
                .is_some_and(|cwd| !Path::new(cwd).is_absolute())
        {
            return Err(invalid("Invalid file binding in plan"));
        }
        Ok(())
    }

    pub(crate) fn version_mismatch(
        &self,
        expected: BaseToken,
        actual: BaseToken,
    ) -> IdenteditError {
        IdenteditError::FilePreconditionFailed {
            path: self.file.display().to_string(),
            expected_hash: expected.to_string(),
            actual_hash: actual.to_string(),
        }
    }

    pub(super) fn resolve(file: &Path) -> Result<Self, IdenteditError> {
        let cwd = if file.is_absolute() {
            None
        } else {
            Some(std::env::current_dir().map_err(|e| IdenteditError::io(Path::new("."), e))?)
        };
        let path = cwd
            .as_ref()
            .map_or_else(|| file.to_owned(), |cwd| cwd.join(file));
        let metadata = fs::symlink_metadata(&path).map_err(|e| IdenteditError::io(file, e))?;
        if !metadata.is_file() {
            return Err(invalid(format!(
                "Expected a regular file, not a link or directory: {}",
                file.display()
            )));
        }
        let resolved = resolve_entry(&path).map_err(|e| IdenteditError::io(file, e))?;
        Ok(Self {
            file: file.to_owned(),
            cwd: cwd.map(PathBuf::into_os_string),
            resolved,
        })
    }

    pub(crate) fn recheck(&self) -> Result<(), IdenteditError> {
        if Self::resolve(&self.file)? != *self {
            return Err(IdenteditError::PathChanged {
                path: self.file.display().to_string(),
            });
        }
        Ok(())
    }

    pub(crate) fn recheck_location(&self) -> Result<(), IdenteditError> {
        if Self::resolve(&self.resolved)?.resolved != self.resolved {
            return Err(IdenteditError::PathChanged {
                path: self.resolved.display().to_string(),
            });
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
        use crate::windows_file::{open_entry, query_id};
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
    pub(crate) base: BaseToken,
}

impl SourceSnapshot {
    pub(crate) fn read(file: &Path) -> Result<Self, IdenteditError> {
        Self::read_bound(Binding::resolve(file)?)
    }

    pub(super) fn read_bound(binding: Binding) -> Result<Self, IdenteditError> {
        let bytes =
            fs::read(&binding.resolved).map_err(|e| IdenteditError::io(&binding.file, e))?;
        binding.recheck()?;
        Ok(Self::from_bytes(binding, bytes))
    }

    pub(crate) fn from_bytes(binding: Binding, bytes: Vec<u8>) -> Self {
        let base = BaseToken::for_bytes(&binding.resolved, &bytes);
        Self {
            binding,
            bytes,
            base,
        }
    }

    pub(crate) fn text(&self) -> Result<&str, IdenteditError> {
        std::str::from_utf8(&self.bytes).map_err(|_| {
            invalid(format!(
                "Expected UTF-8 text: {}",
                self.binding.file.display()
            ))
        })
    }

    pub(crate) fn check(&self, expected: BaseToken) -> Result<(), IdenteditError> {
        if self.base != expected {
            return Err(self.binding.version_mismatch(expected, self.base));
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
                .check(read.base)
                .is_err()
        );
        fs::write(&file, b"first\nsecond\n\xff").unwrap();
        assert!(
            SourceSnapshot::read(&file)
                .unwrap()
                .check(read.base)
                .is_err()
        );
        fs::remove_file(&file).unwrap();
        fs::rename(&other, &file).unwrap();
        read.binding.recheck().unwrap();
        SourceSnapshot::read(&file)
            .unwrap()
            .check(read.base)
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
            .check(read.base)
            .unwrap();
        fs::remove_file(&alias).unwrap();
        symlink("two/nested", &alias).unwrap();
        assert!(read.binding.recheck().is_err());
        assert!(
            SourceSnapshot::read(&file)
                .unwrap()
                .check(read.base)
                .is_err()
        );
        let leaf = root.join("leaf");
        symlink("one/a", &leaf).unwrap();
        assert!(SourceSnapshot::read(&leaf).is_err());
        fs::remove_file(root.join("one/a")).unwrap();
        assert!(SourceSnapshot::read(&leaf).is_err());
    }
}
