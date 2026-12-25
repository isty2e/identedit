# Design

## Context

The registry opens libraries while constructing the list of providers. Its last provider estimates spans without a parser. Removing that entry alone would also reject code moved to the end of `notes.txt`: both ends request diagnostics, but only the source needs a node.

## Goals / Non-Goals

Keep selection independent of the machine’s installed grammars. Preserve the existing filename rules, the dual C/C++ header check and the JSON/TOML configuration model. This change neither adds languages nor changes selectors, reference encoding or the general error format.

## Decisions

- **One lookup for new requests.** Common owns a static catalog with each grammar’s extensions and basename aliases. Reads and composition ask it for a provider by path. No runtime registry or second JSON precedence rule is needed. Keep the dedicated JSON and header behavior.
- **Decide per original file.** After routing moves and grouping aliases, any node address requires a parser. Otherwise an incoming code fragment needs only a reporting policy. Plain edits and checks need neither. Looking at the first edit or only local requests would miss mixed batches.
- **Resolve fixed checks by name and policy, never extension.** Keep the guarded v1 pair and its validation. `fallback` names the absence of a parser, not a selection algorithm. `installed` remains readable but always unavailable. Inversion copies the pair. A cache keyed only by name would let a bundled checker stand in for an installed one.

## Risks / Trade-offs

- Private formats lose structural matches. Identify the unsupported operand and explain how to use guarded lines. Keep missing matches and rejected syntax distinct.
- A dummy manifest cannot prove it was never opened. Remove both loading paths and their dependencies. Check that former installation commands fail and existing files survive.

## Migration Plan

Ship the CLI, language list and agent guidance together. Remove installation steps from scripts. Existing guarded plans need no conversion. Rolling back to a build with external loading can reactivate old libraries because this change leaves them on disk.
