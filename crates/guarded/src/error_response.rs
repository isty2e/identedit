use std::fmt::Write;

use crate::error::{GuardedFailure, IdenteditError};
use crate::request::FileScope;
use crate::text::{inline_json, push_single_line};
use identedit_common::Error;
use identedit_common::path::PathValue;
use serde::Serialize;

#[derive(Clone, Copy, Default)]
pub(crate) struct ErrorContext {
    pub(crate) edit: Option<EditFlags>,
    pub(crate) save_option: Option<&'static str>,
    pub(crate) saved_plan: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct EditFlags {
    pub(crate) site: &'static str,
    pub(crate) operation: &'static str,
    pub(crate) body: Option<&'static str>,
}

impl EditFlags {
    fn label(self, cause: &IdenteditError, scope: Option<FileScope>) -> Option<String> {
        match cause {
            IdenteditError::FilePreconditionFailed { .. } if scope == Some(FileScope::Entry) => {
                Some("--base".into())
            }
            IdenteditError::Common(
                Error::ParseFailure { .. } | Error::ParserUnavailable { .. },
            )
            | IdenteditError::NoProvider
            | IdenteditError::TargetMissingSelector { .. }
            | IdenteditError::AmbiguousTargetSelector { .. } => Some(self.site.into()),
            _ if scope.is_some() => None,
            _ => Some(match self.body {
                Some(body) => format!("{} {} {body}", self.site, self.operation),
                None => format!("{} {}", self.site, self.operation),
            }),
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct ErrorResponse<'a> {
    #[serde(skip)]
    inline: bool,
    #[serde(flatten)]
    outcome: Option<&'a GuardedFailure>,
    error: ErrorBody<'a>,
}

#[derive(Debug, Serialize)]
struct Publication<'a> {
    output: PathValue<&'a std::path::Path>,
    published: Option<bool>,
}

#[derive(Debug, Serialize)]
struct ErrorBody<'a> {
    #[serde(flatten)]
    candidates: Option<&'a crate::nodes::Candidates>,
    r#type: &'static str,
    message: String,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    origins: &'a [crate::request::Origin],
    #[serde(skip_serializing_if = "Option::is_none")]
    publication: Option<Publication<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    matches_proposed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<&'a PathValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<usize>,
}

impl ErrorResponse<'_> {
    pub(crate) fn status(&self) -> &'static str {
        match self.outcome {
            Some(GuardedFailure::Rejected) => "rejected",
            Some(GuardedFailure::RolledBack { .. }) => "rolled_back",
            Some(GuardedFailure::RollbackFailed { .. }) => "rollback_failed",
            None => "failed",
        }
    }

    pub(crate) fn text(&self) -> serde_json::Result<String> {
        let mut text = self.status().to_owned();
        let (unresolved, restored): (&[PathValue], &[PathValue]) = match self.outcome {
            Some(GuardedFailure::RollbackFailed {
                unresolved,
                restored,
            }) => (unresolved, restored),
            Some(GuardedFailure::RolledBack { restored }) => (&[], restored),
            _ => (&[], &[]),
        };
        for (label, paths) in [("unresolved", unresolved), ("restored", restored)] {
            for path in paths {
                write!(text, "\n{label}: {}", inline_json(path)?).unwrap();
            }
        }
        let error = &self.error;
        if let Some(publication) = &error.publication {
            let state = match publication.published {
                Some(false) => "installation not attempted",
                Some(true) => "installed",
                None => "installation uncertain",
            };
            write!(
                text,
                "\nplan {state}: {}",
                inline_json(&publication.output)?
            )
            .unwrap();
        }
        if unresolved.is_empty() && restored.is_empty() && error.publication.is_none() {
            text.push_str(": ");
        } else {
            text.push('\n');
        }
        text.push_str(error.r#type);
        text.push_str(": ");
        push_single_line(&mut text, &error.message);
        text.push('\n');
        if let Some(matches) = error.matches_proposed {
            writeln!(text, "matches_proposed={matches}").unwrap();
        }
        for origin in error.origins.iter().filter(|_| !self.inline) {
            write!(
                text,
                "input={} pointer={}",
                origin.input,
                inline_json(&origin.pointer)?
            )
            .unwrap();
            if let Some((file, scope)) = origin.target() {
                let scope = match scope {
                    FileScope::Entry => "entry",
                    FileScope::Source => "source",
                };
                write!(text, " file={} scope={scope}", inline_json(file)?).unwrap();
            }
            text.push('\n');
        }
        if let Some(candidates) = error.candidates {
            candidates.write_text(&mut text)?;
        }
        Ok(text)
    }
}

pub(crate) fn error_response(error: &IdenteditError, context: ErrorContext) -> ErrorResponse<'_> {
    let mut line = None;
    let mut matches_proposed = None;
    let kind = match error {
        IdenteditError::PlanPublication {
            output,
            installation,
            cause,
            source,
        } => {
            use crate::error::{PlanInstallation, PublicationCause};
            let mut response = error_response(source, context);
            let (published, check) = match installation {
                PlanInstallation::NotInstalled => {
                    (Some(false), "Plan installation not attempted. ")
                }
                PlanInstallation::Unconfirmed => (
                    None,
                    "Plan installation uncertain; inspect the output before taking further action. ",
                ),
                PlanInstallation::Installed => (
                    Some(true),
                    "Plan installed before a later failure; inspect the saved plan and targets before using it. ",
                ),
            };
            response.error.publication = Some(Publication {
                output: PathValue(output),
                published,
            });
            if *cause == PublicationCause::Output {
                if matches!(installation, PlanInstallation::NotInstalled) {
                    response
                        .error
                        .message
                        .insert_str(0, "Check the output path, which may already exist. ");
                }
                if let Some(option) = context.save_option {
                    response.error.message = format!("{option}: {}", response.error.message);
                }
            }
            response.error.message.insert_str(0, check);
            return response;
        }
        IdenteditError::GuardedFailure { outcome, source } => {
            let mut response = error_response(source, context);
            response.outcome = Some(outcome);
            match outcome {
                GuardedFailure::Rejected => {}
                GuardedFailure::RolledBack { .. } => response
                    .error
                    .message
                    .insert_str(0, "Check the restored files before continuing. "),
                GuardedFailure::RollbackFailed { .. } => response.error.message.insert_str(
                    0,
                    "Inspect unresolved files first; do not repeat or undo the batch blindly. ",
                ),
            }
            return response;
        }
        IdenteditError::InputContext { label, source } => {
            let mut response = error_response(source, Default::default());
            response.error.message = format!("{label}: {}", response.error.message);
            return response;
        }
        IdenteditError::GuardedInput {
            source,
            origins,
            file,
        } => {
            let mut response = error_response(source, context);
            response.error.origins = origins;
            response.error.file = file.as_ref();
            let origin_target = match origins.as_slice() {
                [origin] => origin.target(),
                _ => None,
            };
            let target = file
                .as_ref()
                .or_else(|| origin_target.map(|(path, _)| path));
            if let Some(file) = target
                && !source.names_path(file)
            {
                response.error.message = format!("{file}: {}", response.error.message);
            }
            if let Some(edit) = context.edit
                && let Some(flags) = edit.label(source, origin_target.map(|(_, scope)| scope))
            {
                response.error.message = format!("{flags}: {}", response.error.message);
            }
            return response;
        }

        IdenteditError::Common(Error::Io { .. }) | IdenteditError::StdinRead { .. } => "io_error",
        IdenteditError::Common(Error::ResourceBusy { .. }) => "resource_busy",
        IdenteditError::Common(Error::PathChanged { .. }) => "path_changed",
        IdenteditError::HardLinked { .. } => "hard_linked",
        IdenteditError::LinkCountUnavailable { .. } => "link_count_unavailable",
        IdenteditError::Common(Error::ParseFailure { line: detected, .. }) => {
            line = *detected;
            "parse_failure"
        }
        IdenteditError::NoProvider => "no_provider",
        IdenteditError::Common(Error::ParserUnavailable { .. }) => "parser_unavailable",
        IdenteditError::InvalidRequest { .. }
        | IdenteditError::Common(Error::InvalidRequest { .. }) => "invalid_request",
        IdenteditError::TargetMissingSelector { .. } => "target_missing",
        IdenteditError::AmbiguousTargetSelector { .. } => "ambiguous_target",
        IdenteditError::FilePreconditionFailed { .. } => "precondition_failed",
        IdenteditError::StaleText {
            matches_proposed: value,
            ..
        } => {
            matches_proposed = Some(*value);
            "precondition_failed"
        }
    };
    let message = match error {
        IdenteditError::Common(Error::ParseFailure {
            provider, message, ..
        }) => {
            let location = line.map(|n| format!(" at line {n}")).unwrap_or_default();
            format!(
                "{provider}: {message}{location}. Valid syntax may be unsupported. Inspect the source with read --lines; guard an explicit line edit with --base from that read"
            )
        }
        IdenteditError::TargetMissingSelector {
            selector,
            literal_path: Some(path),
        } => {
            let quoted = path.to_string().replace('\'', "'\\''");
            let object = inline_json(path).unwrap();
            format!(
                "No target matched {selector}. If you meant the literal dotted key, inspect it with read FILE --config-path='{quoted}' (request config_path: {object})"
            )
        }
        IdenteditError::AmbiguousTargetSelector {
            selector,
            candidates,
            details: None,
        } => {
            format!(
                "Duplicate configuration key at {selector} ({candidates} matches). Use read --list --kind member --context 0 --json and confirm the intended entry, including its parents"
            )
        }
        IdenteditError::FilePreconditionFailed { .. } | IdenteditError::StaleText { .. }
            if context.saved_plan =>
        {
            format!("{error}. Review any new plan and use its own digest with --expect")
        }
        IdenteditError::InvalidRequest { message }
        | IdenteditError::Common(Error::InvalidRequest { message }) => message.clone(),
        _ => error.to_string(),
    };
    ErrorResponse {
        inline: context.edit.is_some(),
        outcome: None,
        error: ErrorBody {
            candidates: match error {
                IdenteditError::AmbiguousTargetSelector { details, .. } => details.as_deref(),
                _ => None,
            },
            r#type: kind,
            message,
            origins: &[],
            publication: None,
            matches_proposed,
            file: None,
            line,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_parser_failures_do_not_blame_source_syntax() {
        let cause = IdenteditError::from(Error::ParserUnavailable {
            provider: "TOML",
            message: "no syntax tree".into(),
        })
        .with_context("--list")
        .at_file(std::path::Path::new("config.toml"));
        let response = error_response(&cause, Default::default());
        let error = &serde_json::to_value(&response).unwrap()["error"];
        assert_eq!(error["type"], "parser_unavailable");
        assert_eq!(error["file"], "config.toml");
        assert!(error.get("line").is_none() && error.get("stage").is_none());
        let text = response.text().unwrap();
        assert!(text.contains("TOML") && text.contains("build"), "{text}");
    }

    #[test]
    fn guarded_errors_do_not_inherit_assumptions_from_legacy_apply() {
        let path = "fixture.py";
        for (cause, kind, legacy_claim) in [
            (
                Error::ResourceBusy { path: path.into() },
                "resource_busy",
                "another apply",
            ),
            (
                Error::PathChanged { path: path.into() },
                "path_changed",
                "retry",
            ),
            (
                Error::Io {
                    path: path.into(),
                    source: std::io::Error::other("stage failed"),
                },
                "io_error",
                "Failed to read",
            ),
        ] {
            let error = IdenteditError::GuardedFailure {
                outcome: crate::error::GuardedFailure::Rejected,
                source: Box::new(cause.into()),
            };
            let response =
                serde_json::to_value(error_response(&error, Default::default())).unwrap();
            let error = &response["error"];
            let message = error["message"].as_str().unwrap();

            assert_eq!(error["type"], kind);
            assert!(error.get("suggestion").is_none());
            assert!(message.contains(path));
            assert!(!message.contains(legacy_claim), "{message}");
        }
    }

    #[test]
    #[cfg(unix)]
    fn guarded_recovery_reports_non_utf8_resolved_names_losslessly() {
        use std::os::unix::ffi::OsStrExt;
        let path = std::path::Path::new(std::ffi::OsStr::from_bytes(b"/work-\xff/a"));
        let restored = std::ffi::OsStr::from_bytes(b"/work-\xfe/b");
        let error = IdenteditError::GuardedFailure {
            source: Box::new(IdenteditError::io(
                path,
                std::io::Error::other("write failed"),
            )),
            outcome: crate::error::GuardedFailure::RollbackFailed {
                restored: vec![PathValue(restored.to_owned())],
                unresolved: vec![PathValue(path.as_os_str().to_owned())],
            },
        };
        let response = error_response(&error, Default::default());
        let text = response.text().unwrap();
        let result = serde_json::to_value(response).unwrap();
        assert!(
            text.starts_with(&format!(
                "rollback_failed\nunresolved: {}\nrestored: {}\nio_error:",
                result["unresolved"][0], result["restored"][0]
            )),
            "{text}"
        );
        assert_eq!(result["status"], "rollback_failed");
        assert_eq!(
            result["restored"][0]["Unix"],
            serde_json::json!(restored.as_bytes())
        );
        assert_eq!(
            result["unresolved"][0]["Unix"],
            serde_json::json!(path.as_os_str().as_bytes())
        );
    }
}
