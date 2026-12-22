# Spec Delta

## Purpose

Let callers submit independent edits together and find out whether they can all hold on the same inputs before any target changes.

## ADDED Requirements

### Requirement: Limit batches to existing files
A batch SHALL target existing files only. It SHALL check them or edit their contents without changing their paths. An unsupported operation SHALL invalidate the whole batch.

#### Scenario: A file rename alongside a valid text edit
- **WHEN** a batch asks to rename a file and edit a line in another file
- **THEN** `plan` rejects it without publishing a plan and `patch` rejects it without changing either file

### Requirement: Compose requests on shared originals
`plan` and `patch` SHALL accept the same versioned requests. They SHALL check each entry under its own binding and resolve all targets on one original per resolved file. Grouping inputs SHALL preserve their order, occurrences, local references and original positions. Operations SHALL NOT consume one another's output. A selector identifies a source location, not a required name or role in the result. Reordering independent edits SHALL preserve the proposed bytes at each path.

#### Scenario: Rename a container and edit a member
- **WHEN** one edit changes just the class name `A` to `B` and another edits the original `A.f` body
- **THEN** either input order edits the original method and renames the class to `B`
- **AND** a query for `B.f` cannot use the pending rename to find a target

#### Scenario: One stale contributor
- **WHEN** two requests for the same file supply incompatible versions, even if one only checks the file
- **THEN** the batch fails without publishing a plan or changing targets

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
Direct line insertion SHALL select one original line by number or anchor. In `plan` and `patch`, flags and JSON SHALL accept explicit empty text for line insertion and replacement but reject missing or null text. Use the preceding ending for either spelling of an interior gap, the first ending at the start and the nearest preceding ending at unterminated EOF. Default to LF. Direct file-boundary insertion SHALL use nonempty text literally.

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
- **WHEN** the planner cannot resolve a requested symbol because its provider is unavailable
- **THEN** it rejects the batch without a plan or target writes; an unavailable result diagnostic cannot substitute for selection

### Requirement: Use the same configuration queries and operations in flags and requests
`plan` and `patch` SHALL use the path lookup rules of `read --mode node`. JSON `config_path` SHALL carry a `path` array of literal string keys and nonnegative integer indices, valid under `current`, plus optional YAML `document_index`. `--replace`, `--delete`, `--append` and `--replace-or-create` SHALL map to `replace`, `delete`, `append` and `replace_or_create`. For operations taking a value, supply it in the target format via a CLI argument, its `-file` option or JSON `text`.

#### Scenario: A typed path in a request
- **WHEN** the target is `{"config_path":{"path":["services",0,"sidecar.port"]}}`
- **THEN** it selects the same entry as `--config-path 'services[0]["sidecar.port"]'`
- **AND** a JSON path expression supplied as a string instead of an array is rejected

### Requirement: Choose the creation scope before lookup
In a multi-document YAML stream, `replace_or_create` SHALL require a document index even for a unique hit. Creation SHALL add only a missing suffix of keys under a supported mapping. In JSON with only an optional BOM and JSON whitespace, or YAML with no documents, it SHALL instead create the first mapping at EOF for a nonempty path of keys, preserving existing bytes. Parse failure SHALL NOT authorize creation.

#### Scenario: An unintended overwrite
- **WHEN** only document 0 contains `replicas` and document 1 is an empty mapping
- **THEN** an unscoped `--replace` can update document 0 but an unscoped `--replace-or-create` fails
- **AND** `--replace-or-create` with `--document-index 1` creates the key there without changing document 0

#### Scenario: A blocked path is not a missing key
- **WHEN** descent reaches a scalar, an absent sequence element or a missing suffix containing an index
- **THEN** creation fails without replacing the scalar or inventing sequence elements

### Requirement: Add keys to YAML block and flow mappings
`replace_or_create` SHALL support missing key suffixes in block and flow mappings, including empty mappings and mappings inside sequences. Creation SHALL preserve the surrounding collection style and reject a value that cannot be written in that context. Restrictions on anchors, aliases, merge keys and tags apply to both styles.

#### Scenario: Extend a mapping inside a flow sequence
- **WHEN** the original is `[a: 1]` and the caller creates `[0].b` with value `2`
- **THEN** the result is `[{a: 1, b: 2}]`, one mapping in one sequence, not two sequence elements
- **AND** supplying a block scalar instead of `2` fails rather than converting the value

### Requirement: Address the document root explicitly
A configuration path with zero segments (`[]`) SHALL select the document root under either `current` or an observed base. The document selection SHALL be unambiguous before operation checks. A missing or blank path SHALL NOT select the root. Creation SHALL require a nonempty missing suffix.

#### Scenario: Append to a root sequence without a prior read
- **WHEN** a caller appends `"b"` to path `[]` under `current` in the JSON document `["a"]`
- **THEN** the root sequence contains `"a"` followed by `"b"`, just as with an observed reference to that root
- **AND** `[]` cannot replace, delete or create the root, and `[""]` addresses a key rather than the root

#### Scenario: Operation support cannot disambiguate documents
- **WHEN** a YAML stream contains one mapping and one sequence in separate documents
- **THEN** appending to `[]` without a document index fails as ambiguous even though only the sequence supports append
- **AND** selecting the sequence document by index addresses its root without consuming an element index

### Requirement: Distinguish paths from exact occurrences
Every step of a configuration path SHALL resolve uniquely up to any missing suffix. An exact reference that identifies one occurrence on the matching base SHALL NOT require a unique path. The provider SHALL distinguish occurrences even when their keys and values coincide. The usual operation, format and conflict checks still apply.

#### Scenario: Duplicate keys and equal values
- **WHEN** a provider exposes both members of `{"a":1,"a":1}`
- **THEN** the path `a` is ambiguous, but replacing the second member through its reference with `2` produces `{"a":1,"a":2}`
- **AND** disjoint replacements of the two members can compose, while two replacements of the same occurrence conflict

### Requirement: Confine format-aware writes to the requested changes
Each member or element replacement, new leaf or append SHALL supply one value. Deletion SHALL remove the entry and necessary separators. The provider SHALL check each payload in context and the combined format edits on the original. It SHALL preserve the parent, order and multiplicity of surviving occurrences and all content outside requested changes. If it cannot establish this, the batch SHALL fail. Independent raw edits are outside this check and can change the final path or role.

#### Scenario: Set an empty string
- **WHEN** a caller replaces a setting with the two characters `""` in JSON, YAML or TOML
- **THEN** the value is an empty string, whereas a zero-length argument supplies no value and fails

#### Scenario: Preserve the value of a YAML block scalar
- **WHEN** a caller replaces `x` with `|+\n  abc\n` in either `x: 1` or `x: 1\n\ny: 2\n`
- **THEN** the new `x` decodes to `abc` followed by exactly one newline in both files
- **AND** the blank line and `y: 2` in the second file survive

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

### Requirement: Preserve empty YAML collections
Deleting YAML children SHALL preserve their parent collection and the number and order of documents. If no children remain after combining the configuration edits, including any append, the parent SHALL be an empty mapping (`{}`) or sequence (`[]`) of the original kind. This applies to nested collections and document roots.

#### Scenario: Delete a member or its enclosing element
- **WHEN** the original is `[a: 1]`
- **THEN** deleting `[0].a` leaves `[{}]`, whereas deleting `[0]` leaves `[]`

#### Scenario: Empty a document and reuse it
- **WHEN** a batch deletes both keys from document 0 of `a: 1\nb: 2\n---\nc: 3\n`
- **THEN** either order leaves an empty mapping in document 0 and `c: 3` in document 1
- **AND** two subsequent commands with `--document-index 0` can create `a` and then `b` without changing document 1

#### Scenario: Refill a nested sequence
- **WHEN** the caller deletes `items[0]` from `items:\n- a\n`
- **THEN** `items` remains an empty sequence and a subsequent append of `b` makes it the only element

### Requirement: Assign separators once per container
The planner SHALL consider all sibling deletions together and assign each removed separator to one deletion. Deleting distinct siblings SHALL NOT conflict solely because the deletions would use the same comma in isolation. Independent raw edits SHALL NOT change that assignment and SHALL conflict if they overwrite a claimed separator.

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

#### Scenario: A header still declares an empty table
- **WHEN** a caller deletes the only assignment under `[a]`
- **THEN** the header remains and `a` is an empty table

#### Scenario: The last field and the last element are different targets
- **WHEN** a document contains one `[[items]]` header with just `name = "a"`
- **THEN** deleting `items[0].name` leaves the header and one empty table in `items`
- **AND** deleting `items[0]` instead removes `items`, whereas deleting the only element of `items = [1]` retains the empty array

### Requirement: Compose by write extent, not rendering context
Each text edit SHALL claim every span and gap it needs on the original before conflict checks. Neither a subject's span list nor the enclosing rendering region is itself a write claim. A conflict on any part SHALL reject the entire batch. An opaque creation SHALL reserve its entire rewrite. Rendering context alone SHALL NOT widen claims or exclude compatible writes. The format writes alone SHALL reproduce the checked rendering and preserve all unclaimed bytes.

#### Scenario: Other edits between the parts of a deletion
- **WHEN** `a.x = 1`, `other = 3` and `a.y = 2` are separate TOML lines and a batch deletes `a` and sets `other` to `4`
- **THEN** either request order removes both declarations of `a` and keeps `other = 4`
- **AND** replacing `a.y` instead of `other` conflicts with the deletion and leaves all three lines untouched

#### Scenario: Two writes inside one rendered object
- **WHEN** a JSON object has `"a": 1,` and `"b": 2` on separate lines and the batch replaces member `a` with `10` and the line containing `b` with `"b": 20`
- **THEN** either order keeps both changes even if the provider renders the whole object to check the member edit
- **AND** a line replacement covering both members instead conflicts with the member edit

#### Scenario: Opaque creation
- **WHEN** a missing-path creation reserves a document root and a raw edit writes inside that root
- **THEN** the batch rejects both writes even if the creation alone would copy the raw edit's original bytes unchanged

### Requirement: Preserve write claims before computing differences
During request composition the planner SHALL reject conflicting writes even when one would leave the original value unchanged. Conflicts include overlapping nonempty replacements or deletions, multiple insertions at one gap, insertion inside or at either end of a replacement or deletion, and incompatible writes to a logical config value. An attributable conflict SHALL identify the original request positions responsible in input order.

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
- **WHEN** the caller moves lines 8–15 after line 30 with `--lines 8 15 --move-after 30` and an observed base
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
- **AND** if the destination version is stale, neither leg executes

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
