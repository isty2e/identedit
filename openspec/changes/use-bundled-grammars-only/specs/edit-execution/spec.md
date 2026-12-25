# Spec Delta

## ADDED Requirements

### Requirement: Run without external grammars
The CLI SHALL reject `grammar` as a usage error. It SHALL NOT discover, load, install or remove external grammars, or consult their manifests, even for saved plans and inverses.

#### Scenario: An earlier installation is present
- **WHEN** the grammar directory contains a manifest and a library for a private language
- **THEN** neither a fresh lookup nor a rejected `grammar install` uses or modifies that installation

#### Scenario: A fixed edit used an installed grammar
- **WHEN** a valid guarded plan records `installed` and a bundled parser has the same name
- **THEN** preview, apply and inverse execution report `checker_unavailable` without substituting the bundled parser or repeating the lookup
- **AND** a recorded `no_parser` policy still reports `unsupported_provider`, even for a now recognized extension

### Requirement: Check incoming code independently of locating its destination
Receiving a code move at a line gap or file edge SHALL NOT require parsing the original destination. The destination SHALL retain its guards and request diagnostics on the whole proposal using its own bundled parser, or record `fallback` with `no_parser` and report `unsupported_provider` if none exists.

#### Scenario: Move to a broken file
- **WHEN** the destination is the end of a Python file with a syntax error and the proposal still has the error
- **THEN** the move can commit with a syntax finding
- **AND** adding a lookup in that destination instead requires a successful original parse

#### Scenario: Move to a text file
- **WHEN** a caller moves a function after a numbered line in `notes.txt` with the observed destination base
- **THEN** the destination reports `unsupported_provider` and a saved inverse can restore both files
- **AND** a change to the guarded destination before execution prevents both writes
