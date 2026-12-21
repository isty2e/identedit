use serde::Serialize;

use crate::error::{IdenteditError, TargetCandidateContext};

const SERIALIZATION_FALLBACK: &str = "{\"error\":{\"type\":\"serialization_error\",\"message\":\"Failed to serialize error response\"}}";
const BOUNDED_CANDIDATE_SUGGESTION: &str = "Use a more specific selector, or run 'identedit read --json <file>' without --symbol or filters to list all nodes. Add --verbose for bodies; --name matches provider names, not qualified paths. Copy guards and span_hint into patch --json or edit --json.";

#[derive(Debug, Serialize)]
struct ErrorResponse {
    error: ErrorBody,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum ParseStage {
    Source,
    ProposedResult,
}

#[derive(Debug, Serialize)]
struct CandidateSummary {
    total: usize,
    omitted: usize,
}

#[cfg(any(test, feature = "guarded"))]
#[derive(Debug, Serialize)]
struct Publication {
    #[serde(serialize_with = "crate::guarded::source::report_path")]
    output: std::path::PathBuf,
    published: Option<bool>,
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    r#type: String,
    message: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    request_pointers: Vec<String>,
    #[cfg(any(test, feature = "guarded"))]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    origins: Vec<crate::guarded::request::Origin>,
    #[cfg(any(test, feature = "guarded"))]
    #[serde(skip_serializing_if = "Option::is_none")]
    publication: Option<Publication>,
    #[cfg(any(test, feature = "guarded"))]
    #[serde(skip_serializing_if = "Option::is_none")]
    matches_proposed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage: Option<ParseStage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    suggestion: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    candidates: Vec<TargetCandidateContext>,
    #[serde(skip_serializing_if = "Option::is_none")]
    candidate_summary: Option<CandidateSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line_check: Option<Box<crate::hashline::HashlineCheckResult>>,
}

impl ErrorBody {
    fn new(
        error_type: impl Into<String>,
        message: impl Into<String>,
        suggestion: Option<String>,
    ) -> Self {
        Self {
            r#type: error_type.into(),
            message: message.into(),
            request_pointers: vec![],
            #[cfg(any(test, feature = "guarded"))]
            origins: vec![],
            #[cfg(any(test, feature = "guarded"))]
            publication: None,
            #[cfg(any(test, feature = "guarded"))]
            matches_proposed: None,
            stage: None,
            suggestion,
            candidates: vec![],
            candidate_summary: None,
            line_check: None,
        }
    }

    fn with_parse_stage(mut self, stage: ParseStage) -> Self {
        self.stage = Some(stage);
        self
    }
}

pub fn render_error_response(error: &IdenteditError) -> String {
    #[cfg(any(test, feature = "guarded"))]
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

#[cfg(any(test, feature = "guarded"))]
fn guarded_cause(cause: &IdenteditError) -> ErrorResponse {
    let mut response = error_response(cause);
    // Shared errors also describe staging, recovery and read-only checks here.
    response.error.suggestion = None;
    match cause {
        IdenteditError::ResourceBusy { path } => {
            response.error.message = format!("File '{path}' is busy")
        }
        IdenteditError::PathChanged { path } => {
            response.error.message = format!("Path or file changed: '{path}'")
        }
        IdenteditError::Io { path, source } => {
            response.error.message = format!("I/O error at '{path}': {source}")
        }
        _ => {}
    }
    response
}

fn error_response(error: &IdenteditError) -> ErrorResponse {
    match error {
        #[cfg(any(test, feature = "guarded"))]
        IdenteditError::PlanPublication { output, installation, source } => {
            use crate::error::PlanInstallation;
            let mut response = guarded_cause(source);
            let published = match installation {
                PlanInstallation::NotInstalled => Some(false),
                PlanInstallation::Unconfirmed => None,
                PlanInstallation::Installed => Some(true),
            };
            response.error.publication = Some(Publication { output: output.clone(), published });
            response
        },
        #[cfg(any(test, feature = "guarded"))]
        IdenteditError::GuardedFailure { source, .. } => guarded_cause(source),
        #[cfg(any(test, feature = "guarded"))]
        IdenteditError::GuardedInput { source, origins } => {
            let mut response = guarded_cause(source);
            response.error.request_pointers = origins.iter().map(|o| o.pointer.clone()).collect();
            response.error.origins = origins.clone();
            response
        },
        IdenteditError::EditRequestContext { source, request_pointers } => {
            let mut response = error_response(source);
            response.error.request_pointers = request_pointers.clone();
            response
        },
        IdenteditError::EditRequestPassedToApply { .. } => ErrorResponse {
            error: ErrorBody::new("invalid_request", error.to_string(), Some(
                "Build a changeset first: identedit edit --json < request.json | identedit apply. No files were changed.".to_string()
            )),
        },
        IdenteditError::LinePreconditionFailed { check } => {
            let mut body = ErrorBody::new("invalid_request", error.to_string(), Some(
                "Refresh anchors with identedit read --mode line <file>, inspect the target, and rebuild the request before retrying.".to_string()
            ));
            body.line_check = Some(check.clone());
            ErrorResponse { error: body }
        },
        IdenteditError::NoProvider {
            extension: _,
            supported_extensions,
        } => ErrorResponse {
            error: ErrorBody::new(
                "no_provider",
                error.to_string(),
                Some(format!(
                    "Supported extensions: {}",
                    supported_extensions
                        .iter()
                        .map(|extension| format!(".{extension}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )),
            ),
        },
        IdenteditError::InvalidRequest { .. } | IdenteditError::InvalidJsonRequest { .. } => {
            ErrorResponse {
                error: ErrorBody::new("invalid_request", error.to_string(), None),
            }
        }
        IdenteditError::ResourceBusy { .. } => ErrorResponse {
            error: ErrorBody::new(
                "resource_busy",
                error.to_string(),
                Some("Retry after the current apply operation completes".to_string()),
            ),
        },
        IdenteditError::PathChanged { .. } => ErrorResponse {
            error: ErrorBody::new(
                "path_changed",
                error.to_string(),
                Some(
                    "Re-run 'identedit read' and 'identedit edit', then retry apply".to_string(),
                ),
            ),
        },
        IdenteditError::InvalidNamePattern { .. } => ErrorResponse {
            error: ErrorBody::new(
                "invalid_selector",
                error.to_string(),
                Some("Use a valid glob pattern such as 'process_*'".to_string()),
            ),
        },
        IdenteditError::ResultParseFailure { .. } => ErrorResponse {
            error: ErrorBody::new(
                "parse_failure",
                error.to_string(),
                Some(
                    "Review the replacement text and other edits in this file, then retry with --dry-run. Node payloads are inserted verbatim, without indentation repair."
                        .to_string(),
                ),
            )
            .with_parse_stage(ParseStage::ProposedResult),
        },
        IdenteditError::ParseFailure { .. } => ErrorResponse {
            error: ErrorBody::new("parse_failure", error.to_string(), None)
                .with_parse_stage(ParseStage::Source),
        },
        IdenteditError::LanguageSetup { .. } => ErrorResponse {
            error: ErrorBody::new("parse_failure", error.to_string(), None),
        },
        IdenteditError::GrammarInstall { .. } => ErrorResponse {
            error: ErrorBody::new("grammar_install_failed", error.to_string(), None),
        },
        IdenteditError::Io { .. } | IdenteditError::StdinRead { .. } => ErrorResponse {
            error: ErrorBody::new("io_error", error.to_string(), None),
        },
        IdenteditError::ResponseSerialization { .. } => ErrorResponse {
            error: ErrorBody::new("serialization_error", error.to_string(), None),
        },
        IdenteditError::TargetMissing { .. } | IdenteditError::TargetMissingSelector { .. } => {
            ErrorResponse {
                error: ErrorBody::new(
                    "target_missing",
                    error.to_string(),
                    Some(
                        "Re-run 'identedit read' to inspect current handles".to_string(),
                    ),
                ),
            }
        }
        IdenteditError::AmbiguousTarget {
            candidates: total,
            candidate_contexts,
            ..
        }
        | IdenteditError::AmbiguousTargetSelector {
            candidates: total,
            candidate_contexts,
            ..
        } => {
            let candidate_summary = (!candidate_contexts.is_empty()
                && *total > candidate_contexts.len())
                .then(|| CandidateSummary {
                    total: *total,
                    omitted: *total - candidate_contexts.len(),
                });
            let suggestion = if candidate_summary.is_some() {
                BOUNDED_CANDIDATE_SUGGESTION
            } else {
                "Use a more specific selector or re-run 'identedit read' to disambiguate"
            };

            ErrorResponse {
                error: ErrorBody {
                    candidates: candidate_contexts.clone(),
                    candidate_summary,
                    ..ErrorBody::new("ambiguous_target", error.to_string(), Some(suggestion.to_string()))
                },
            }
        },
        #[cfg(any(test, feature = "guarded"))]
        IdenteditError::StaleText { matches_proposed, .. } => ErrorResponse {
            error: ErrorBody {
                matches_proposed: Some(*matches_proposed),
                ..ErrorBody::new("precondition_failed", error.to_string(), None)
            },
        },
        IdenteditError::FilePreconditionFailed { .. } => ErrorResponse {
            error: ErrorBody::new(
                "precondition_failed",
                error.to_string(),
                Some("Re-read the file and recompile the plan (rerun edit/patch); repair cannot refresh this file condition".to_string()),
            ),
        },
        IdenteditError::PreconditionFailed { .. } => ErrorResponse {
            error: ErrorBody::new(
                "precondition_failed",
                error.to_string(),
                Some("Re-run 'identedit read' to get updated handles".to_string()),
            ),
        },
        IdenteditError::RollbackFailed { .. } => ErrorResponse {
            error: ErrorBody::new(
                "rollback_failed",
                error.to_string(),
                Some(
                    "Inspect affected files, manually reconcile rollback failures, then re-run identedit read/edit/apply"
                        .to_string(),
                ),
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::error_response;
    use crate::error::{IdenteditError, TargetCandidateContext};
    use crate::handle::Span;

    fn candidate(index: usize) -> TargetCandidateContext {
        TargetCandidateContext {
            identity: format!("{index:016x}"),
            expected_old_hash: format!("{:016x}", index + 1),
            kind: "function_definition".to_string(),
            name: Some("target".to_string()),
            qualified_name: Some(format!("C{index}.target")),
            span: Span {
                start: index * 8,
                end: index * 8 + 4,
            },
            line: index + 1,
            preview: "def target():".to_string(),
        }
    }

    fn ambiguity_errors(
        total: usize,
        contexts: Vec<TargetCandidateContext>,
    ) -> [IdenteditError; 2] {
        [
            IdenteditError::AmbiguousTarget {
                identity: "id".to_string(),
                file: "fixture.py".to_string(),
                candidates: total,
                candidate_contexts: contexts.clone(),
            },
            IdenteditError::AmbiguousTargetSelector {
                selector: "symbol='target'".to_string(),
                file: "fixture.py".to_string(),
                candidates: total,
                candidate_contexts: contexts,
            },
        ]
    }

    #[test]
    fn candidate_summary_distinguishes_shortened_from_uncollected_contexts() {
        for (total, shown, summary) in [
            (2, 2, None),
            (16, 16, None),
            (17, 16, Some((17, 1))),
            (1000, 16, Some((1000, 984))),
            (17, 0, None),
        ] {
            for error in ambiguity_errors(total, (0..shown).map(candidate).collect()) {
                let rendered = super::render_error_response(&error);
                let response: serde_json::Value = serde_json::from_str(&rendered).unwrap();
                let expected = summary.map(
                    |(total, omitted)| serde_json::json!({"total": total, "omitted": omitted}),
                );
                assert_eq!(
                    response["error"].get("candidate_summary").cloned(),
                    expected
                );
            }
        }
    }

    #[test]
    fn guarded_errors_do_not_inherit_assumptions_from_legacy_apply() {
        let path = "fixture.py";
        for (cause, legacy_claim) in [
            (
                IdenteditError::ResourceBusy { path: path.into() },
                "another apply",
            ),
            (IdenteditError::PathChanged { path: path.into() }, "retry"),
            (
                IdenteditError::Io {
                    path: path.into(),
                    source: std::io::Error::other("stage failed"),
                },
                "Failed to read",
            ),
        ] {
            let legacy = error_response(&cause).error;
            assert!(legacy.message.contains(legacy_claim));
            let guarded = error_response(&IdenteditError::GuardedFailure {
                outcome: crate::error::GuardedFailure::Rejected,
                source: Box::new(cause),
            })
            .error;
            assert_eq!(guarded.r#type, legacy.r#type);
            assert!(guarded.message.contains(path));
            assert!(
                !guarded.message.contains(legacy_claim),
                "{}",
                guarded.message
            );
            assert!(guarded.suggestion.is_none());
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

    #[test]
    fn unshortened_and_contextless_ambiguity_keep_legacy_serialized_bytes() {
        #[derive(serde::Serialize)]
        struct LegacyResponse<'a> {
            error: LegacyBody<'a>,
        }

        #[derive(serde::Serialize)]
        struct LegacyBody<'a> {
            r#type: &'static str,
            message: String,
            suggestion: &'static str,
            #[serde(skip_serializing_if = "Option::is_none")]
            candidates: Option<&'a [TargetCandidateContext]>,
        }

        for (total, shown) in [(2, 2), (16, 16), (2, 0), (17, 0), (1000, 0)] {
            let contexts = (0..shown).map(candidate).collect::<Vec<_>>();
            for error in ambiguity_errors(total, contexts.clone()) {
                let target = match &error {
                    IdenteditError::AmbiguousTarget { .. } => "identity 'id'",
                    IdenteditError::AmbiguousTargetSelector { .. } => "selector 'symbol='target''",
                    _ => unreachable!(),
                };
                let legacy = LegacyResponse {
                    error: LegacyBody {
                        r#type: "ambiguous_target",
                        message: format!(
                            "Multiple targets matched {target} in file 'fixture.py' ({total} candidates)"
                        ),
                        suggestion: "Use a more specific selector or re-run 'identedit read' to disambiguate",
                        candidates: (!contexts.is_empty()).then_some(contexts.as_slice()),
                    },
                };
                assert_eq!(
                    super::render_error_response(&error),
                    serde_json::to_string_pretty(&legacy).unwrap(),
                );
            }
        }
    }

    fn assert_error_type(
        error: IdenteditError,
        expected_type: &str,
        expected_suggestion_substring: Option<&str>,
    ) {
        let response = error_response(&error);
        assert_eq!(response.error.r#type, expected_type);

        match (
            response.error.suggestion.as_deref(),
            expected_suggestion_substring,
        ) {
            (Some(actual), Some(expected_substring)) => {
                assert!(
                    actual.contains(expected_substring),
                    "suggestion should contain '{expected_substring}', got '{actual}'"
                );
            }
            (None, None) => {}
            (actual, expected) => {
                panic!("suggestion mismatch; actual={actual:?}, expected_contains={expected:?}")
            }
        }
    }

    #[test]
    fn no_provider_maps_to_no_provider_with_supported_extensions_suggestion() {
        assert_error_type(
            IdenteditError::NoProvider {
                extension: "<none>".to_string(),
                supported_extensions: vec!["json".to_string(), "py".to_string()],
            },
            "no_provider",
            Some(".json, .py"),
        );
    }

    #[test]
    fn invalid_json_request_maps_to_invalid_request_without_suggestion() {
        let parse_error =
            serde_json::from_str::<serde_json::Value>("{").expect_err("invalid JSON should fail");
        assert_error_type(
            IdenteditError::InvalidJsonRequest {
                source: parse_error,
            },
            "invalid_request",
            None,
        );
    }

    #[test]
    fn io_and_stdin_read_map_to_io_error_without_suggestion() {
        let io_error = std::io::Error::other("boom");
        assert_error_type(
            IdenteditError::Io {
                path: "fixture.py".to_string(),
                source: io_error,
            },
            "io_error",
            None,
        );

        let stdin_error = std::io::Error::other("stdin boom");
        assert_error_type(
            IdenteditError::StdinRead {
                source: stdin_error,
            },
            "io_error",
            None,
        );
    }

    #[test]
    fn transform_target_errors_map_to_specific_api_types() {
        assert_error_type(
            IdenteditError::TargetMissing {
                identity: "id-1".to_string(),
                file: "fixture.py".to_string(),
            },
            "target_missing",
            Some("identedit read"),
        );
        assert_error_type(
            IdenteditError::AmbiguousTarget {
                identity: "id-2".to_string(),
                file: "fixture.py".to_string(),
                candidates: 2,
                candidate_contexts: vec![],
            },
            "ambiguous_target",
            Some("more specific selector"),
        );
        assert_error_type(
            IdenteditError::PreconditionFailed {
                expected_hash: "old".to_string(),
                actual_hash: "new".to_string(),
            },
            "precondition_failed",
            Some("identedit read"),
        );
    }

    #[test]
    fn file_hash_failure_keeps_the_type_but_uses_file_recovery() {
        let response: serde_json::Value = serde_json::from_str(&super::render_error_response(
            &IdenteditError::FilePreconditionFailed {
                path: "settings.yaml".to_string(),
                expected_hash: "old".to_string(),
                actual_hash: "new".to_string(),
            },
        ))
        .unwrap();
        assert_eq!(response["error"]["type"], "precondition_failed");
        assert_eq!(
            response["error"]["message"],
            "File 'settings.yaml' does not match the expected source hash. Expected hash 'old', got 'new'"
        );
        assert_eq!(
            response["error"]["suggestion"],
            "Re-read the file and recompile the plan (rerun edit/patch); repair cannot refresh this file condition"
        );
    }

    #[test]
    fn parse_related_and_lock_related_errors_keep_distinct_response_types() {
        assert_error_type(
            IdenteditError::ParseFailure {
                provider: "tree-sitter-python",
                message: "syntax error".to_string(),
            },
            "parse_failure",
            None,
        );
        assert_error_type(
            IdenteditError::LanguageSetup {
                message: "init error".to_string(),
            },
            "parse_failure",
            None,
        );
        assert_error_type(
            IdenteditError::ResourceBusy {
                path: "fixture.py".to_string(),
            },
            "resource_busy",
            Some("Retry after"),
        );
        assert_error_type(
            IdenteditError::PathChanged {
                path: "fixture.py".to_string(),
            },
            "path_changed",
            Some("identedit read"),
        );
    }

    #[test]
    fn parse_stage_is_structured_and_does_not_depend_on_diagnostic_wording() {
        let source = super::render_error_response(&IdenteditError::ParseFailure {
            provider: "example",
            message: "same diagnostic".to_string(),
        });
        let result = super::render_error_response(&IdenteditError::ResultParseFailure {
            path: "example.js".to_string(),
            provider: "example",
            message: "same diagnostic".to_string(),
        });
        let source: serde_json::Value = serde_json::from_str(&source).unwrap();
        let result: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(source["error"]["type"], "parse_failure");
        assert_eq!(result["error"]["type"], "parse_failure");
        assert_eq!(source["error"]["stage"], "source");
        assert_eq!(result["error"]["stage"], "proposed_result");
    }

    #[test]
    fn setup_and_non_parse_errors_do_not_invent_a_source_or_result_stage() {
        for error in [
            IdenteditError::LanguageSetup {
                message: "setup failed".to_string(),
            },
            IdenteditError::InvalidRequest {
                message: "invalid request".to_string(),
            },
        ] {
            let rendered = super::render_error_response(&error);
            let response: serde_json::Value = serde_json::from_str(&rendered).unwrap();
            assert!(response["error"].get("stage").is_none());
        }
    }

    #[test]
    fn rollback_failed_maps_to_dedicated_error_type_with_recovery_suggestion() {
        assert_error_type(
            IdenteditError::RollbackFailed {
                message: "commit failed after first file".to_string(),
            },
            "rollback_failed",
            Some("manually reconcile rollback failures"),
        );
    }
}
