use std::path::PathBuf;

use crate::legacy::changeset::{EditOperation, OpKind, TransformTarget};
use crate::legacy::error::IdenteditError;
use crate::legacy::execution_context::ExecutionContext;
use crate::legacy::hash::ContentHash;
use crate::legacy::hashline::HashlineEdit;
use crate::legacy::patch::scoped_regex::rewrite_node_target_with_scoped_regex;

use super::target::NodeTargetSelector;

#[derive(Debug, Clone)]
pub(crate) struct NodeEditIntent {
    pub(super) file: PathBuf,
    pub(super) selector: NodeTargetSelector,
    pub(super) operation: PreparedNodeEditOperation,
}

#[derive(Debug, Clone)]
pub(crate) struct CanonicalEditIntent {
    pub(crate) file: PathBuf,
    pub(crate) operation: EditOperation,
    pub(crate) expected_file_hash: Option<ContentHash>,
}

#[derive(Debug, Clone)]
pub(crate) struct LineEditIntent {
    pub(crate) file: PathBuf,
    pub(crate) edit: HashlineEdit,
}

#[derive(Debug, Clone)]
pub(crate) enum PreparedEditIntent {
    Node(NodeEditIntent),
    Canonical(CanonicalEditIntent),
    Line(LineEditIntent),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PreparedNodeEditOperation {
    Standard(OpKind),
    ScopedRegex {
        pattern: String,
        replacement: String,
    },
}

#[derive(Debug)]
pub(crate) struct ResolvedNodeEditIntent {
    pub(crate) file: PathBuf,
    pub(crate) operation: EditOperation,
    pub(crate) regex_replacements: Option<usize>,
}

impl NodeEditIntent {
    pub(crate) fn resolve(self) -> Result<ResolvedNodeEditIntent, IdenteditError> {
        self.resolve_with_context(&ExecutionContext::new())
    }

    pub(crate) fn resolve_with_context(
        self,
        context: &ExecutionContext,
    ) -> Result<ResolvedNodeEditIntent, IdenteditError> {
        let handle = self.selector.resolve(&self.file, context)?;
        let target = TransformTarget::node(
            handle.identity,
            handle.kind,
            Some(handle.span),
            handle.expected_old_hash,
        );

        let (op, regex_replacements) = match self.operation {
            PreparedNodeEditOperation::Standard(op) => (op, None),
            PreparedNodeEditOperation::ScopedRegex {
                pattern,
                replacement,
            } => {
                let rewritten = rewrite_node_target_with_scoped_regex(
                    &self.file,
                    &target,
                    &pattern,
                    &replacement,
                    context,
                )?;
                (
                    OpKind::Replace {
                        new_text: rewritten.new_text,
                    },
                    Some(rewritten.replacements),
                )
            }
        };

        Ok(ResolvedNodeEditIntent {
            file: self.file,
            operation: EditOperation::try_new(target, op)?,
            regex_replacements,
        })
    }
}

impl LineEditIntent {
    pub(crate) fn into_canonical(self) -> Result<CanonicalEditIntent, IdenteditError> {
        let (target, op) = match self.edit {
            HashlineEdit::SetLine { set_line } => (
                TransformTarget::Line {
                    anchor: set_line.anchor,
                    end_anchor: None,
                },
                OpKind::SetLine {
                    new_text: set_line.new_text,
                },
            ),
            HashlineEdit::ReplaceLines { replace_lines } => (
                TransformTarget::Line {
                    anchor: replace_lines.start_anchor,
                    end_anchor: replace_lines.end_anchor,
                },
                if replace_lines.new_text.is_empty() {
                    OpKind::BlankLines
                } else {
                    OpKind::ReplaceLines {
                        new_text: replace_lines.new_text,
                    }
                },
            ),
            HashlineEdit::DeleteLines { delete_lines } => (
                TransformTarget::Line {
                    anchor: delete_lines.start_anchor,
                    end_anchor: delete_lines.end_anchor,
                },
                OpKind::DeleteLines,
            ),
            HashlineEdit::InsertAfter { insert_after } => (
                TransformTarget::Line {
                    anchor: insert_after.anchor,
                    end_anchor: None,
                },
                OpKind::InsertAfterLine {
                    text: insert_after.text,
                },
            ),
        };

        Ok(CanonicalEditIntent {
            file: self.file,
            operation: EditOperation::try_new(target, op)?,
            expected_file_hash: None,
        })
    }
}
