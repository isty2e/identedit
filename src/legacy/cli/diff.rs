use crate::legacy::apply::{CommittedChanges, FileMoveChange};
pub(super) use identedit_common::diff::{ColorMode, render_file_diff, render_text_diff};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Serialize)]
pub(crate) struct DiffResponse {
    text: String,
    file_moves: Vec<FileMoveChange>,
}

impl DiffResponse {
    pub(super) fn from_changes(changes: CommittedChanges) -> Self {
        Self {
            text: render_text_diff(&changes.files, ColorMode::Never),
            file_moves: changes.file_moves,
        }
    }

    pub(super) fn from_text(file: &Path, before: &str, after: &str) -> Self {
        Self {
            text: render_file_diff(file, before, after, ColorMode::Never),
            file_moves: Vec::new(),
        }
    }
}
