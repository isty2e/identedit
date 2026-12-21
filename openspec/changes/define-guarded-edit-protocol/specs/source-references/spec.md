# Spec Delta

## Purpose

Let a caller reuse a source observation for editing without copying file names, hashes and anchors for every line.

## ADDED Requirements

### Requirement: Compact source windows
A line read SHALL return the file, one opaque base token, total line count, first returned line number and ordered line texts without terminators. JSON SHALL use an array of strings. Text output SHALL number the lines. Anchors SHALL be opt-in. A window and its token SHALL describe the same observation.

#### Scenario: Read part of a file
- **WHEN** a caller requests lines 104 through 106 of a longer file
- **THEN** the first number is 104 and the three texts retain tabs, blank lines and trailing spaces
- **AND** the caller can address line 105 using that number and the single base token

#### Scenario: Nothing to display
- **WHEN** an otherwise valid window starts beyond the last line, including in an empty file
- **THEN** the result has no lines, a null first number, the actual total and a usable base token

### Requirement: Versioned references
A base token SHALL bind the resolved path and all original file bytes, including line endings and bytes outside the view. Numeric line ranges and references to observed nodes SHALL require that token. Every supplied reference and guard SHALL match the bound source; failure SHALL NOT fall back to a new lookup.

#### Scenario: Unseen change
- **WHEN** only a line ending outside the displayed window changes before a request uses the token
- **THEN** the request fails as stale even if the selected text is unchanged

#### Scenario: Equal content elsewhere
- **WHEN** a caller supplies a token for a different resolved path containing identical bytes
- **THEN** binding fails without changing either file

### Requirement: Configuration references identify editable subjects
A structural read of a configuration file SHALL expose one reference per displayed occurrence, with role `Member`, `Element` or `Root` and value shape `Scalar`, `Mapping` or `Sequence`. Only members can have key names. The reference SHALL identify the occurrence under its base, not a separate key or value token. Binding SHALL check the subject, identity and complete list of spans.

#### Scenario: An array held by a member
- **WHEN** a caller reads the structure of `{"plugins":["a"]}`
- **THEN** the document is a mapping root, `plugins` is a sequence member and its child is an unnamed scalar element
- **AND** neither the key token nor the literal `["a"]` supplies another reference for the member

### Requirement: Look up a configuration path on the original
`read --mode node --config-path PATH` SHALL resolve one existing occurrence per file before paging and return its inventory reference and base. It SHALL reject a path combined with a symbol, reference or kind/name filter. Each step selects a direct child by literal decoded key or zero-based sequence index. A missing step rules out that document. A repeated matching key at any step or a failed evaluation SHALL reject the lookup.

#### Scenario: A literal key below an element
- **WHEN** the caller requests `services[0]["sidecar.port"]`
- **THEN** the result selects the literal key `sidecar.port` in the first element, not `sidecar` followed by `port`
- **AND** an empty key `[""]`, a string key `["0"]` and an element index `[0]` are distinct from the root `[]`

#### Scenario: A unique leaf behind a repeated key
- **WHEN** the caller requests `a.y` in `{"a":{"x":1},"a":{"y":2}}`
- **THEN** lookup fails at `a` even if only `y` appears on the requested page

### Requirement: Scope paths to configuration documents
Only YAML paths SHALL accept `--document-index N`. It SHALL select an existing document, counting from zero in each file. Without an index, a query for an existing entry SHALL succeed only if one document matches the complete path and every other document is a definite miss. A missing key, wrong container type or out-of-range element is a miss. Ambiguity or failed evaluation SHALL NOT count as a miss.

#### Scenario: One match among unlike documents
- **WHEN** one YAML document contains `spec: null` and another contains `spec: {replicas: 2}`
- **THEN** `spec.replicas` selects the second document's member, but `spec` alone is ambiguous
- **AND** a duplicate `spec` in the first document blocks unscoped descent but not a request scoped to document 1

#### Scenario: No document versus an empty document
- **WHEN** a YAML stream has only comments or document end markers (`...`), or a JSON file is empty
- **THEN** it has no root reference and document zero cannot be selected
- **AND** an explicit empty YAML document (`---`) has a scalar root, while an empty TOML file has a mapping root

### Requirement: Match YAML members by scalar key text
The provider SHALL use the decoded text of a directly written YAML scalar key as the member name. Members without such a key SHALL remain addressable by reference but SHALL NOT match a name filter.

#### Scenario: Omitted and empty YAML keys
- **WHEN** a YAML mapping has both an omitted key and an explicit `""` key
- **THEN** the member list includes both entries with distinct references
- **AND** only the explicit empty string matches an empty name filter

#### Scenario: A key written across lines
- **WHEN** a YAML member uses a folded block key whose decoded text is `long key`
- **THEN** the member name and the name filter both use `long key`, including when the page shows only part of the entry

### Requirement: Page the occurrences before adding context
When listing nodes, the reader SHALL return each matching occurrence once on every page touched by its spans and on no other page. A nonempty span touches the lines containing its bytes. A zero-width span belongs to the line containing the next byte, or the final line at EOF. In an empty file it belongs to the first page without adding a line. Context SHALL NOT select additional occurrences or combine references.

#### Scenario: A root without declarations
- **WHEN** a TOML file contains only comments and the caller lists its root one line at a time
- **THEN** the page containing the last line returns the same root reference as an unrestricted list
- **AND** earlier pages and pages starting past EOF return no root

### Requirement: Reuse the lines of a code match
For each nonempty code span, both text and JSON reads SHALL give the first and last original lines containing its bytes, inclusive, alongside the reference. The range SHALL be independent of paging, context and whether source text is displayed. Gaps and configuration occurrences SHALL omit this range. Selecting the reference for an edit SHALL NOT select whole lines.

#### Scenario: A partial page through a method
- **WHEN** the method spans lines 8–15 and the page shows only lines 10–12
- **THEN** the hit gives `[8,15]` and the complete reference under the same file version
- **AND** a line edit can use those numbers and that version without repeating the query

#### Scenario: Two functions share a line
- **WHEN** two functions, `f` and `g`, both start and end on line 7
- **THEN** their references select distinct spans but both hits give `[7,7]`
- **AND** deleting line 7 removes both functions, while deleting `f` by reference leaves `g`

### Requirement: One reference for all parts of an occurrence
A `NodeRef` SHALL carry a nonempty list of distinct, non-overlapping half-open byte spans in source order. Code nodes have one span; a configuration occurrence can have several. The provider SHALL exclude unrelated entries between parts and keep the complete reference even in a partial view. Binding SHALL match the exact list, subject and identity to one occurrence under the observed base. Equal spans alone SHALL NOT establish identity.

#### Scenario: One table in separate sections
- **WHEN** a TOML document contains `[a]`, `[other]` and `[a.b]` in that order
- **THEN** the reference for `a` covers its own section and the `a.b` section without covering `other`
- **AND** binding rejects a shortened, reordered or enclosing range list even with the original base and identity

#### Scenario: The same declaration contributes to two parents
- **WHEN** `a.a.b = 1` supplies the same source range for the mappings `a` and `a.a`
- **THEN** their identities distinguish them even though both are mapping members named `a`
- **AND** binding each reference in a fresh process on the same base selects the same occurrence as its own path without claiming the whole declaration for every edit

### Requirement: Keep TOML declaration boundaries in references
For a TOML table or array of tables spanning multiple declarations, the provider SHALL keep one span per contributing header or assignment, even for adjacent declarations. It SHALL exclude standalone comments and blank lines between declarations.

#### Scenario: Declaration boundaries survive a compact read
- **WHEN** `a.x = 1` and `a.y = 2` are consecutive TOML assignments or separated by a blank line and a standalone comment
- **THEN** the reference for `a` contains two spans, one per assignment, even when the display uses one window
- **AND** binding rejects a single combined span in either case

### Requirement: Explicit binding time
Each source entry SHALL specify either an observed base or `current`. Only explicit `current` permits a lookup without a prior version. Queries SHALL resolve uniquely against the entire eligible source, not just a displayed page. A current anchored range SHALL check both supplied endpoints, not claim prior knowledge of the interior. Binding SHALL fix the complete version for subsequent use.

#### Scenario: No borrowed base
- **WHEN** two entries name the same file and one uses a numeric line with `current` while the other supplies a matching token
- **THEN** the numeric edit is invalid in either order, even when both paths resolve to the same file

#### Scenario: Current versus observed lines
- **WHEN** the interior of a range changed before binding but both endpoint anchors still match
- **THEN** an explicit current anchored edit targets the current range and an edit using the old base is rejected
- **AND** bare line numbers with `current` are rejected

#### Scenario: Partial view of duplicate names
- **WHEN** only one of two matching definitions appears in the displayed page
- **THEN** a query matching both fails as ambiguous rather than picking the visible one
