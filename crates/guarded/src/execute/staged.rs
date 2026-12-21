use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::error::IdenteditError;
use crate::source::LiveIdentity;
use identedit_common::file::{ApplyTarget, PathFingerprint, fingerprint, resolve_parent_directory};

pub(super) trait FingerprintIdentity {
    fn live_identity(&self) -> Option<LiveIdentity>;
    fn verify_identity(&self, path: &Path, expected: LiveIdentity) -> Result<(), IdenteditError>;
}

impl FingerprintIdentity for PathFingerprint {
    fn live_identity(&self) -> Option<LiveIdentity> {
        #[cfg(unix)]
        {
            Some(LiveIdentity::Unix(self.device, self.inode))
        }
        #[cfg(windows)]
        {
            LiveIdentity::windows(self.identity)
        }
        #[cfg(not(any(unix, windows)))]
        {
            None
        }
    }

    fn verify_identity(&self, path: &Path, expected: LiveIdentity) -> Result<(), IdenteditError> {
        if require_identity(path, self.live_identity())? != expected {
            return Err(IdenteditError::changed(path));
        }
        Ok(())
    }
}

pub(super) fn require_identity(
    path: &Path,
    identity: Option<LiveIdentity>,
) -> Result<LiveIdentity, IdenteditError> {
    identity.ok_or_else(|| {
        IdenteditError::io(
            path,
            io::Error::new(
                io::ErrorKind::Unsupported,
                "Stable file identity unavailable",
            ),
        )
    })
}

// The open file keeps its ID from being reused, even if its name is removed.
pub(super) struct HeldFile {
    _file: File,
    pub(super) identity: LiveIdentity,
}

// A rename can take effect even when the filesystem reports an error.
pub(super) struct VisibleReplacement {
    pub(super) held: HeldFile,
    pub(super) rename: Result<(), IdenteditError>,
}

pub(super) struct StagedText {
    name: PendingName,
    file: File,
}

struct PendingName {
    path: PathBuf,
    identity: LiveIdentity,
    installed: bool,
}

impl PendingName {
    fn verify(&self) -> Result<(), IdenteditError> {
        ApplyTarget::direct(&self.path)
            .fingerprint()?
            .verify_identity(&self.path, self.identity)
    }
}

impl Drop for PendingName {
    fn drop(&mut self) {
        if !self.installed && self.verify().is_ok() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl StagedText {
    pub(super) fn prepare(
        target: ApplyTarget<'_>,
        text: &str,
        permissions: &fs::Permissions,
        before_sync: impl FnOnce() -> io::Result<()>,
    ) -> Result<Self, IdenteditError> {
        let error = |e| IdenteditError::io(target.operand, e);
        let (mut file, path) = tempfile::Builder::new()
            .prefix(".identedit-")
            // TempPath unlinks by name alone. Only PendingName may remove a verified entry.
            .disable_cleanup(true)
            .tempfile_in(resolve_parent_directory(target.path))
            .map_err(error)?
            .into_parts();
        let opened = fingerprint(
            &file.metadata().map_err(error)?,
            #[cfg(windows)]
            identedit_common::windows_file::query_id(&file).map_err(error)?,
        );
        let name = PendingName {
            path: path.to_path_buf(),
            identity: require_identity(target.operand, opened.live_identity())?,
            installed: false,
        };
        #[cfg(windows)]
        {
            // Clear the temporary attribute before copying permissions and syncing.
            name.verify()?;
            path.keep().map_err(|e| error(e.error))?;
        }
        file.write_all(text.as_bytes())
            .and_then(|()| file.set_permissions(permissions.clone()))
            .and_then(|()| before_sync())
            .and_then(|()| file.sync_all())
            .map_err(error)?;
        Ok(Self { name, file })
    }

    pub(super) fn install(
        self,
        target: ApplyTarget<'_>,
        acknowledge: impl FnOnce() -> io::Result<()>,
    ) -> Result<VisibleReplacement, IdenteditError> {
        self.name.verify()?;
        let rename = fs::rename(&self.name.path, target.path)
            .and_then(|()| acknowledge())
            .map_err(|e| IdenteditError::io(target.operand, e));
        if let Err(error) = rename {
            // Only the identity established while staging can confirm a lost acknowledgement.
            let installed = target
                .fingerprint()
                .is_ok_and(|current| current.live_identity() == Some(self.name.identity));
            if !installed {
                return Err(error);
            }
            return Ok(self.visible(Err(error)));
        }
        Ok(self.visible(Ok(())))
    }

    fn visible(mut self, rename: Result<(), IdenteditError>) -> VisibleReplacement {
        self.name.installed = true;
        VisibleReplacement {
            held: HeldFile {
                _file: self.file,
                identity: self.name.identity,
            },
            rename,
        }
    }
}
