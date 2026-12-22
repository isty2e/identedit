use std::path::{Path, PathBuf};

use super::{ApplyResponse, CheckedBatch, ExecutionContext, FileChange, IdenteditError};
use crate::legacy::changeset::{EditOperation, OpKind, TransformTarget};
use crate::legacy::handle::SelectionHandle;
use crate::legacy::transform::build::build_changeset_with_context;
use crate::legacy::transform::parse::parse_handles_for_source;

mod apply_guards;
mod atomic_write;
mod locking;
mod preflight;
mod properties;
mod result_validation;
#[cfg(unix)]
mod symlink;

fn create_python_target(directory: &Path) -> PathBuf {
    let file_path = directory.join("target.py");
    std::fs::write(
        &file_path,
        "def process_data(value):\n    result = value + 1\n    return result\n\n\ndef helper():\n    return \"helper\"\n",
    )
    .expect("fixture write should succeed");
    file_path
}

fn rewrite_preserving_size_and_mtime(file: &Path, bytes: &[u8]) {
    let before = std::fs::metadata(file).unwrap();
    let modified = before.modified().unwrap();
    assert_eq!(before.len(), bytes.len() as u64);
    std::fs::write(file, bytes).unwrap();
    std::fs::File::options()
        .write(true)
        .open(file)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(
        std::fs::metadata(file).unwrap().modified().unwrap(),
        modified
    );
}

fn named_handle(file: &Path, name: &str) -> SelectionHandle {
    parse_handles_for_source(file, &std::fs::read(file).unwrap())
        .unwrap()
        .into_iter()
        .find(|handle| handle.name.as_deref() == Some(name))
        .unwrap()
}

fn node_change(file: &Path, handle: &SelectionHandle, op: OpKind) -> FileChange {
    let target = TransformTarget::node(
        handle.identity.clone(),
        handle.kind.clone(),
        Some(handle.span),
        handle.expected_old_hash.clone(),
    );
    let operation = EditOperation::try_new(target, op).unwrap();
    build_changeset_with_context(file, vec![operation], None, &ExecutionContext::new()).unwrap()
}

fn replace_process(file: &Path, replacement: &str) -> FileChange {
    node_change(
        file,
        &named_handle(file, "process_data"),
        OpKind::Replace {
            new_text: replacement.to_owned(),
        },
    )
}

fn scale_process(file: &Path, factor: u32) -> FileChange {
    replace_process(
        file,
        &format!("def process_data(value):\n    return value * {factor}"),
    )
}

fn prepare(changes: &[FileChange]) -> Result<CheckedBatch, IdenteditError> {
    CheckedBatch::prepare(changes, &ExecutionContext::new())
}

fn apply_changeset(change: &FileChange) -> Result<ApplyResponse, IdenteditError> {
    prepare(std::slice::from_ref(change))?.commit(|| Ok(()))
}
