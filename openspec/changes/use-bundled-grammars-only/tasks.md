# Tasks

## 1. Use only bundled grammars

- [x] 1.1 Remove the installer, dynamic loaders and heuristic provider. Test CLI rejection, preservation of existing installations and filename routing against the bundled catalog.
- [x] 1.2 Share lookup between reads and fresh edits. Test unsupported reads, batch refusal without writes or publication, and successful line edits.
- [x] 1.3 Separate destination diagnostics from original selection. Test code and line moves to supported and unsupported files, including mixed requests and undo.
- [x] 1.4 Preserve guarded v1 policies without loading libraries. Test validation, preview, commit and inverse execution with installed and bundled namesakes and no-parser policies.
- [x] 1.5 Update migration guidance, agent instructions and architectural decisions. Check the language list against the catalog and validate the model.

## 2. Integration

- [x] 2.1 Run locked workspace tests, external diff replay, formatting, lint and OpenSpec validation.
