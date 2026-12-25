# Proposal

## Why

A file named `example.unknown` can yield editable function matches even when no parser understands it. Building the provider registry can also load native libraries from a user manifest before Identedit knows which file it will inspect.

## What Changes

- **BREAKING** Remove `grammar install` and all runtime discovery of external grammars. Leave existing installations untouched.
- **BREAKING** Require a bundled parser for a new structural lookup. For unsupported files, identify the file and suggest a guarded line edit instead of guessing a span.
- Preserve explicit text operations, including moving code to a line or file edge. Honor the recorded checks on fixed plans and inverses.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `source-references`: choose a bundled parser by filename for fresh reads and edit targets.
- `edit-execution`: retire installation and external loading, and distinguish a missing checker from a destination with no parser.

## Impact

The CLI, common parser catalog, guarded planner, diagnostics and language guide change together. Private grammars no longer provide structural editing. This change adds no languages and does not change the saved plan format.
