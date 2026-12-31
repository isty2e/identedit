# edit-composition Specification

## Purpose

Let callers submit independent edits together and find out whether they can all hold on the same inputs before any target changes.

Code edits target [syntax, not symbols](#requirement-select-raw-syntax-without-resolving-declarations). The Python grammar can name an import, while the C grammar can leave a function unnamed. Resolving declarations or qualified names would require rules for each language. A reference lets callers select either node.

## Requirements

### Requirement: Limit batches to existing files
A batch SHALL target existing files only. It SHALL check them or edit their contents without changing their paths. An unsupported operation SHALL invalidate the whole batch.

#### Scenario: A file rename alongside a valid text edit
- **WHEN** a batch asks to rename a file and edit a line in another file
- **THEN** `preview`, `write` and `plan` reject the batch without changing either file or publishing a plan

### Requirement: Compose requests on shared originals
`preview`, `write` and `plan` SHALL accept the same single-target flags and versioned requests. They SHALL check each entry under its own binding against one original per resolved file. Grouping SHALL preserve input order, occurrences, local references and original positions. Edits SHALL NOT consume each other’s output. A selector identifies a source location, not a required name or role in the result. Reordering independent edits SHALL preserve each file’s proposed bytes.

#### Scenario: Rename a container and edit a member
- **WHEN** one edit changes just the class name `A` to `B` and another edits the original `A.f` body
- **THEN** either input order edits the original method and renames the class to `B`
- **AND** a `class_definition` query for `B` cannot use the pending rename to find a target

#### Scenario: One stale contributor
- **WHEN** one entry supplies a matching compact base and another entry for the same file supplies a [full base](../source-references/spec.md#requirement-versioned-references) that differs only in the last digit, even if it only checks the file
- **THEN** the batch fails without publishing a plan or changing targets
- **AND** matching compact and full bases for the same file satisfy both checks

### Requirement: Give each flag edit one target and one operation
Flag edits SHALL name one file, `--base TOKEN` or `--current`, one target and one operation. The operation SHALL be `--replace`, `--delete`, `--insert-before`, `--insert-after`, `--insert`, `--append`, `--replace-or-create`, `--scoped-regex PATTERN`, `--move-before LINE` or `--move-after LINE`. Flags and JSON SHALL share operation rules. Only deletion and moves lack a body. `--request PATH` SHALL accept one or more inputs in argument order and exclude flag edits.

#### Scenario: Move or substitute without extra option families
- **WHEN** one flag edit uses `--move-after 30` and another uses `--scoped-regex '(old)' --text '${1}_new'`
- **THEN** the former encodes `move` to the gap after line 30 in the same file and the latter encodes `scoped_regex` with `pattern` and `replacement`
- **AND** neither accepts a second operation, even one with identical arguments

### Requirement: Keep edit coordinates exact
`--lines` SHALL take one number or an inclusive pair such as `8-15`. `--anchors` SHALL take one `LINE:HASH` or two joined by `-`. Line numbers SHALL be positive and ordered. A move destination in flags SHALL be one number or anchor. Bare line numbers anywhere in a flag edit and `--ref` SHALL require `--base`. `--boundary start|end` SHALL require `--insert` and vice versa. Edits SHALL NOT clip a range, accept an open end or mix targets.

#### Scenario: Display is not edit authority
- **WHEN** a caller reads `--lines 8-15` on a ten-line file and then tries to delete the same range under that base
- **THEN** the read shows lines 8 through 10 but the edit fails without changing them
- **AND** `--lines 8-` is valid only for reading

#### Scenario: A version applies to both ends of a move
- **WHEN** a caller supplies an anchored source under `--current` and a numeric destination
- **THEN** the command rejects the arguments before reading inputs
- **AND** an anchored destination instead checks that anchor and both supplied source endpoints on the same original

### Requirement: Parse one anchor syntax for flags and JSON
In flags and JSON, every anchor SHALL consist of a positive line number in ASCII decimal digits, a colon and exactly eight ASCII hexadecimal digits. This applies to both source endpoints and move destinations. Reject signs, whitespace and display text.

#### Scenario: A copied display line
- **WHEN** a caller appends `|text` to an otherwise matching anchor in a flag or a JSON request
- **THEN** the editor rejects the input without writing a target or publishing a plan

### Requirement: Choose one source of edit text
In flag mode, `preview`, `write` and `plan` SHALL require exactly one source for an edit body: `--text TEXT`, `--text-file PATH` (`-` for stdin) or `--empty-text`. `--text` and `--text-file` SHALL reject empty input and preserve whitespace. `--empty-text` SHALL supply `""`. Operations without a body SHALL reject all three. JSON requests SHALL reject missing or null required text. Both forms SHALL apply the same operation rules to the supplied string.

#### Scenario: Reject a bad argument before reading inputs
- **WHEN** a caller passes `--text ""` (including an empty variable), omits or repeats a source for a required body, combines `--empty-text` with `--text-file -` or supplies a body for deletion
- **THEN** the command reports a usage error on stderr with empty stdout, without reading inputs or writing files
- **AND** the diagnostic distinguishes an explicit empty argument from `--text` without an argument

#### Scenario: Text starts with a hyphen
- **WHEN** a caller supplies `--text '- [x] item'` or `--text --no-diff`
- **THEN** the command reports a usage error before I/O and explains how to attach the value with `--text=`
- **AND** `--text='- [x] item'` and `--text=--no-diff` supply the literal text, as does `--text -` for a single dash

#### Scenario: A replacement file is empty or a pipe is exhausted
- **WHEN** `--text-file` reads zero bytes from a file or stdin, even if an earlier preview read a valid replacement for the same target
- **THEN** the command reports an input failure before binding the edit, without changing targets or publishing a plan or inverse
- **AND** it identifies the file or stdin and advises checking the producer first. Recommend `--empty-text` only when the operation and target are known to allow it.

#### Scenario: Whitespace is data
- **WHEN** a caller inserts a line with `--text ' '` or supplies a single LF through `--text-file -`
- **THEN** the first inserts one line containing a space and the second inserts two blank lines

#### Scenario: Explicit empty text has the same effect in flags and JSON
- **WHEN** a caller supplies `--empty-text` or the corresponding JSON field (`"text":""` or `"replacement":""` for `scoped_regex`)
- **THEN** line insertion or replacement supplies one blank line, code replacement removes the selected bytes and scoped substitution removes the matched bytes
- **AND** direct insertion at a code node or file boundary fails in either form

### Requirement: Preserve the composed logical lines
Reading the result of the line edits alone SHALL yield the original lines with the requested replacements, deletions and insertions at original line boundaries. Line replacement and insertion SHALL split text on CRLF, CR or LF, retaining every empty part. Unlike a file terminator, a trailing payload break adds a blank line. Thus `""` supplies one blank line, `"\n"` two, and deletion none. The planner SHALL preserve unrelated bytes and attribute every boundary adjustment to a contributing edit.

#### Scenario: Empty replacement and deletion differ
- **WHEN** the file contains only `a` without a terminator
- **THEN** replacing it with `""` yields `"\n"`, replacing it with `"x\n"` yields `"x\n\n"`, and deleting it yields zero bytes

#### Scenario: Two separate line endings would read as one
- **WHEN** the original is `"a\rb\nz\nc"` and the edits delete line 2 and replace line 3 with `""`
- **THEN** either order yields `"a\r\r\nc"` with the extra CR contributed by the replacement
- **AND** replacing line 3 with `"x"` instead yields `"a\rx\nc"`

### Requirement: Choose the final line break from the line edits alone
The planner SHALL choose separators from the original and the logical line edits alone. If any lines remain, line edits SHALL preserve the file's final newline convention unless a blank final line needs a terminator. When deleting a suffix of an unterminated file, the first deletion in file order within that suffix SHALL consume the preceding break if the last surviving line is nonempty and retain it if that line is empty.

#### Scenario: A surviving blank line becomes the last line
- **WHEN** the original is `"a\nb\nc"` and the edits replace line 2 with `""` and delete line 3
- **THEN** either order yields `"a\n\n"`, whereas deleting line 3 alone yields `"a\nb"`

### Requirement: Validate capture references before substitution
Flags and JSON SHALL interpret scoped replacements with Rust regex capture syntax. Every referenced group name or index SHALL exist in the pattern. A defined group that does not participate in a match SHALL expand to empty. `$$` SHALL supply a literal dollar. Invalid patterns, undefined references and zero matches SHALL reject the entire request batch without publishing artifacts or changing targets.

#### Scenario: A suffix resembles part of a capture name
- **WHEN** the pattern is `(abc)` and the replacement is `$1_new` or `$2`
- **THEN** the request fails instead of silently erasing `abc`
- **AND** `${1}_new` produces `abc_new` while `$$1` produces literal `$1`

#### Scenario: A declared group can be absent
- **WHEN** `(a)|(b)` matches `a` and the replacement is `$2`
- **THEN** the replacement is empty because group 2 exists but did not participate in this match

### Requirement: Select raw syntax without resolving declarations
`preview`, `write` and `plan` SHALL use [read’s lookup rules](../source-references/spec.md#requirement-scope-a-list-to-the-requested-structure). Address code by `--kind K --name GLOB` (`target.selector`) or [reference](../source-references/spec.md#requirement-pass-a-reference-without-a-separate-input-stream). Reject `--symbol` and JSON `symbol`, including in move gaps. Rejection, missing and ambiguous matches SHALL leave targets unchanged and publish no plan.

#### Scenario: A selector matches the second name on a node
- **WHEN** `--kind import_from_statement --name save --delete` matches only `from legacy import load, save`
- **THEN** the deletion covers the entire statement, not just `save`
- **AND** a move gap before the same selector is before the statement

#### Scenario: A displayed name contains glob syntax
- **WHEN** a JavaScript class contains `[Symbol.iterator]()` and `t()` and the caller uses `method_definition` with the pattern `[Symbol.iterator]`
- **THEN** both `--name` and JSON `selector.name` match `t`
- **AND** the observed reference for `[Symbol.iterator]` selects that method without interpreting its name

#### Scenario: A retired selector at one end of a move
- **WHEN** only the destination uses `gap.after.symbol`
- **THEN** the entire request fails, including the cut

### Requirement: Explain conflicting edits in request order
Report each conflicting edit once, in input and original edit order. For insertions sharing a gap, suggest combining them in the intended order. For overlapping or touching claims, suggest combining the changes or choosing separate ranges. For a setting and its descendants, ask for one final state. These diagnostics SHALL NOT change which edits compose, including distinct mapping keys at a shared boundary.

#### Scenario: A move touches its own cut
- **WHEN** the original and destination name the same source through different spellings and the destination touches the cut
- **THEN** identify the move once and suggest a non-touching destination

### Requirement: Keep the exact syntax boundary

The selected span SHALL NOT expand to a declaration, indentation, decorators, modifiers, attributes, documentation or other neighboring bytes. An outer node includes what is inside its own span. Scoped regex matches include comments and strings inside the span. Replacement is literal, including an identical copy or an explicitly empty replacement.

#### Scenario: Keep a same-line neighbor
- **WHEN** `reset` alone is selected in `class Remote { fetch() {} reset() {} }`
- **THEN** deleting it leaves `class Remote { fetch() {}  }`

#### Scenario: Keep the prefix outside a function
- **WHEN** a TSX function starts just after `export ` and a caller copies the selected bytes back
- **THEN** the file is unchanged, and clearing that same span by reference leaves `export ` in place

#### Scenario: Move a decorated Python method
- **WHEN** the outer node starts at `@cache` after four spaces
- **THEN** a node move leaves those spaces behind and a move of the complete lines takes them along
- **AND** zero parser findings do not establish correct placement

### Requirement: Keep code edits literal in mixed batches
Code node replacements, deletions and insertions SHALL affect only the selected span or boundary. Direct code insertion SHALL require nonempty text. A scoped substitution SHALL replace each match in the original node with its expanded replacement. These edits SHALL NOT change which line breaks a line edit claims, even when they empty or fill a line. A code edit that targets a break consumed by a line deletion SHALL conflict with that deletion.

#### Scenario: Clearing a line and removing its text
- **WHEN** the original Python file is `"def f(): pass\nf()"` and the batch deletes line 2
- **THEN** replacing line 1 with `""` in that batch leaves one blank line (`"\n"`)
- **AND** deleting the node `f` instead, or replacing `.+` in `f` with `""`, leaves an empty file in either request order

#### Scenario: Filling a blank line with a zero-width match
- **WHEN** the original is `"def f():\r\n\r\n    return 1"` and the batch deletes line 3
- **THEN** replacing line 2 with `"    pass"` yields `"def f():\r\n    pass"`
- **AND** inserting the same text at a zero-width match at the start of line 2 instead yields `"def f():\r\n    pass\r\n"`

### Requirement: Distinguish line insertions from literal file boundaries
Direct line insertion SHALL select one original line by number or anchor. Use the preceding ending for either spelling of an interior gap, the first ending at the start and the nearest preceding ending at unterminated EOF. Default to LF. Direct file-boundary insertion SHALL use nonempty text literally.

#### Scenario: Add a blank line by either address
- **WHEN** a caller inserts `""` after line 1 or before line 2 of `"a\r\nb"`
- **THEN** either edit alone yields `"a\r\n\r\nb"` and submitting both conflicts at the same gap
- **AND** `"\n"` at that gap adds two blank lines instead

#### Scenario: Missing text in an otherwise valid batch
- **WHEN** one entry requests a line insertion but omits `text` or supplies `null`
- **THEN** the batch fails without saving a plan or changing any target

#### Scenario: Reuse the text of a blank line
- **WHEN** a caller copies the empty content of a line into an insertion request
- **THEN** inserting it by number or anchor produces the same destination lines as moving that blank line from a different file

#### Scenario: Insert at the end of an unterminated file
- **WHEN** the original is `"a\r\nb"` and the payload is `"last"`
- **THEN** inserting after line 2 gives `"a\r\nb\r\nlast"`, while a literal insertion at file end gives `"a\r\nblast"`
- **AND** these two edits conflict if submitted together
- **AND** inserting `""` after line 2 instead gives `"a\r\nb\r\n\r\n"`, while a literal insertion of `""` at file end fails

#### Scenario: Empty file
- **WHEN** the original has zero bytes
- **THEN** either file boundary permits a literal insertion, both name the same gap, and no line can be selected
- **AND** a literal `"\n"` at either boundary creates one blank line

### Requirement: Interpret structural operations on the selected subject
A structural address SHALL resolve to one occurrence, or a supported site for explicit creation. Replace-or-create SHALL require a configuration path and become replacement on a match. Support, claims and effects SHALL depend on the resulting subject and operation, not the address. Configuration references, paths and selectors SHALL target only members, elements or roots. Ambiguity, missing evidence or unsupported operations SHALL reject the batch without a raw fallback.

#### Scenario: Different addresses for one member
- **WHEN** a reference, a path and a unique member selector by key all select the same mapping entry
- **THEN** deleting through any of them removes the entry with its separator, and using two together conflicts

#### Scenario: No switch to raw configuration syntax
- **WHEN** a caller targets the array in `{"plugins":["a"]}` as a raw `array` node or asks to move the `plugins` member as a syntax fragment
- **THEN** planning fails rather than exposing a second interpretation of that entry
- **AND** the caller can still request a raw line or file-boundary edit explicitly

#### Scenario: Distinct addresses
- **WHEN** the same object contains a literal key `a.b` and a nested `b` under `a`
- **THEN** the one-key and two-key paths select different entries, just as a numeric string key differs from a sequence index

#### Scenario: An ambiguous ancestor blocks creation
- **WHEN** a caller targets `a.y` in `{"a":{"x":1},"a":{"y":2}}` with creation enabled
- **THEN** lookup fails at `a` even though only one branch contains `y`
- **AND** an observed reference that uniquely identifies the `y` member on the matching base permits replacement there

#### Scenario: A sequence is not necessarily an entry
- **WHEN** the provider selects a document root as a configuration sequence
- **THEN** it can accept an append but has no parent entry to replace or delete
- **AND** selecting the sequence as a member of an enclosing mapping instead supplies both an append site and a deletable entry

#### Scenario: Missing child
- **WHEN** a request creates a missing child and another tries to replace that child in the same batch
- **THEN** the replacement fails against the original in either order

#### Scenario: Selection requires an unavailable provider
- **WHEN** the planner cannot resolve a requested syntax node because its provider is unavailable
- **THEN** it rejects the batch without a plan or target writes; an unavailable result diagnostic cannot substitute for selection

### Requirement: Use the same configuration queries and operations in flags and requests
`preview`, `write` and `plan` SHALL follow `read --config-path`. JSON `config_path` SHALL accept only `path`, an array of literal string keys and nonnegative integer indices, also valid under `current`. `--replace`, `--delete`, `--append` and `--replace-or-create` SHALL map to `replace`, `delete`, `append` and `replace_or_create`. Supply one encoded value via `--text`, `--text-file` or JSON `text` when required.

#### Scenario: A typed path in a request
- **WHEN** the target is `{"config_path":{"path":["services",0,"sidecar.port"]}}`
- **THEN** it selects the same entry as `--config-path 'services[0]["sidecar.port"]'`
- **AND** a string instead of an array or an extra field such as `document_index` is rejected

### Requirement: Create only a missing suffix of keys
Creation SHALL add only a missing suffix of keys under a supported mapping. In JSON with only an optional BOM and JSON whitespace, it SHALL instead create the first mapping at EOF for a nonempty path of keys, preserving existing bytes. Parse failure SHALL NOT authorize creation. TOML creation SHALL NOT traverse an array index.

#### Scenario: Create the first JSON member
- **WHEN** the caller uses `--replace-or-create` with path `service.port` and value `80` on a blank JSON file
- **THEN** a mapping with `service.port` set to `80` follows the original whitespace

#### Scenario: A blocked path is not a missing key
- **WHEN** descent reaches a scalar, an absent sequence element or a missing suffix containing an index
- **THEN** creation fails without replacing the scalar or inventing sequence elements

#### Scenario: An existing TOML array element
- **WHEN** `items[0]` has `name` but no `port`
- **THEN** `replace_or_create` can replace `items[0].name` but cannot create `items[0].port`

### Requirement: Keep the input order of competing new keys
Determine the order of new siblings or sections by `--request` argument order, then `files` and `edits` array order. Splitting an edit sequence across inputs or file entries for one resolved path SHALL NOT change the proposed bytes. Append new JSON members to each object in order of first use, including use by a descendant. Keep each creation’s origin and composed order through saved plans and inversion.

#### Scenario: Shared JSON parents
- **WHEN** a batch creates `a.x`, `b.z` and `a.y` in an empty object, including a new root in a blank JSON file
- **THEN** each object appends members in the order first needed: `a` with `x`, `y`, then `b` with `z`
- **AND** the three insertions retain the first, third and second input origins respectively

### Requirement: Order TOML assignments and new sections at EOF
At EOF the planner SHALL finish direct assignments in the current section before appending new headers. Emit one header per new section in order of its first direct assignment, with assignments in input order. Do not emit a header solely for a descendant. Determine separators from the preceding text after configuration edits, including earlier insertions. Preserve comments and whitespace when no declaration survives.

#### Scenario: Interleaved sections
- **WHEN** an empty TOML file receives `a.sub.x`, `b.z`, `a.y` and `a.sub.q`
- **THEN** `[a.sub]` contains `x` and `q`, followed by `[b]` with `z`, then `[a]` with `y`
- **AND** omitting `a.y` also omits the `[a]` header

#### Scenario: Finish the last section before adding another
- **WHEN** the last assignment `port = 80` in `[server]` is replaced with `port = 81` and the caller creates `log.level` and `server.timeout`
- **THEN** `timeout` follows `port` and precedes `[log]`, regardless of request order or a final line ending

#### Scenario: Original header eligibility
- **WHEN** a request deletes the dotted assignment `a.x = 1` and creates `a.y`
- **THEN** the provider rejects the batch because the original prevents declaring `[a]`
- **AND** creating `a.sub.y` instead can declare `[a.sub]`

### Requirement: Insert TOML keys at fixed positions without rewriting existing text
Creating a TOML key SHALL leave existing text in place except for other requested edits. Insert a direct assignment after the line containing the end of the last original assignment in its section, or after the header line of an empty section. With no root assignments, insert a root key before the first table or array-of-tables header line, after any BOM, or at EOF if there are no headers. The planner SHALL NOT infer key groups or comment ownership.

#### Scenario: An alphabetically earlier key
- **WHEN** `# Settings`, `beta = 1`, `delta = 2` and `gamma = 3` occupy successive lines and the caller creates `alpha`
- **THEN** all four lines remain in place and `alpha` follows `gamma`

#### Scenario: A root key before the first table
- **WHEN** a file starts with a BOM, a comment and `[server]` on the next line, with no root assignments
- **THEN** a new root assignment goes between the comment and the table header

#### Scenario: An absent table
- **WHEN** the caller creates `server.tls.enabled` after `[server]` and `[client]` have been declared
- **THEN** the new `[server.tls]` section follows `[client]` at the end of the file

### Requirement: Address the document root explicitly
A configuration path with zero segments (`[]`) SHALL select the document root under either `current` or an observed base. A missing or blank path SHALL NOT select the root. Creation SHALL require a nonempty missing suffix.

#### Scenario: Append to a root sequence without a prior read
- **WHEN** a caller appends `"b"` to path `[]` under `current` in the JSON document `["a"]`
- **THEN** the root sequence contains `"a"` followed by `"b"`, just as with an observed reference to that root
- **AND** `[]` cannot replace, delete or create the root, and `[""]` addresses a key rather than the root

#### Scenario: A configuration request cannot become a syntax edit
- **WHEN** a batch combines a valid JSON edit with a configuration path on a YAML file
- **THEN** the batch fails without publishing a plan or writing either file
- **AND** the same restriction applies to `[]` and to `replace_or_create`, even on an empty YAML file

### Requirement: Distinguish paths from exact occurrences
Every step of a configuration path SHALL resolve uniquely up to any missing suffix. An exact reference that identifies one occurrence on the matching base SHALL NOT require a unique path. The provider SHALL distinguish occurrences even when their keys and values coincide. The usual operation, format and conflict checks still apply.

#### Scenario: Duplicate keys and equal values
- **WHEN** a provider exposes both members of `{"a":1,"a":1}`
- **THEN** the path `a` is ambiguous, but replacing the second member through its reference with `2` produces `{"a":1,"a":2}`
- **AND** disjoint replacements of the two members can compose, while two replacements of the same occurrence conflict

### Requirement: Use the type of the encoded value
The encoded value determines the new type, even for a replacement. The provider SHALL NOT infer a type from the original or add quotes. For a value parse failure where a string is allowed, explain how to quote a string if that was the intent. Do not suggest a string for an invalid target, an invalid original, a table-only append or an invalid combined result.

#### Scenario: Distinguish a numeric string from a number
- **WHEN** the original TOML assignment is `edition = "2024"`
- **THEN** supplying `2021` changes the type to integer, while supplying `"2021"` keeps a string
- **AND** the same rule applies to flag text, text files, stdin and the decoded JSON request field `op.text`

### Requirement: Confine format-aware writes to the requested changes
Each member or element replacement, new leaf or append SHALL supply one value. Deletion SHALL remove the entry and necessary separators. The provider SHALL check each payload in context and the combined format edits on the original. It SHALL preserve the parent, order and multiplicity of surviving occurrences and all content outside requested changes. If it cannot establish this, the batch SHALL fail. Independent raw edits are outside this check and can change the final path or role.

#### Scenario: Set an empty string
- **WHEN** a caller replaces a setting with the two characters `""` in JSON or TOML
- **THEN** the value is an empty string, whereas `--empty-text` or JSON `"text":""` supplies no encoded value and fails

#### Scenario: A TOML comment ends with spaces or tabs
- **WHEN** a replacement or array append ends in a TOML comment and only spaces or tabs follow it before the line ending or end of file
- **THEN** the edit preserves the trailing spaces and tabs whether they came from the request or the file

#### Scenario: A TOML comment would hide other text
- **WHEN** a new trailing comment would cover other text on the same line, even a trailing comma or an existing comment
- **THEN** the batch fails without writing

#### Scenario: A TOML document mixes line endings
- **WHEN** a caller edits a setting or adds a key to an implicit table in a file with bare CR, LF and CRLF line endings
- **THEN** the provider recognizes the same lines as lookup and keeps the original bytes outside the edits

#### Scenario: A TOML edit brings separate line breaks together
- **WHEN** a caller deletes `b` by path in `"a = 1\rb = 2\n\n[c]\n"`
- **THEN** the untouched CR and LF form one line ending: `"a = 1\r\n[c]\n"`
- **AND** deleting line 3 in the same batch yields `"a = 1\r[c]\n"` in either order. Replacing that line with `d = 3` instead yields `"a = 1\rd = 3\n[c]\n"`.

#### Scenario: An extra entry hidden by a repeated key
- **WHEN** a caller replaces the first value in `{"a":1,"a":2}` with `10, "a":99`
- **THEN** the provider rejects the extra member even though a last-key-wins lookup would still return `2`

#### Scenario: Member containing an array
- **WHEN** `plugins` selects the member in `{"plugins":["a"],"debug":false}`
- **THEN** appending `"b"` adds one element, replacing with `[]` keeps the key, and deleting removes the entire member while retaining `debug`
- **AND** a replacement of `[], "extra": 1` fails even though inserting those bytes could produce valid JSON

#### Scenario: An explicit raw edit of another setting
- **WHEN** a TOML member edit replaces `a.x` with `10` and a disjoint line edit changes `b.y` to `99`
- **THEN** the batch includes both writes; preserving siblings while rendering `a.x` does not prohibit the explicit change to `b.y`
- **AND** the member edit alone cannot introduce that second assignment

#### Scenario: Inserting a table must not reassign a child
- **WHEN** `[[items]]` with `name = "a"` is followed by `[other]` and then `[items.meta]`, and a caller appends a table named `b`
- **THEN** a successful append leaves `meta` on the original element
- **AND** the provider rejects a rendering that attaches `meta` to `b` even if every original byte survives
- **AND** if the caller supplies `{ name = "b" } # note`, the provider rejects the append rather than dropping the comment

### Requirement: Assign separators once per container
The planner SHALL consider sibling deletions and key creations together and assign each removed separator to one deletion. Deleting distinct siblings SHALL NOT conflict solely because the deletions would use the same comma in isolation. Independent raw edits SHALL NOT change that assignment and SHALL conflict if they overwrite a claimed separator.

#### Scenario: Replace a deleted suffix with new members
- **WHEN** a batch deletes `b` from `{"a":1,"b":2}` and adds `c` and `d` in that order
- **THEN** the result has `a`, `c`, `d` with exactly one comma between consecutive members
- **AND** deleting `a` as well leaves only `c`, `d`, with no leading comma

#### Scenario: Delete a prefix, a suffix or every element
- **WHEN** the original JSON array is `[1,2,3]`
- **THEN** deleting indices 0 and 1 leaves `[3]`, deleting 1 and 2 leaves `[1]`, and deleting all three leaves `[]` in any request order
- **AND** requesting deletion of the same index twice still conflicts

#### Scenario: A trailing comma and a comment
- **WHEN** both elements of the TOML array in `items = [1,\n  # keep\n  2,]` are deleted
- **THEN** the array is empty, neither comma remains and the standalone comment survives

#### Scenario: A line edit overlaps a separator
- **WHEN** a batch deletes indices 1 and 2 from `[1,\n2,\n3]` and replaces the first line with `[9,`
- **THEN** in any order the line edit conflicts with the deletion of `2` because both claim the comma after `1`

### Requirement: Preserve explicit TOML containers on child deletion
After combining format edits, the provider SHALL retain a TOML container with its own surviving declaration, even when empty. An implicit ancestor SHALL disappear exactly when the edits remove its last defining declaration and leave none in its place. This rule applies recursively, including to arrays of tables. The provider SHALL NOT synthesize an empty container for such an ancestor.

#### Scenario: Two deletions remove the last declarations together
- **WHEN** `a.b.x = 1` and `a.b.y = 2` are the only TOML assignments and a batch deletes both leaves
- **THEN** neither `a.b` nor `a` remains, in either request order, and any standalone comment between the assignments survives
- **AND** deleting just one leaf retains both parents and the other leaf

#### Scenario: A new declaration keeps an implicit parent alive
- **WHEN** the caller deletes `[a.b]` and its contents, then creates `a.y` in the same batch, with `[other]` between the removed section and EOF
- **THEN** either request order leaves `[other]` followed by a new `[a]` section containing `y`

#### Scenario: A header still declares an empty table
- **WHEN** a caller deletes the only assignment under `[a]`
- **THEN** the header remains and `a` is an empty table

#### Scenario: The last field and the last element are different targets
- **WHEN** a document contains one `[[items]]` header with just `name = "a"`
- **THEN** deleting `items[0].name` leaves the header and one empty table in `items`
- **AND** deleting `items[0]` instead removes `items`, whereas deleting the only element of `items = [1]` retains the empty array

### Requirement: Compose by write extent, not rendering context
Each edit SHALL claim only the spans and gaps it needs on the original. Neither a reference’s spans nor a rendering region alone constitutes a claim. Distinct mapping-key creations SHALL compose at one gap and at either edge of a different key’s replacement or deletion. Place insertions after any write ending there and before any write starting there. Format writes alone SHALL reproduce the checked rendering and preserve unclaimed bytes.

#### Scenario: Other edits between the parts of a deletion
- **WHEN** `a.x = 1`, `other = 3` and `a.y = 2` are separate TOML lines and a batch deletes `a` and sets `other` to `4`
- **THEN** either request order removes both declarations of `a` and keeps `other = 4`
- **AND** replacing `a.y` instead of `other` conflicts with the deletion and leaves all three lines untouched

#### Scenario: Two writes inside one rendered object
- **WHEN** a JSON object has `"a": 1,` and `"b": 2` on separate lines and the batch replaces member `a` with `10` and the line containing `b` with `"b": 20`
- **THEN** either order keeps both changes even if the provider renders the whole object to check the member edit
- **AND** a line replacement covering both members instead conflicts with the member edit

### Requirement: Share missing mapping parents without reading pending writes
A creation SHALL claim a missing key path under one original parent and a physical gap. Create each shared missing ancestor once. A duplicate leaf, a key needed as both a leaf and a parent, or replacing or deleting an ancestor SHALL reject the batch. Determine creation eligibility on the original even when the batch deletes a blocking declaration.

#### Scenario: Insert a JSON member
- **WHEN** the caller creates a missing key in a JSON object
- **THEN** the insertion follows the last member or, in an empty object, the opening brace

#### Scenario: Create the same key in distinct objects
- **WHEN** a batch creates `[0].aliases` and `[1].aliases` in `[{"n":1},{"n":2}]`
- **THEN** either order adds both members, just as both replacements succeed when the keys already exist

#### Scenario: A creation and a sibling edit
- **WHEN** a batch adds `c` to a JSON object whose members `a` and `b` occupy successive lines in that order
- **THEN** a replacement of `a` by path or by line can coexist with the insertion
- **AND** replacing the value of `b` by path also succeeds, including an identical replacement, but replacing its entire line conflicts with the insertion

#### Scenario: Distinct sites under one parent
- **WHEN** `[a]` precedes `[b]` and a batch creates `a.x` and `a.sub.y`
- **THEN** the direct assignment in `[a]` and the new `[a.sub]` section at EOF can coexist
- **AND** creating `a.sub` and `a.sub.y` instead conflicts because `sub` cannot be both a supplied value and a new parent

### Requirement: Attribute a conflict to its contributors
An attributable conflict SHALL identify the responsible edits once each in input order. For an external write conflicting with configuration contributions, report that write and all contributions it touches under these rules.

#### Scenario: One line touches several configuration writes
- **WHEN** a line replacement covers a JSON value replacement and the gap where two keys would be added
- **THEN** the conflict identifies those four edits, excluding a change to a different line

### Requirement: Preserve write claims before computing differences
During request composition the planner SHALL reject conflicting writes even when one would leave the original value unchanged. Nonempty writes conflict on overlap. Two insertions at one gap or an insertion at either edge of a rewrite conflict unless the mapping-key rule above permits them. That exception SHALL NOT extend to append, line edits, raw insertions, moves or insertion inside a nonempty span. Incompatible writes to a logical setting always conflict.

#### Scenario: Explicit existing value
- **WHEN** the original is `x=1, y=2` and two requests set `x=3` and `y=4`
- **THEN** they compose, but adding `y=2` as an explicit assignment to the first request conflicts with the second

#### Scenario: Two spellings of one gap
- **WHEN** two edits insert after line 8 and before line 9 at the same boundary
- **THEN** they conflict, as does an insertion at either edge of a deleted range
- **AND** adjacent nonempty replacements with no shared bytes do not conflict on adjacency alone

#### Scenario: Same function, different matches
- **WHEN** two scoped substitutions match separate nonempty spans in the same function
- **THEN** they can compose, whereas replacing the whole function conflicts with either substitution

### Requirement: Distinguish a line replacement from an insertion
A line replacement or deletion SHALL claim every selected line, even an empty one. Two such edits SHALL conflict if they share a line. A replacement SHALL block insertions, including zero-width matches, from the first line's start through the end of the last line's terminator (or EOF), inclusive. A nonempty byte write SHALL conflict if it overlaps the selected content, including internal line breaks, or crosses a selected empty line's position, but not on adjacency alone.

#### Scenario: Only the last separator lies outside the replacement
- **WHEN** one range replacement covers two consecutive empty lines, each ending in CRLF
- **THEN** a substitution of just the first CRLF conflicts with the replacement, but a substitution of just the second can compose with it
- **AND** a zero-width match at the start of the range, between the final CR and LF or just after that LF conflicts with the replacement

#### Scenario: Two matches meet at an empty line
- **WHEN** a batch replaces line 2 of `"def f():\r\n\r\n    return 1"` with `"    pass"` and a scoped substitution in `f` replaces each CRLF with LF
- **THEN** either request order yields `"def f():\n    pass\n    return 1"`
- **AND** replacing both CRLFs with two LFs in a single match instead rejects the batch, even if the line replacement leaves line 2 empty

#### Scenario: A suffix deletion can consume the retained separator
- **WHEN** a batch replaces line 2 of `"def f():\r\n\r\n    return 1"` with `"    pass"`, deletes line 3 and changes each CRLF in `f` to LF in separate matches
- **THEN** the deletion consumes the second CRLF, so the planner reports the deletion and the substitution as the conflicting pair
- **AND** replacing line 2 with `""` instead leaves the second CRLF for the substitution and yields `"def f():\n\n"`

### Requirement: Bind both legs of a text move
A text move SHALL name an original line range or code node and a gap in an existing UTF-8 file. `destination` SHALL index the same request's `files` from zero. Before grouping, each address SHALL satisfy its own entry's base. The batch SHALL check both writes together, including against each other, and keep one origin with distinct source and destination roles. An incoming insertion SHALL prevent check-only treatment.

#### Scenario: One file, one command or one request
- **WHEN** the caller moves lines 8–15 after line 30 with `--lines 8-15 --move-after 30` and an observed base
- **THEN** the flags and the equivalent request use the original line 30 even though the cut precedes it
- **AND** using `--move-after 15` instead fails and identifies the move because the gap touches its own removal

#### Scenario: An alias cannot lend its base
- **WHEN** the gap uses a bare line number in a `current` entry and a second entry supplies a matching token for the same path
- **THEN** planning rejects the move in either order, without publishing a plan or changing any target

#### Scenario: Another edit occupies the destination
- **WHEN** another edit claims the insertion gap of a cross-file fragment move
- **THEN** the conflict rejects the entire move, including its source deletion

#### Scenario: Destination has no local edits
- **WHEN** a node moves from `a.py` to the end of `b.py` and the destination entry has `edits: []`
- **THEN** the plan includes both the removal and the insertion, each guarded by its own file version
- **AND** neither leg executes if the supplied destination checksum mismatches at binding or the full destination version differs from the plan at preflight

#### Scenario: Combine two requests with local references
- **WHEN** two requests each refer to file entry 1 in their own `files` array
- **THEN** combining the requests preserves both destinations regardless of input order
- **AND** a missing entry in one request cannot be supplied by the other

### Requirement: Move complete logical lines
A line move SHALL delete the selected rows and insert their contents in order at a line gap or file edge, using the ordinary line rules on each original. It SHALL preserve indentation and empty rows, without treating the last selected terminator as an extra row. An empty destination has one gap, LF between rows and no final break unless the last row is empty. Node destinations and literal affixes SHALL be rejected for line moves.

#### Scenario: Move a single blank line
- **WHEN** line 2 of `"a\n\nz"` moves after line 3
- **THEN** the file becomes `"a\nz\n\n"`, with one visible blank last line
- **AND** moving that line to an empty file instead leaves `"a\nz"` and inserts `"\n"`

#### Scenario: Change line endings without moving a separator
- **WHEN** lines 2–3 of `"a\n  b\nc"` move to the end of `"x\r\n"`
- **THEN** the files become `"a"` and `"x\r\n  b\r\nc\r\n"`
- **AND** another edit of the break after `a` conflicts with the removal, even though line 1 was not selected

### Requirement: Move the selected code to an original gap
A code move SHALL remove exactly one nonempty syntax span. At a code boundary, single-line gap or file edge it SHALL insert the literal prefix, original bytes and suffix, in order, claiming only that gap at the destination. It SHALL NOT infer indentation, separators or surrounding declarations. A zero-width source SHALL fail even with affixes.

#### Scenario: A line locates a gap without changing the payload
- **WHEN** the source is `"def f(): pass\n"` and the destination is `"x"` with no final break
- **THEN** moving node `f` after line 1 without affixes leaves `"\n"` and produces `"xdef f(): pass"`
- **AND** moving source line 1 instead leaves zero bytes and produces `"x\ndef f(): pass"`

#### Scenario: The destination node only locates the gap
- **WHEN** one request moves `f` from `a.py` before `g` in `b.py` with suffix `"\n"` and another replaces `1` with `2` inside `def g(): return 1`
- **THEN** either request order inserts `f` at the original start of `g` and leaves `def g(): return 2` after it
- **AND** replacing all of `g` instead conflicts because the insertion touches the replacement

#### Scenario: The end of a function and the end of its file
- **WHEN** `a.py` contains `"def f(): pass\n"` and `b.py` contains `"def g(): pass\r\n"`, and the caller moves `f` to the end of `b.py` with suffix `"\n"`
- **THEN** `a.py` contains `"\n"` and `b.py` contains `"def g(): pass\r\ndef f(): pass\n"`
- **AND** choosing the end of the node `g` instead puts the same payload before the CRLF, yielding `"def g(): passdef f(): pass\n\r\n"`

#### Scenario: A move can leave identical bytes
- **WHEN** a Python file contains exactly `f()()` and the caller moves the first argument list `[1,3)` to EOF without affixes
- **THEN** the bytes stay the same, but the move still claims the removal and the insertion at offset 5
- **AND** another insertion at offset 5 conflicts with the move
- **AND** moving the first argument list just before the second instead fails because offset 3 touches the deletion
