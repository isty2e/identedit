# Tasks

Follow the order below rather than sorting by task number. Tasks 1.3 and 4.4 keep their original IDs for existing references. Test each step as you build it. Switch the public commands, help and repository skill together in [one cutover](design.md#migration-plan).

## 1. Take two original lines through preview and commit

- [x] 1.1 Share path resolution and byte-version generation between reads and binding. Check same bytes at another path, changed terminators outside a window, parent redirection, leaf links, binary inputs and same-path inode replacement.
- [x] 1.2 Emit compact line windows and optional anchors from the same snapshot. Recover original line numbers from real `read` output for multiple files, empty windows and mixed endings. Compare output sizes against the same 0.9.0 inputs. Update read help and the line guide.
- [x] 1.4 Normalize flags and versioned requests to one input with provenance. Document the request in the protocol. Test explicit `current` with matching endpoint anchors but a changed interior, rejection of bare numbers under `current`, missing bases, duplicate fields, leading hyphens and conflicting stdin sources.
- [x] 1.5 Read just the first two lines. Bind both edits to that version, check their claims and build the in-memory `FixedPlan` from [design §§3–5](design.md#3-compose-before-lowering-to-effects). Replace line 1 of `a\nb\nc\n` with `a\nb` and delete original line 2. Expect the original bytes in either request order. With `a\nz` instead, expect `a\nz\nc\n`. Derive the inverse from verified originals and check both round trips, including splice order and attribution.
- [x] 1.6 Exercise the shared executor directly, before adding plan files. Run locked preflight for preview and repeat it for single-file commit. Check the actual bytes, `would_change` and `changed` for both cases in 1.5. The cancelling edits retain two locations and commit without a write. Change an undisplayed line ending after preview and verify rejection leaves that change intact.

- [x] 1.7 Compose logical replacements and deletions before fixing byte boundaries. Check empty and trailing payload lines, mixed endings, adjacent deletions, reversed request order, conflict pointers and exact inverse attribution.
- [x] 1.8 Separate shared preview and check-only access from exclusive text commits. Check contention, read-only sources, supplied operand names and source versions at late verification.

### Structural references

Start 1.3 any time after 1.2. It must be ready for 2.3, but the line edits do not depend on it.

- [x] 1.3 Emit compact node windows and bind the complete references from `read` in a fresh process. Cover overlapping symbol context, paging zero-width spans, omitted vs empty and multiline YAML keys, a sequence member and unnamed child, coincident root and entry spans, same-named parents sharing a dotted declaration, and a table split across windows. Keep adjacent TOML declarations distinct and skip intervening comments and blank lines. Reject stale, incomplete, reordered, repeated, merged and widened ranges. Migrate read examples.

## 2. Extend the same plan to batches, structural edits and moves

For each new operation, verify the forward result against expected bytes and paths before reversing it. Check restoration in memory as soon as the operation can produce a plan. Keep the reporting scope of structural edits even when a plain edit would produce the same bytes.

- [x] 2.1 Check each entry's base and request-local references before grouping. Bind once per path. Test reordered inputs with equal local indices, empty entries, an invalid borrowed base, conflicting versions and original diagnostic pointers. Reject an empty batch but retain check-only sources.
- [x] 2.2 Complete line and file-boundary claims, including before/after insertion. Update the line examples and compare rendered bytes and locations for first-line, EOF, CRLF, CR and mixed cases. Reject shared gaps and insertions touching either end of a rewrite.
- [x] 2.3a Resolve code nodes and scoped matches on the original. Test duplicate names outside the displayed page, container rename plus member edit, captures, empty and absent matches, disjoint substitutions, whole-node overlap and mixed line and node claims. Exercise the [empty-line scenarios](specs/edit-composition/spec.md#requirement-distinguish-a-line-replacement-from-an-insertion) in both orders. Contrast a replacement and an insertion that emit identical bytes. Check conflict origins and verify bytes, ordered spans and origins through inversion and double inversion for a filled line, a no-op and the [interleaved deletions](design.md#5-reverse-the-effect-not-the-request). Update the structural guide.
- [ ] 2.3b Resolve both fragment legs on the originals. Test two moves whose destination entries have the same local index in different requests, in both input orders. Reject a missing index even if another input has that entry. Classify checks only after expansion: a destination with no local edits still receives the fragment. Reject a conflicting destination. Update the structural guide for moves.
- [ ] 2.4 Compare support, refusals, bytes and conflicts across references, kind/name selectors and paths for the same occurrence. Exercise quoted keys, indices, missing children and nested sequences. Compare a root append via `[]` under `current` with an observed root reference. Distinguish a blank path, an empty key and an ambiguous YAML document. Reject raw configuration syntax addresses. Update the config guide.
- [ ] 2.5 Resolve each path step uniquely, including before creation. Test an ambiguous ancestor with a unique child and exact references to repeated equal members. Replace one, delete one, edit both disjointly and reject conflicting edits. Check survivor order and multiplicity, including an extra key hidden by a last-key-wins lookup.
- [ ] 2.6 Check logical and byte claims before rendering. Test same-value assignments, shared punctuation, opaque creation and disjoint member/line edits in one container in both orders. Compare format-only writes with their checked rendering and the final bytes with both edits. Update the batch examples.
- [ ] 2.7 Check operation contracts and the assembled move graph before publication or execution. Exercise one-value confinement, sibling preservation, a raw change to an enclosing table, unavailable selection, stale guards, conflicting endpoints, cycles and valid chains. For `A → B → C` with `C` absent, check the forward and reverse vacancies. A rejected batch yields no plan or target changes.
- [ ] 2.8 Compose a multi-part TOML deletion with an intervening edit in both orders. Reject descendant conflicts and reparenting on append. Round-trip single and joint deletions through the inverse, checking standalone comments, implicit ancestors, explicit tables, the last field vs the last table element, and an array with its own assignment. Update the configuration examples.

## 3. Save and inspect fixed plans

Work on the text format can start after 1.5. Use the batches from §2 to check that saving and loading also preserve every guard, move and reporting choice.

- [ ] 3.1 Encode ordered literal splices with origins and roles, source and result digests, moves and reporting scope. Document the artifact boundary. Round-trip through a fresh process without requests, retaining a splice even when its span and replacement are both empty. Reject legacy, incomplete or inconsistent plans, including text effects with no splices and backward, overlapping or out-of-bounds spans.
- [ ] 3.2 Implement `plan -o` and the separate publication receipt. Exercise existing output, an absent move destination, invalid requests and failure on either side of publication. Check streams, exit status, output integrity and untouched targets.
- [ ] 3.3 Extend locked preflight to the complete batch. Route `preview` through it and check `--expect` against the bytes decoded for `apply`. Compare in-memory and saved previews after removing the requests. Test swapped artifacts, changed working directories, same-byte aliases, changed sources, unavailable providers and `matches_proposed` with and without sufficient evidence. Update preview help and the transaction guide.
- [ ] 3.4 Save and reload inverses derived from verified originals. Preview X–Y–X contributions at one inverse gap and an insertion touching a rewrite. Check both request orders, length changes, identical payloads and same-value edits. Invert again and compare individual spans, replacements, origins and roles as well as bytes.
- [ ] 3.5 Check the loaded inverse against the expected result of an affixed fragment move, a config rewrite with duplicate keys, a syntax repair, unchanged files and a binary move chain. Verify the proposed restoration of path occupancy, exact bytes and attribution, including the reversed source's affixes.

## 4. Commit whole batches, recover failures and switch callers

- [ ] 4.1 Route `patch` and `apply` through fresh locked preflight and the same transaction. Recheck affected paths and expected states before each write. Compare immediate, preview and saved execution on equivalent originals, including the multi-file line reads from 1.2, no-ops, newly linked sources, binary move chains, redirected aliases and a destination occupied after preview. Verify one stale check at preflight prevents all writes.
- [ ] 4.2 Record visible replacements and renames before sync. Inject failures before and after mutation and during recovery. Fail the second rename in a chain with and without a competing edit to the first destination. Check actual paths and bytes against `rejected`, `rolled_back` and `rollback_failed`, including unresolved paths. Update recovery guidance.
- [ ] 4.3 Derive JSON outcomes, counts and optional views from checked inputs and completed effects. Compare display names across aliased operands, saved plans and inverses, and identify redirected aliases in errors. Exercise one client predicate across target types, cancelling edits, checks, suppressed diffs and mixed batches. Check text-only preview refuses moves.
- [ ] 4.5 Offer explicit inverse output for `patch` and `apply`. Document and use the returned digest in a fresh process to commit the inverses from 3.4–3.5. Compare actual bytes, occupied paths and ordered locations with preview. Test no default history, a no-op with suppressed diff, a substituted plan with matching inputs and a stale inverse. Fail publication before writes, then fail commit after publication. Verify recovery uses only visible effects even with an inverse on disk.
- [ ] 4.6 Compare independent diagnostics and structure coverage across immediate, saved and inverse paths. Exercise both Python examples, a raw syntax error outside a checked config value, header alternatives, empty vs populated roots, structural no-ops, both move legs, identical plain insertions and a missing checker after planning. Verify a finding can accompany a commit and guarded undo. Migrate callers that inferred no writes from a result parse error.

### One CLI cutover

- [ ] 4.4 Retire `edit`, `merge`, dry-run and repair routes. Move failed-diff discovery to `read`. Update help, README and repository skill examples together. Check legacy preview invocations cannot write and discovery cannot report a commit. Simulate a lost receipt and inspect the actual result before retrying.
- [ ] 4.7 Run the documented workflow with the candidate CLI: use a compact multi-file read, preview the saved plan, apply with the reviewed digest and undo explicitly. Check that the examples distinguish a committed no-op, a finding after commit and a stale refusal. Keep direct symbol, config and move examples available.

## 5. Verify the cutover

- [ ] 5.1 Combine a line edit, a structural edit and a whole-file move on distinct files. Compare the reviewed effects with the committed bytes and paths. Repeat from the originals, change one source after preview and verify that no target is written. Check the migration and rollback examples with their matching CLI versions.
- [ ] 5.2 Check the integrated change with the repository's formatting, locked Clippy, test and ignored diff-replay jobs, plus the platform-specific no-replace move checks. Preserve the distinct failure and recovery cases when replacing legacy fixtures.
