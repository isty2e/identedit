# Spec Delta

## ADDED Requirements

### Requirement: Require a bundled parser for fresh structural selection
A structural read or fresh edit address, including a move’s destination node, SHALL use the bundled parser for the file’s recognized extension or basename. If none matches, the command SHALL fail with `no_provider`, identify the file and suggest a line edit with an observed base. It SHALL NOT guess occurrences, return a partial read, write targets or publish a plan.

#### Scenario: A function in an unsupported file
- **WHEN** `read a.py notes.txt --list --name first` sees function-like text in `notes.txt`
- **THEN** the read fails for `notes.txt` rather than returning guessed hits or an empty list
- **AND** the caller can still read numbered lines and edit them with the returned base

#### Scenario: An unsupported node determines the gap
- **WHEN** a request moves a Python function before a node in an unsupported file
- **THEN** planning rejects the whole request even if another edit names a line in that file

#### Scenario: A recognized filename without an extension
- **WHEN** a caller lists functions in `.bashrc`
- **THEN** Identedit uses the Bash grammar, while an arbitrary extensionless `script` has no parser
