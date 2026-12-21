# Design

## Context

This is a proposed replacement for the 0.9.0 editing protocol, not a description of the installed CLI. See [the proposal](proposal.md) for scope. Three observations drive the design:

- The line patch path and saved-plan path report different success fields. A caller can mistake a completed edit for failure and repeat it.
- A file hash alone let a relative plan edit a different checkout with the same bytes. A node guard alone let a plan for `A.f` edit `B.f` after a class rename.
- Setting `x` and also assigning `y` its old value produced the same saved change as setting `x` alone. A later assignment to `y` conflicts only with the first request. The rendered change cannot answer the composition question.

## Goals / Non-Goals

**Goals:** An agent can read once, address several changes in the original, review exactly what will be attempted, and determine the outcome without interpreting prose or counting hunks. A caller that wants a fresh lookup can still edit in one invocation.

**Non-Goals:** This proposal excludes automatic rebasing, sequential edits against a virtual document, combining saved plans, cross-checkout replay and user-defined postconditions. A provider can report what it found, not establish compiler validity or intended nesting. VCS tools own integration across versions. A local transaction does not provide a global snapshot, crash recovery, exactly-once delivery or protection against arbitrary concurrent filesystem changes.

## Decisions

The [LikeC4 model](../../../architecture/) shows the proposed owners and field types. Run `likec4 start architecture` from the repository root. Start with **00** for responsibilities or **07** to trace a request across owners. Use **Open details** on a model for its fields and constraints. The types describe the information each stage needs, not a second wire format.

### 1. Keep requests, plans and receipts distinct

```text
read → observation ─┐
                    ├→ requests → bind and compose → fixed plan → preflight ┬→ preview
explicit current ───┘                                                       └→ commit → receipt
```

`patch` follows the same path as `plan` then `apply`, keeping the plan in memory. Given the same bound originals, saving and loading must preserve paths, guards, proposed bytes, moves, attribution and which observations to request. Only compare findings under the same checkers. A fresh `patch --current` after another writer intervenes is a different operation. Preview checks a plan but does not grant a later write.

Use one strict JSON request shape for one file or many. The CLI adapts single-target flags to the same shape. This example replaces three original lines:

```json
{"version":1,"files":[{"file":"task.go","base":"<read token>","edits":[
  {"target":{"lines":[104,106]},"op":{"type":"replace","text":"return ctx.Err()"}}
]}]}
```

Use `plan --request a.json --request b.json -o change.plan`, `preview change.plan`, then `apply change.plan --expect DIGEST`. Use `patch --request a.json` for immediate execution. The verb, not a request field or output option, determines whether targets can change. Permit one stdin source (`-`) per invocation. Reject duplicate, unknown, null or incompatible fields and multiple payload sources. For option-like text accept `--replace=-value` or an explicit file/stdin source; diagnose a missing value without eating the next option.

Keep request files when replanning or combining work. Retain the digest of each original request buffer (the versioned serialization for flags), input ordinal and JSON Pointers through grouping, expansion and errors. An ordinal distinguishes two identical inputs. A digest identifies input bytes; it cannot reconstruct the request. Do not embed a second executable form in the plan.

### 2. Carry the version once per file

Follow [source references](specs/source-references/spec.md). For a line window emit `{file, base, total, first, lines}` once per file, with `lines` containing only strings. Position `i` is line `first + i` for zero-based `i`. Use `first: null` for an empty window. Keep the file header in text mode. Offer parallel `anchors` only on request; allow a base-only read of arbitrary file bytes for checks and moves. Group node references under the same file header. Returning a window never narrows the search domain of a subsequent query.

For example, `read --mode line --offset 104 --limit 3 --json task.go` returns a file entry like this:

```json
{"file":"task.go","base":"<read token>","total":180,"first":104,"lines":["\t\t}","\t\treturn ctx.Err()","\t}"]}
```

Use the same `files` array for one file or many. For a node list, [select occurrences by page](specs/source-references/spec.md#requirement-page-the-occurrences-before-adding-context) before adding context. A gap has a place in the list even if it contributes no text. A trailing terminator does not create an extra line. Merge overlapping windows within one hit only. Keep the entire reference even when another hit shows some of the same lines.

`read` and the binder share one source observation: resolved path, raw bytes and a versioned, domain-separated BLAKE3 token over the length-delimited path and full bytes. Derive displayed text, line boundaries, provider input and the token from that buffer. Do not hash normalized newlines or re-open the path to populate a reference. A page from another version cannot extend this observation.

Require `base` (`--base TOKEN` or `--current`) for every source, including fragment destinations. A token can accompany a query as well as a reference. `current` explicitly chooses the source at binding; it cannot qualify bare coordinates or an observed node. Resolve references by the exact ordered span list, subject and identity on the matching version. Check queries for uniqueness and every provided anchor at its original line. `LINE:HASH` uses the existing eight hex digits excluding the terminator; it cannot attest to earlier interior text. Never infer `current` from a missing or failed guard.

### 3. Compose before lowering to effects

Use [edit composition](specs/edit-composition/spec.md). Combine inputs by concatenation, preserving order, duplicates and origins. A fragment destination is a zero-based index into its own request's `files` array. Resolve that reference and check the address form against the referenced entry's base before grouping. Keep the input ordinal with the index. An alias in another entry cannot supply a missing base or authorize a numeric address under `current`.

Group by resolved path, conjoin all conditions and bind one snapshot per file. Expand both legs of each move on those originals. An empty edits list contributes a check. Only after expansion can a file with no edits be classified as check-only and skip decoding. A text operation with no net change still has claims, locations and reporting scope. Reject an empty batch. Regrouping inputs cannot change acceptance; permuting independent edits can change provenance but not effect. Do not deduplicate repeated writes.

Separate **what was read** from **what is claimed** and **what changed**. For example, the class name helps locate `A.f`, but changing just that name does not write the method. Conversely an assignment of the existing value has a write claim but no net effect. Preserve the claim until all conflicts have been decided. Report a real witness, or the file for a combined failure with no attributable pair.

#### Select once, then interpret the operation

Resolve a code name, configuration path, kind/name query or observed reference on the bound original. The provider first identifies **which occurrence** the address selects, then interprets the operation on that subject. With the same source and provider, substituting another address for the same subject must preserve support, refusal, claimed writes and output bytes. The input position in an error still belongs to the actual request.

For each file, use the same provider for structural reads and edits. A `NodeRef` carries `{spans, subject, identity}` under the file's base. The subject is `Syntax(kind)` for code or `Config(role, shape)` for settings. A `Member` is a key–value entry, an `Element` a sequence item and a `Root` a document. Each can hold a scalar, mapping or sequence. Only members have key names.

An occurrence can occupy several parts of the original. Record a nonempty list of half-open byte ranges in source order, without overlaps or duplicates. Use one range for a code node. Context can be partial; the reference must be complete. At binding, compare the list with the provider's ranges on the matched source. Do not sort, merge or repair a supplied list.

For a TOML table or array of tables built from several declarations, keep one span per contributing header or assignment, even when adjacent. Skip unrelated declarations, standalone comments and blank lines between declarations. A multiline assignment is still one declaration. The provider that issues the ranges must reproduce them at binding.

```toml
[a]
x = 1
[other]
z = 2
[a.b]
y = 3
```

Here `a` has four spans: `[a]`, `x = 1`, `[a.b]` and `y = 3`. Its reference skips the entire `[other]` section. Conversely, `a.a.b = 1` can give `a` and `a.a` identical spans, roles, shapes and even the same key name. Their identities must still distinguish the two positions in the document when read back in a fresh process on the same base. Resolve each reference to one provider-local occurrence during binding. A transient parser ID cannot serve as the external reference.

Expose one reference per displayed occurrence. A kind/name selector on a configuration file matches roles and member keys, never parser kinds such as `key` or `array`. Do not issue or accept raw syntax references for keys, values or comments. Use explicit lines or file boundaries for raw edits. A missing suffix has no reference.

The provider derives a member's optional name from the key, independently of its reference. In YAML use the text of a directly written scalar, before converting it to a number, boolean or null. Decode escapes, folding, indentation and trailing line breaks in the original context. Omitted keys, collections and aliases supply no scalar text of their own. Keep these members in the list, but exclude them from name filters. A decoded empty string is a name.

Keep code names intact. A configuration path starts at a document root and follows zero or more typed segments. With no segments, lookup returns that root. Spell this path `[]` in text, as in `--current --config-path '[]'`. A missing path or blank string is not a root query. `[""]` names an empty key, `[0]` selects the first element and `["0"]` names a key. In a multi-document YAML stream, select the document before using `[]`; the operation cannot pick a document by its shape.

For nonempty paths follow the [format-specific path and creation rules](../../../skills/identedit/references/config-path-patching.md#path-syntax). Normalize the path-only `ReplaceOrCreate` to `Replace` on a match before checking operation support. Only a nonempty missing suffix with explicit creation can bind an insertion site, including in a supported empty document. The site exists only during planning.

A path is a query, not an occurrence ID. Require a unique match at each step before descending or creating. In `{"a":{"x":1},"a":{"y":2}}`, `a.y` fails at `a`. A reference to `y` in the second branch needs no path lookup. Bind it directly on its observed base. The provider must be able to distinguish that occurrence and check the edit; ambiguity or provider failure never means absence.

In `{"a":1,"a":1}` the two members remain distinct despite equal keys and values. Use the same local occurrence for every address selecting one entry. Discard those local identities after checking claims and fixing the effects.

Role and shape determine the meaning of the operation. The provider must also be able to express it on this original while preserving unrelated entries. A single range does not guarantee support, and several ranges do not by themselves prevent it. Reject the batch if the operation cannot be realized in full.

| Original subject | Permitted effects |
| --- | --- |
| Inclusive lines or anchors | Replace or delete a range; insert before or after a single line. Numbered coordinates are one-based. |
| Code syntax node | Raw replace, delete, insert before/after, scoped regex, or move with literal affixes. These operations act on the selected syntax, not its parent. |
| Mapping member or sequence element | Replace one value or delete the whole entry with the required separators. |
| Sequence, whether at the root or held by an entry | Append one element. A scalar or mapping has no sequence tail. |
| Creation site | Create the missing suffix in a supported mapping or empty document. |
| File start/end | Insert literal bytes. Both boundaries name one gap in an empty file. |
| Whole file | Move without decoding the source as text. Reserve both paths. |

In `{"plugins":["a"]}`, `plugins` is one member with a sequence value. Replacing it changes only `["a"]`, deleting it removes the member, and appending adds to the sequence. The string inside is a separate, unnamed element. A root can supply a traversal or creation context, or a tail if it is a sequence. It has no parent entry to replace or delete.

#### Combine claims on the original

Compare claims on the original. Two nonempty byte spans conflict if they intersect. An insertion conflicts with another at the same gap and with any span it touches, including either endpoint. Count separators consumed by a deletion as part of its span.

Keep the original line claim until conflict checks finish. Replacements and deletions conflict if they share a line, even an empty one. Inserting before or after a line claims only the gap. For a line replacement, let `s` be the first line's start, `c` the end of the last line's content and `t` the end of its terminator (`t = c` if absent). The replacement covers `[s, c)`, including any internal line breaks. Compare independent byte edits as follows:

- An insertion at `p` conflicts if `s ≤ p ≤ t`. The retained terminator extends this guard without becoming part of the content rewrite.
- A nonempty write `[a, b)` conflicts if `a < c` and `s < b`. For a single empty line (`s = c`), this requires the write to cross that position.

Order accepted forward contributions by `(start, end)` in the original. A write ending at the empty line comes first, then the line replacement, then a write starting there. Keep the middle contribution even when it emits nothing. Once frozen, the sequence itself determines the order (§4).

An empty byte span alone cannot identify an insertion. In `"\ny"`, replacing line 1 with `"x\n"` and inserting `"x"` before line 1 both emit `"x\n"` at offset 0. Only the replacement blocks an insertion at offset 1, just after the original LF.

A fragment move deletes the original code node and inserts its bytes at a code node, single-line or file boundary without inferred spacing. Check both legs against other claims and each other. Keep one origin with distinct source and destination roles.

Resolve all logical line ranges on the original before choosing separators. A replacement supplies one or more lines: split on CRLF, CR or LF, retaining empty pieces including the last. Deletion supplies none. Inserting before `i+1` and after `i` names one gap; use the preceding terminator there, the first line's style at the start, or the nearest preceding style at unterminated EOF, defaulting to LF. Reject empty insertion.

Use the first selected line's terminator between replacement lines. If it has none, use the preceding surviving line's ending or LF at the start. Keep the last selected line's terminator after the replacement.

Preserve the file's final newline convention unless the last surviving line is empty: it needs a terminator to remain visible. At unterminated EOF, a payload ending in a break repeats its internal separator to terminate the final blank. An empty payload instead takes the preceding surviving line's ending or LF if none survives. For example, replacing lines 2–3 of `"a\nb\rc"` with `"x\n"` gives `"a\nx\r\r"`, while `""` gives `"a\n\n"`.

When deleting a suffix of an unterminated file, determine the last surviving line from the original and the logical line edits alone. If it is nonempty, include its separator in the first deletion of the suffix. If it is empty, keep its separator. Deleting every line leaves zero bytes.

Check where the combined line edits join. A bare CR followed by an empty line ending in LF would read back as one CRLF. Insert a CR immediately before that LF, in the replacement supplying the LF or the rightmost splice touching it from the left. This keeps both bytes and changes the empty line's ending to CRLF. A replacement that fills the blank instead needs no adjustment. Freeze these contributions before merging independent raw writes. Do not normalize the merged file or rerun line rules on an inverse.

A line replacement supplies logical lines. A code edit specifies only which text to change. The two can produce identical bytes on their own yet [compose differently with a deletion](specs/edit-composition/spec.md#requirement-keep-code-edits-literal-in-mixed-batches). Check code edits against the fixed line claims, including any separators the deletion consumes.

Expand regex captures against the original selected text, including strings and comments. Retain each match span, not a replacement of the enclosing function. Reject invalid patterns and zero matches. Treat zero-width matches as gaps subject to the same conflict rules. A whole-node replacement still conflicts with interior substitutions.

Keep [format-specific edit checks](../../../skills/identedit/references/config-path-patching.md#batch-edit-intents) with the provider. Check three things separately:

1. **Logical target.** Replacing or deleting an entry conflicts with another structural edit of that entry or its descendants, even across sections. Two appends compete for the same sequence tail. Appending and editing an existing element can coexist if their byte claims allow it. A missing suffix belongs to its original parent, not to a different parent with the same name.
2. **Write extent.** Derive the claims from the operation. Replacing a value claims its representation, deleting an entry claims every part and any required separators, and appending claims the insertion site and punctuation. Do not treat the reference spans as a list of replacements. Two deletions that consume the same comma conflict. An opaque creation reserves the entire rewritten root, or the insertion gap for an empty root. A provider cannot widen a claim after seeing a competing edit.
3. **Rendering context.** A provider may inspect or render the enclosing object to check a value. That does not reserve the object. Unlike the 0.9.0 container replacement, a large rendering context alone cannot exclude a raw edit of a sibling.

Check each payload in context, then check the combined format edits on the original without independent raw edits. Each replacement, append or created leaf supplies one value. Account for every surviving entry in order, preserving duplicates and all content outside the requested changes. Deleting an element can shift indices but cannot retarget another edit. A map that collapses repeated keys cannot establish this: in `{"a":1,"a":2}`, replacing `1` with `10, "a":99` would add an entry without changing the final lookup of `a`. Reject the batch if the provider cannot establish these properties.

For example, after `[[items]]` and `name = "a"`, a later `[items.meta]` still belongs to that element even across `[other]`. Inserting a new `[[items]]` immediately after the name would transfer `meta` to the new element. A valid append must preserve that ownership. Checking only byte overlap or successful parsing would miss the error.

Emit literal replacements at the claimed spans and insertions at the claimed gaps. Applying just these format writes to the original must reproduce the checked format rendering byte for byte. Merge them with the raw writes on the same original, copying every unclaimed interval unchanged. Keep each contribution distinct, including adjacent and equal-value edits. This lets a line edit of `b` survive a member edit of `a` even when both lines are inside the object the provider rendered. Never rediscover ownership by diffing two buffers: equal substrings can occur more than once.

For example, changing `a.x` cannot itself change `b.y`. A separate line edit may explicitly change `b.y`. A raw edit can also rename `[a]` or even put the selected bytes inside a TOML multiline string. The contract locates `a.x` in the original. Finding an equal `a.x` elsewhere in the final text would not establish that the edited bytes still serve that role. We do not track that property for either code or settings.

In TOML, determine which containers remain after combining all format edits. Deleting both `a.x = 1` and `a.y = 2` leaves no `a` if those assignments alone defined it. The same rule applies up the chain of implicit parents. Keep an explicit `[a]` even if it becomes empty. Do not synthesize a declaration or an extra edit for an implicit parent.

A `[[items]]` header declares one element. Removing its last field leaves an empty element. Removing the last element leaves no `items` member. In contrast, `items = [1]` has its own assignment, so deleting the element leaves `items = []`. The inverse restores the original declarations from the recorded edits.

### 4. Freeze only what execution needs

Follow [reviewed plans](specs/reviewed-plans/spec.md). Record every operand spelling, resolved path, source version, destination condition, literal splice, result digest, move and origin. Keep check-only entries. Resolve selection, claims and format obligations at planning time. The saved plan fixes their inputs and resulting bytes. Execution rechecks those bytes and conditions without reconstructing claims or repeating provider lookups for selection.

A text effect contains a nonempty sequence of literal splices: `{span, replacement, origin, role}`. One operation can contribute several, as with a scattered member or scoped matches. Order all contributions for the file together. For each `[start, end)` require `0 ≤ start ≤ end ≤ input length` and `end ≤ next start`. Copy untouched bytes up to each span, emit its replacement and advance the input cursor to `end`. Copy the remaining suffix once.

The conflict rules in §3 govern independent requests. A fixed plan already orders its edits, including several insertions at one gap or an insertion touching a replacement. Preserve that sequence through saving, loading, preview, execution and inversion. The origin identifies the contributing request, not the execution order. Do not group by origin, merge adjacent edits or check request conflicts again.

Before lowering, mark each file touched by a structural operation, including both legs of a fragment move and creation on an empty file. A move to EOF and a plain insertion can insert the same bytes at the same offset but require different reports. Record the file's provider family and grammar policy for both observations, including a fallback with no parser. The syntax check and named-node comparison use that choice independently (§7). Store neither a cached verdict nor a `current` lookup, query, regex program, executable hook or library path.

Resolve existing parents through the filesystem before joining the final component. Reject final links and unresolvable parents. Bind relative operands to the physical invocation directory, not the plan directory. Recheck every spelling, including aliases grouped together, and compare resolved paths without lossy display conversion. Distinct paths identified as the same underlying file by the platform's duplicate check conflict within a batch. Between commands an inode change alone is harmless. Treat a vacant destination as a separate state, never the hash of empty bytes.

Keep spellings in request order for each resolved path, including both ends of moves. Use the first spelling as the display name for diff headers, move entries, locations and observations. Save that order so loading and inversion preserve the name at each path. Report a failing operand as supplied. Identify restored and unresolved paths by their bound locations: a redirected spelling may no longer lead there. Never use a display name for a guard.

Save by staging a complete private file beside the requested output and publishing without replacement. Reject collisions with all target paths, including absent move destinations. A save error must remain visible; report whether publication occurred if a later step fails. Proceed only on successful `planned` output, never on file existence. Use `-o` for the artifact: redirecting stdout saves a receipt or an error, not a plan.

Hash the exact serialized plan bytes for `plan_digest`. Read the artifact once for digest comparison and decoding. Check version, field combinations, splice order and bounds, origin references, source coverage, move graph, reporting descriptors and reconstructed result digests before use. A plan is trusted local input, not a signed proof of authorship. Keep `--expect` outside it: omitting the digest authorizes the supplied plan, not an assertion that it was reviewed. The digest binds the reporting request, not the availability or output of a later checker.

### 5. Reverse the effect, not the request

For a fixed plan `P` that takes verified state `A` to `B`, the planner can derive another fixed plan `inverse(P, A)` that takes `B` back to `A`. Compare exact bytes and presence or absence at each bound path. Reversing twice reproduces the forward effect, with the original attribution, though plan digests can differ. Admit a new edit kind only when its effects support this round trip. A hash can check the original but cannot supply deleted text.

- **Text:** Undo each file's edits from the last splice to the first. This reverses the order of contributions in the plan, which can differ from request order. Compute the entire restored buffer before writing.
- **Moves:** Reverse each edge, carry all operand spellings with their paths, and recompute base tokens at the new source paths. Derive the order from the new vacancies. After `B→C` then `A→B`, undo with `B→A` then `C→B`.
- **Checks and unchanged files:** Retain their conditions without scheduling writes. Keep an unchanged text edit distinct from a check so its observations remain in scope. An all-check batch is its own inverse.

Derive one inverse splice per forward splice. After copying the preceding untouched bytes, let `a` be the current output byte offset. Emitting a replacement of byte length `n` gives the span `[a, a+n)` in the result. The inverse replaces that span with the verified original bytes of the forward splice. Keep its origin, including the input ordinal and pointer. Exchange fragment source and destination roles; the reverse source includes any inserted affixes. Other roles stay unchanged.

Keep inverse splices in file order. Between any two replacements the inverse sees exactly the same untouched bytes as the forward plan. Its spans therefore remain ordered and disjoint, even when several are empty at one position. Reversing again exchanges the slices back and recovers every original offset, replacement, origin and role. This argument needs the verified input and the ordered splices, not the subject's ranges or a reverse lookup.

Consider two scoped substitutions with empty replacements on `abcde`: X matches `b` and `d`, Y matches `c`. The result is `ae`. All three inverse spans are `[1,1)`. A streaming renderer emits `b` (X), `c` (Y), `d` (X). An in-place renderer visits them backwards: `ae → ade → acde → abcde`. Only the final buffer is installed. Grouping by request would produce `abdce` or `acbde`. Even when the three bytes are identical, grouping loses the original attribution.

Use normal preview and apply for the inverse, with fresh preflight against the entire expected result. Bind the restoration digest to the original bytes. Keep the text reporting scope and assess the new before/after pair, not the old findings. Do not rerun selectors or require a successful parse in either direction. Undoing a repair can restore a broken file.

Keep no undo history by default. On request, derive the inverse from the locked inputs and publish it privately at the specified new path before the first target write. A save error stops the edit. Keep the publisher's `{output, plan_digest}` until the transaction finishes. On success return it under `inverse`, even on a no-op. Use this digest with `apply undo.plan --expect DIGEST` to bind undo to the exact bytes published. Reading the path later could identify a different plan.

If commit fails, report publication separately from the write error and recovery state. An inverse on disk does not establish a commit. Managed history under XDG state would require separate opt-in and a retention policy.

### 6. Admit the batch once and record effects at commit

The CLI owns decoding and orchestration. Source acquisition owns file identity and bytes. The provider resolves selections and interprets structural operations. The planner checks claims and freezes effects. Decoding cannot admit a write. Preflight checks the plan on current inputs; only the transaction writes or restores targets. Replace the direct line writer and saved-plan interpreter with this path.

Acquire locks in deterministic path order. Open sources read-only with shared locks for preview and check-only entries. For a text commit, open for reading and writing and take an exclusive lock up front, even for cancelling edits. Never upgrade a reader. Preview can contend with a writer during the check but releases the lock before returning.

At every preflight, including preview and inverse execution, check all operand bindings, source versions, platform-detectable duplicate files and destination states. Two unchanged paths with identical bytes can have become hard links since planning. Report stale source bytes using the same path-bound version tokens as discovery, including at the final check before replacement.

Track each affected entry as absent or present with its content digest and live identity. Recheck its spellings and expected state immediately before each replacement or no-clobber rename. Execute chains from the vacant end (`B→C`, then `A→B`). The second step needs the vacancy created by the first. Record each visible change before fallible follow-up such as directory sync. If the installed state cannot be established, mark that change unresolved rather than guessing a rollback guard.

Keep the original text, its permissions and the proposed text together under the source lock until commit or recovery finishes. As each replacement becomes visible, record its file identity and a reference to that checked source. Before restoring it, compare the file with the proposed bytes and check its identity. This catches a same-size rewrite with an unchanged timestamp and a different file containing identical bytes. The recovery log needs neither a copy of the original nor an index into a second array.

On failure stop forward work. Roll back only the steps that became visible, in reverse order. The full inverse expects a completed batch and cannot recover a partial commit. Guard each rollback step with its recorded post-write state. Refuse to overwrite intervening changes. Verify restored bytes and path occupancy; report uncertainty per path, including dependencies that could not be undone. Only verified restoration counts as rollback.

### 7. Derive the answer before discarding the buffers

Use [edit execution](specs/edit-execution/spec.md). Return JSON on stdout by default for edit commands. Top-level `status` distinguishes `planned` (an artifact), `preview` (with `would_change`) and `committed` (with `changed`). Preview and commit include `checked_files` and `change_count`. Count each distinct source once after composition. A check contributes zero changes, text contributes one if the final bytes differ, and a move contributes one. Neither filesystem calls nor changed directory entries measure this effect.

Callers can test `jq -e '.status == "committed"'` for completion. Read `.changed` only within that branch. A false value means success without a net edit, not a reason to retry. The same two operations can restore the input or change it depending on the replacement text; calculate the effect before projecting optional detail.

Keep three decisions separate:

| Question | Evidence | Consequence |
| --- | --- | --- |
| Can we perform this operation? | Original selection, operation constraints, conflicts, fixed plan integrity and current guards | Missing required evidence rejects the batch before writing. |
| What did the checker find? | The complete proposed buffer and the applicable grammar or rule | Report findings, no findings, or why the check was unavailable. |
| What structure changed? | Comparable observations of both original and proposed buffers | Report the delta or why it could not be measured. |

For each structural file, JSON preview and commit request both observations from the recorded provider. Use its syntax rules on the complete proposed buffer and its named-node projection on both buffers. This applies to configuration files too. A format check on the provider's own edits in §3 cannot substitute for the final syntax check, and the final check does not repeat the format constraints on raw input.

Record coverage independently. A syntax finding survives a failed structure comparison. If the selected provider lacks one capability or it cannot run, mark that observation `unavailable` with a reason. Do not silently switch providers. Plain line or boundary edits alone request neither observation (`out_of_scope`), but their bytes participate in a structural edit's result. Report the check, file and proposed location when known; a finding may predate this edit.

Use the [existing provider checks](../../../skills/identedit/references/protocol.md#node-result-parsing) as evidence, not write gates. Report a bundled Python empty block on the assembled file. For headers, acceptance by either C or C++ suffices to avoid a joint syntax finding; if neither accepts and one could not run, report unavailable rather than joint rejection. No checker establishes language-wide validity. Losing a provider needed for selection blocks planning. Losing it after planning affects reporting, not the ability to apply exact bytes.

Render default `diff: {text, file_moves}` from the same buffers and ordered moves. `--no-diff` removes only this view. Report splice input locations in each file's stored order, including repeated origins and gaps, before limiting the list. Keep them separate from subject spans and proposed diagnostic positions. `preview --diff` alone selects text output; allow `--color` only there. Reject contradictory output flags before effects. Discovery, including failed-diff lookup, belongs to `read` and never reports execution.

Return zero on success, nonzero on failure. Emit a typed JSON failure on stdout for command failures, and usage diagnostics on stderr for argument errors. Use `rejected`, `rolled_back` or `rollback_failed` for target outcomes. Publication and receipt delivery are separate from target mutation. If the process stops or the caller loses stdout, missing success evidence does not establish rejection. Inspect current files before retrying. A stale same-path comparison can show `matches_proposed`; it cannot recover the original receipt or justify retrying a fresh append.

After a successful inverse, the original plan can match again. The sequence `A → B → A` and an untouched `A` have the same content and occupancy. Neither a base token nor a plan digest is an idempotency key.

## Risks / Trade-offs

- [More stale refusals] → A comment-only edit can invalidate a plan. Re-read and deliberately replan from retained requests rather than silently retargeting.
- [Full-file work for small windows] → Pay for one observation per file per binding. Compact output saves repeated metadata, not source I/O. Measure response sizes separately from execution time.
- [Concurrent writes] → Locks can be advisory and path checks are not a filesystem compare-and-swap. Preserve guarded replacement, no-clobber moves and explicit incomplete recovery. Do not promise restoration of inode identity or metadata.
- [Sensitive local artifacts] → Plans contain paths and replacement text. An inverse can contain secrets the edit removed. Keep artifacts local and private. A digest detects substitution only if the caller retains the expected value independently.

## Migration Plan

Deliver the protocol as one breaking cutover after the common engine and cross-command tests are ready. Update CLI help, README, the project skill and its references together. Replace line-object adapters with `first` plus an index and one `base`; use `plan -o` instead of redirecting `edit`, combine request inputs instead of `merge`, and use `preview` instead of a dry-run flag. Remove automatic repair and legacy aliases that could turn a preview into a write. Re-read stale inputs explicitly.

Read new structural references before migrating a saved address. Pass the whole `spans` list, even for a single code range. Do not wrap a legacy `span` hint in a list or infer an entry from a former literal value handle. Use a member reference for entry operations and a line edit for a raw change such as renaming a key.

Callers that treated a proposed-result parse error as proof that nothing changed must branch on transaction status first. Inspect `diagnostics` in JSON preview before applying if findings should stop a write. After a commit, correct the result or apply a previously requested inverse. Do not repeat a committed edit because of a finding.

Old changesets lack the necessary path and version evidence. Finish them with the matching old CLI or regenerate from original intent. On rollback restore the previous binary and matching caller guidance together, discard incompatible artifacts and inspect any uncertain effects before issuing new writes. Switching binaries never undoes edits.
