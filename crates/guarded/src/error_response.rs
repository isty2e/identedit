use crate::error::IdenteditError;
use identedit_common::Error;
use serde::Serialize;

const SERIALIZATION_FALLBACK: &str = "{\"error\":{\"type\":\"serialization_error\",\"message\":\"Failed to serialize error response\"}}";

#[derive(Debug, Serialize)]
struct ErrorResponse {
    error: ErrorBody,
}

#[derive(Debug, Serialize)]
struct Publication {
    #[serde(serialize_with = "crate::source::report_path")]
    output: std::path::PathBuf,
    published: Option<bool>,
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    r#type: &'static str,
    message: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    request_pointers: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    origins: Vec<crate::request::Origin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    publication: Option<Publication>,
    #[serde(skip_serializing_if = "Option::is_none")]
    matches_proposed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage: Option<&'static str>,
}

pub fn render_error_response(error: &IdenteditError) -> String {
    if let IdenteditError::GuardedFailure { outcome, .. } = error {
        #[derive(Serialize)]
        struct Failure<'a> {
            #[serde(flatten)]
            outcome: &'a crate::error::GuardedFailure,
            #[serde(flatten)]
            cause: ErrorResponse,
        }
        let cause = error_response(error);
        return serde_json::to_string_pretty(&Failure { outcome, cause })
            .unwrap_or_else(|_| SERIALIZATION_FALLBACK.to_string());
    }
    serde_json::to_string_pretty(&error_response(error))
        .unwrap_or_else(|_| SERIALIZATION_FALLBACK.to_string())
}

fn error_response(error: &IdenteditError) -> ErrorResponse {
    let mut stage = None;
    let mut matches_proposed = None;
    let kind = match error {
        IdenteditError::PlanPublication {
            output,
            installation,
            source,
        } => {
            use crate::error::PlanInstallation;
            let mut response = error_response(source);
            let published = match installation {
                PlanInstallation::NotInstalled => Some(false),
                PlanInstallation::Unconfirmed => None,
                PlanInstallation::Installed => Some(true),
            };
            response.error.publication = Some(Publication {
                output: output.clone(),
                published,
            });
            return response;
        }
        IdenteditError::GuardedFailure { source, .. } => return error_response(source),
        IdenteditError::GuardedInput { source, origins } => {
            let mut response = error_response(source);
            response.error.request_pointers = origins.iter().map(|o| o.pointer.clone()).collect();
            response.error.origins = origins.clone();
            return response;
        }

        IdenteditError::Common(Error::Io { .. }) | IdenteditError::StdinRead { .. } => "io_error",
        IdenteditError::Common(Error::ResourceBusy { .. }) => "resource_busy",
        IdenteditError::Common(Error::PathChanged { .. }) => "path_changed",
        IdenteditError::Common(Error::ParseFailure { .. }) => {
            stage = Some("source");
            "parse_failure"
        }
        IdenteditError::Common(Error::NoProvider { .. }) => "no_provider",
        IdenteditError::Common(Error::LanguageSetup { .. }) => "parse_failure",
        IdenteditError::InvalidRequest { .. }
        | IdenteditError::Common(Error::InvalidRequest { .. }) => "invalid_request",
        IdenteditError::ResponseSerialization { .. } => "serialization_error",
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
    ErrorResponse {
        error: ErrorBody {
            r#type: kind,
            message: error.to_string(),
            request_pointers: vec![],
            origins: vec![],
            publication: None,
            matches_proposed,
            stage,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            let response = render_error_response(&IdenteditError::GuardedFailure {
                outcome: crate::error::GuardedFailure::Rejected,
                source: Box::new(cause.into()),
            });
            let response: serde_json::Value = serde_json::from_str(&response).unwrap();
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
        let error = IdenteditError::GuardedFailure {
            source: Box::new(IdenteditError::io(
                path,
                std::io::Error::other("write failed"),
            )),
            outcome: crate::error::GuardedFailure::RollbackFailed {
                restored: vec![],
                unresolved: vec![path.to_owned()],
            },
        };
        let result: serde_json::Value =
            serde_json::from_str(&super::render_error_response(&error)).unwrap();
        assert_eq!(result["status"], "rollback_failed");
        assert_eq!(
            result["unresolved"][0]["Unix"],
            serde_json::json!(path.as_os_str().as_bytes())
        );
    }
}
