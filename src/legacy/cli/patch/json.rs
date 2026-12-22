use std::io::Read;
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::Value;

use crate::legacy::changeset::{OpKind, TransformTarget};
use crate::legacy::error::IdenteditError;
use crate::legacy::handle::Span;
use crate::legacy::hash::ContentHash;
use crate::legacy::hashline::{
    DeleteLinesEdit, HashlineEdit, InsertAfterEdit, LineAnchor, ReplaceLinesEdit, SetLineEdit,
};
use crate::legacy::patch::config_path::{
    ConfigPathOperation, MissingPathPolicy, resolve_config_path_operation,
};

use super::super::line_patch::execute_hashline_patch_with_preview;
use super::execute::{
    ApplyBackedExecution, run_patch_edit_operation_json, run_patch_node_operation_json,
    run_patch_scoped_regex_node_operation, serialize_line_patch_response,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StdinPatchRequest {
    command: String,
    file: PathBuf,
    target: StdinPatchTarget,
    op: Value,
    #[serde(default)]
    options: StdinPatchOptions,
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct StdinPatchOptions {
    #[serde(default)]
    auto_repair: bool,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    verbose: bool,
    #[serde(default)]
    no_diff: bool,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum StdinPatchTarget {
    Node {
        identity: String,
        kind: String,
        #[serde(default)]
        span_hint: Option<Span>,
        expected_old_hash: ContentHash,
    },
    FileStart {
        expected_file_hash: ContentHash,
    },
    FileEnd {
        expected_file_hash: ContentHash,
    },
    Line {
        anchor: LineAnchor,
        #[serde(default)]
        end_anchor: Option<LineAnchor>,
    },
    ConfigPath {
        path: String,
        #[serde(default)]
        expected_file_hash: Option<ContentHash>,
        #[serde(default)]
        document_index: Option<usize>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum NodePatchOp {
    Replace {
        new_text: String,
    },
    ScopedRegex {
        pattern: String,
        replacement: String,
    },
    Delete,
    InsertBefore {
        new_text: String,
    },
    InsertAfter {
        new_text: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum LinePatchOp {
    Replace { new_text: String },
    Delete,
    InsertAfter { new_text: String },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum FilePatchOp {
    Insert { new_text: String },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum ConfigPatchOp {
    Set {
        new_text: String,
        #[serde(default)]
        create_missing: bool,
    },
    Append {
        new_text: String,
    },
    Delete,
}

pub(super) fn run_patch_json_mode(
    cli_dry_run: bool,
    cli_no_diff: bool,
) -> Result<Value, IdenteditError> {
    let mut request_body = String::new();
    std::io::stdin()
        .read_to_string(&mut request_body)
        .map_err(|error| IdenteditError::StdinRead { source: error })?;

    let request: StdinPatchRequest = serde_json::from_str(&request_body)
        .map_err(|source| IdenteditError::InvalidJsonRequest { source })?;

    if request.command != "patch" {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Unsupported command '{}' in patch JSON mode; expected 'patch'",
                request.command
            ),
        });
    }

    let dry_run = cli_dry_run || request.options.dry_run;
    let execution = ApplyBackedExecution::json(
        dry_run,
        request.options.verbose,
        !(cli_no_diff || request.options.no_diff),
    );

    match request.target {
        StdinPatchTarget::Node {
            identity,
            kind,
            span_hint,
            expected_old_hash,
        } => run_patch_json_node(
            request.file,
            TransformTarget::node(identity, kind, span_hint, expected_old_hash),
            request.op,
            execution,
        ),
        StdinPatchTarget::FileStart { expected_file_hash } => run_patch_json_file(
            request.file,
            TransformTarget::FileStart { expected_file_hash },
            request.op,
            execution,
        ),
        StdinPatchTarget::FileEnd { expected_file_hash } => run_patch_json_file(
            request.file,
            TransformTarget::FileEnd { expected_file_hash },
            request.op,
            execution,
        ),
        StdinPatchTarget::Line { anchor, end_anchor } => run_patch_json_line(
            request.file,
            anchor,
            end_anchor,
            request.op,
            request.options.auto_repair,
            execution,
        ),
        StdinPatchTarget::ConfigPath {
            path,
            expected_file_hash,
            document_index,
        } => run_patch_json_config(
            request.file,
            path,
            expected_file_hash,
            document_index,
            request.op,
            execution,
        ),
    }
}

fn run_patch_json_file(
    file: PathBuf,
    target: TransformTarget,
    op: Value,
    execution: ApplyBackedExecution,
) -> Result<Value, IdenteditError> {
    let file_op = serde_json::from_value::<FilePatchOp>(op).map_err(|error| {
        IdenteditError::InvalidRequest {
            message: format!("Invalid file patch operation payload: {error}"),
        }
    })?;

    match file_op {
        FilePatchOp::Insert { new_text } => run_patch_node_operation_json(
            file,
            target,
            OpKind::Insert { new_text },
            execution,
            None,
        ),
    }
}

fn run_patch_json_node(
    file: PathBuf,
    target: TransformTarget,
    op: Value,
    execution: ApplyBackedExecution,
) -> Result<Value, IdenteditError> {
    let node_op = serde_json::from_value::<NodePatchOp>(op).map_err(|error| {
        IdenteditError::InvalidRequest {
            message: format!("Invalid node patch operation payload: {error}"),
        }
    })?;

    match node_op {
        NodePatchOp::Replace { new_text } => run_patch_node_operation_json(
            file,
            target,
            OpKind::Replace { new_text },
            execution,
            None,
        ),
        NodePatchOp::Delete => {
            run_patch_node_operation_json(file, target, OpKind::Delete, execution, None)
        }
        NodePatchOp::InsertBefore { new_text } => run_patch_node_operation_json(
            file,
            target,
            OpKind::InsertBefore { new_text },
            execution,
            None,
        ),
        NodePatchOp::InsertAfter { new_text } => run_patch_node_operation_json(
            file,
            target,
            OpKind::InsertAfter { new_text },
            execution,
            None,
        ),
        NodePatchOp::ScopedRegex {
            pattern,
            replacement,
        } => run_patch_scoped_regex_node_operation(file, target, pattern, replacement, execution),
    }
}

fn run_patch_json_line(
    file: PathBuf,
    anchor: LineAnchor,
    end_anchor: Option<LineAnchor>,
    op: Value,
    auto_repair: bool,
    execution: ApplyBackedExecution,
) -> Result<Value, IdenteditError> {
    let line_op = serde_json::from_value::<LinePatchOp>(op).map_err(|error| {
        IdenteditError::InvalidRequest {
            message: format!("Invalid line patch operation payload: {error}"),
        }
    })?;
    if end_anchor.is_some() && matches!(line_op, LinePatchOp::InsertAfter { .. }) {
        return Err(IdenteditError::InvalidRequest {
            message: "line target end_anchor is only valid with replace or delete; remove end_anchor for insert_after".to_string(),
        });
    }
    let edit = match line_op {
        LinePatchOp::Replace { new_text } if end_anchor.is_some() => HashlineEdit::ReplaceLines {
            replace_lines: ReplaceLinesEdit {
                start_anchor: anchor,
                end_anchor,
                new_text,
            },
        },
        LinePatchOp::Replace { new_text } => HashlineEdit::SetLine {
            set_line: SetLineEdit { anchor, new_text },
        },
        LinePatchOp::Delete => HashlineEdit::DeleteLines {
            delete_lines: DeleteLinesEdit {
                start_anchor: anchor,
                end_anchor,
            },
        },
        LinePatchOp::InsertAfter { new_text } => HashlineEdit::InsertAfter {
            insert_after: InsertAfterEdit {
                anchor,
                text: new_text,
            },
        },
    };
    let patch_response =
        execute_hashline_patch_with_preview(file, vec![edit], auto_repair, execution.dry_run)?;
    serialize_line_patch_response(patch_response, execution.include_diff)
}

fn run_patch_json_config(
    file: PathBuf,
    path: String,
    expected_file_hash: Option<ContentHash>,
    document_index: Option<usize>,
    op: Value,
    execution: ApplyBackedExecution,
) -> Result<Value, IdenteditError> {
    if let Some(object) = op.as_object()
        && object
            .get("type")
            .and_then(|value| value.as_str())
            .is_some_and(|value| value == "delete")
        && object.contains_key("create_missing")
    {
        return Err(IdenteditError::InvalidRequest {
            message: "Config path delete operation does not accept create_missing".to_string(),
        });
    }

    let config_op = serde_json::from_value::<ConfigPatchOp>(op).map_err(|error| {
        IdenteditError::InvalidRequest {
            message: format!("Invalid config path operation payload: {error}"),
        }
    })?;

    let canonical = match config_op {
        ConfigPatchOp::Set {
            new_text,
            create_missing,
        } => resolve_config_path_operation(
            file.as_path(),
            &path,
            expected_file_hash.as_ref(),
            document_index,
            ConfigPathOperation::Set {
                new_text,
                missing_path: MissingPathPolicy::from_create_missing(create_missing),
            },
        )?,
        ConfigPatchOp::Append { new_text } => resolve_config_path_operation(
            file.as_path(),
            &path,
            expected_file_hash.as_ref(),
            document_index,
            ConfigPathOperation::Append { new_text },
        )?,
        ConfigPatchOp::Delete => resolve_config_path_operation(
            file.as_path(),
            &path,
            expected_file_hash.as_ref(),
            document_index,
            ConfigPathOperation::Delete,
        )?,
    };

    run_patch_edit_operation_json(
        file,
        canonical.operation,
        Some(canonical.expected_file_hash),
        execution,
    )
}
