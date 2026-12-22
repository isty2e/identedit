use std::path::Path;

use crate::legacy::error::IdenteditError;
use crate::legacy::execution_context::ExecutionContext;
use crate::legacy::handle::SelectionHandle;

pub(crate) fn parse_handles_for_source(
    file: &Path,
    source: &[u8],
) -> Result<Vec<SelectionHandle>, IdenteditError> {
    let context = ExecutionContext::new();
    parse_handles_for_source_with_context(file, source, &context)
}

pub(crate) fn parse_handles_for_source_with_context(
    file: &Path,
    source: &[u8],
    context: &ExecutionContext,
) -> Result<Vec<SelectionHandle>, IdenteditError> {
    context.parse_handles_for_source(file, source)
}
