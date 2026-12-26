use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use identedit_common::path::PathValue;
use serde::Serialize;
use tempfile::{Builder, NamedTempFile};

use super::FixedPlan;
use crate::error::{IdenteditError, PlanInstallation, PublicationCause};
use crate::source::resolve_entry;
use crate::text::inline_json;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlanStep {
    Install,
    ConfirmInstall,
}

#[derive(Debug, Serialize)]
pub(crate) struct PublishedPlan<'a> {
    output: PathValue<&'a Path>,
    plan_digest: String,
}

fn publication_error(
    output: &Path,
    installation: PlanInstallation,
    cause: PublicationCause,
    source: IdenteditError,
) -> IdenteditError {
    IdenteditError::PlanPublication {
        output: output.to_owned(),
        installation,
        cause,
        source: Box::new(source),
    }
}

impl PublishedPlan<'_> {
    pub(crate) fn text(&self, label: &str) -> serde_json::Result<String> {
        Ok(format!(
            "{label}: {} plan_digest={}\n",
            inline_json(&self.output)?,
            self.plan_digest
        ))
    }

    pub(crate) fn with_cause(&self, cause: IdenteditError) -> IdenteditError {
        publication_error(
            self.output.0,
            PlanInstallation::Installed,
            PublicationCause::Other,
            cause,
        )
    }
}

impl FixedPlan {
    pub(crate) fn publish<'a>(
        &self,
        output: &'a Path,
    ) -> Result<PublishedPlan<'a>, IdenteditError> {
        self.publish_with_hook(output, |_| Ok(()))
    }

    pub(crate) fn publish_with_hook<'a>(
        &self,
        output: &'a Path,
        mut hook: impl FnMut(PlanStep) -> io::Result<()>,
    ) -> Result<PublishedPlan<'a>, IdenteditError> {
        let before_install = |source| {
            publication_error(
                output,
                PlanInstallation::NotInstalled,
                PublicationCause::Other,
                source,
            )
        };
        let output_error = |installation, e: io::Error| {
            let source = match e.kind() {
                io::ErrorKind::InvalidInput => {
                    crate::invalid(format!("Plan output {}: {e}", PathValue(output)))
                }
                _ => IdenteditError::io(output, e),
            };
            publication_error(output, installation, PublicationCause::Output, source)
        };
        let before = |e| output_error(PlanInstallation::NotInstalled, e);
        let resolved = self.publication_path(output).map_err(before)?;
        // Recheck targets after checking absence: a different spelling may name a vanished target.
        for source in self.sources() {
            source.recheck().map_err(before_install)?;
        }
        let bytes = self.encode().map_err(before_install)?;
        let parent = resolved.parent().expect("resolved entry has a parent");
        let mut staged = private_file(parent, &resolved).map_err(before)?;
        staged.write_all(&bytes).map_err(before)?;
        staged.as_file().sync_all().map_err(before)?;
        hook(PlanStep::Install).map_err(before)?;
        // An install error can reach us even after the entry became visible.
        staged
            .into_temp_path()
            .persist_noclobber(&resolved)
            .map_err(|e| e.error)
            .and_then(|_| hook(PlanStep::ConfirmInstall))
            .map_err(|e| output_error(PlanInstallation::Unconfirmed, e))?;

        // A failed directory sync cannot undo publication or make a retry safe.
        #[cfg(unix)]
        fs::File::open(parent)
            .and_then(|dir| dir.sync_all())
            .map_err(|e| output_error(PlanInstallation::Installed, e))?;

        Ok(PublishedPlan {
            output: PathValue(output),
            plan_digest: blake3::hash(&bytes).to_string(),
        })
    }

    fn publication_path(&self, output: &Path) -> io::Result<PathBuf> {
        let resolved = resolve_entry(output)?;
        if self.sources.contains_key(&resolved) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "A plan cannot be saved to a target path",
            ));
        }

        match fs::symlink_metadata(&resolved) {
            Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }

        Ok(resolved)
    }
}

fn private_file(parent: &Path, output: &Path) -> io::Result<NamedTempFile> {
    // Exclude the requested name from the staging namespace even before the first write.
    let name = output
        .file_name()
        .expect("resolved entry has a name")
        .as_encoded_bytes();
    let mut builder = Builder::new();
    builder.prefix(if name.starts_with(b".") {
        "_plan-"
    } else {
        ".plan-"
    });
    #[cfg(windows)]
    let file = windows::create(&builder, parent)?;
    #[cfg(target_os = "macos")]
    let file = builder.make_in(parent, macos::create)?;
    #[cfg(not(any(windows, target_os = "macos")))]
    let file = builder.tempfile_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if file.as_file().metadata()?.permissions().mode() & 0o777 != 0o600 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Cannot create an owner-only plan",
            ));
        }
    }
    Ok(file)
}

#[test]
fn abandoning_a_partial_write_leaves_no_plan_or_staging_file() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("plan");
    let mut staged = private_file(dir.path(), &output).unwrap();
    staged.write_all(b"partial").unwrap();
    assert!(!output.try_exists().unwrap());
    drop(staged);
    assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
}
