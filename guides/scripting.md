# Scripting Identedit

Use `--request` for a [batch of edits](../skills/identedit/references/requests.md) and `--json` for [structured results](../skills/identedit/references/results.md). These options are independent. For example, you can preview a JSON request as a text diff, or get a JSON receipt for a single edit made with flags.

The Bash examples use `jq` and fresh temporary directories. In your scripts, redirect stdout to a new file, check Identedit’s exit code, then read the file. A failed `jq` filter can’t undo a write.

## Preview two changes

Here `"current"` asks Identedit to find both targets when the preview runs. Look for `return 30` inside `timeout` and `8080` in `server.port`. The preview leaves the files untouched.

```bash
(
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") && cd "$work" &&
printf 'def timeout():\n    return 10\n' > client.py &&
printf '{"server":{"port":8000}}\n' > settings.json &&
identedit preview --request - <<'JSON'
{"version":1,"files":[
  {"file":"client.py","base":"current","edits":[
    {"target":{"selector":{"kind":"function_definition","name":"timeout"}},"op":{"type":"scoped_regex","pattern":"return 10","replacement":"return 30"}}
  ]},
  {"file":"settings.json","base":"current","edits":[
    {"target":{"config_path":{"path":["server","port"]}},"op":{"type":"replace","text":"8080"}}
  ]}
]}
JSON
)
```

To protect earlier reads, [build the request from the observed versions](plans.md#review-a-batch). Repeating `--request` combines inputs in order. A receipt or a saved plan can’t substitute for a request, so keep the original requests if you might need to rebuild.

## Supply replacement text

Choose exactly one body source for operations that take text:

- `--text TEXT`: nonempty argument. Attach leading hyphens with `=`, e.g. `--text=-value`. `--text -` is a literal dash.
- `--text-file PATH`: nonempty UTF-8 file, or `-` for stdin. Spaces and trailing breaks count.
- `--empty-text` (JSON `""`): deliberate empty text. Gives one blank line for line replace/insert, zero bytes for code replace. Invalid as an encoded JSON/TOML value or literal file-boundary insert.

Use `--delete` to remove lines, and `--text '""'` for an empty JSON/TOML string. Omitting the value after `--text` and passing `--text ''` both fail. If `--text-file` reads zero bytes, check the file or producer before changing the edit.

Use stdin at most once per command. For a request, plan input, diff or text file, `-` reads stdin and `./-` names a file. Plan outputs must be new files, never `-`.

A failed generator can leave a nonempty prefix, so run it first and pass the file only on success:

```bash
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") &&
printf 'def answer(): return 0\n' > "$work/demo.py" &&
printf '%s' 'def answer(): return 42' > "$work/body" &&
identedit write "$work/demo.py" --current --kind function_definition --name answer --replace --text-file "$work/body"
```

Keep `&&` after external generators—checking a pipeline status after `write` is too late. Check variables before building JSON if empty means "skip." A target `base` does not cover `--text-file`; [save a plan](plans.md#review-a-batch) to freeze it.

## Check a successful write

A setting can already have the requested value. Test `status` for success and `changed` for a byte change. This write succeeds without changing the file:

```bash
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") &&
printf '{"port":8080}\n' > "$work/server.json" &&
identedit write --json "$work/server.json" --current --config-path port --replace --text 8080 > "$work/result.json" &&
jq -e '.status == "committed" and .changed == false and
  .file_effects[0].effect == "same_bytes"' "$work/result.json"
```

A successful write can also leave broken syntax. Deleting the only method below leaves an empty class. The command commits the deletion and reports the problem:

```bash
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") &&
printf 'class A:\n    def f(self): pass\n' > "$work/example.py" &&
identedit write --json "$work/example.py" --current --kind function_definition --name f --delete > "$work/result.json" &&
jq -e '.status == "committed" and .changed and
  .file_effects[0].diagnostics.entries[0].kind == "empty_block"' "$work/result.json"
```

Read the [diagnostics on each file](../skills/identedit/references/results.md#syntax-diagnostics). The bundled Python checker looks for empty required blocks even if they predate the edit. For `.h`, either C or C++ can accept the file. A checker can be unavailable, for example after a code move into `notes.txt`. To reject a change based on those findings, inspect a [saved preview](plans.md#review-a-batch) before applying it.

## Preserve file names

Copy `file` from `read --json` without converting it to a shell string. The [path value](../skills/identedit/references/requests.md#files-and-versions) keeps the original spelling, including `./`. Empty names, NUL units and native objects from a different platform are rejected.

Targets and plan outputs must end in a file name (`./f` and `dir/../f` work; `f/` and `f/.` do not). On Windows, alternate data streams and paths that change meaning when resolving the parent separately are rejected; use a verbatim path like `\\?\C:\work\report.` for a literal trailing dot.

This filename contains a tab. It works in a request, but not in a [unified diff header](../skills/identedit/references/results.md#diff-output). `--no-diff` omits the patch for every file in the batch, so review the text separately:

```bash
(
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") && cd "$work" &&
file=$'log\t1.txt' &&
printf 'old\n' > "$file" &&
identedit read --json --lines 1 "$file" > page.json &&
jq -e '{version:1,files:[.files[0] | {file,base,edits:[
  {target:{lines:[1,1]},op:{type:"replace",text:"new"}}
]}]}' page.json > request.json &&
identedit preview --request request.json --no-diff
)
```

When a path cannot appear in a diff header, a command that would show the change rejects the whole batch before writing or saving. Plain `plan` doesn’t need headers. Neither do checks or byte-for-byte no-ops.

## Read a patch

For a patch alone, use `preview --diff --color never`. The bytes on stdout match `diff.text`, even when the patch is empty. Read stderr for warnings and any plan digest. Don’t combine `--diff` with `--json` or `--no-diff`. Only `preview --diff` takes `--color`. Hunk numbers count LF, not bare CR. Use [numbered lines](lines.md) for edit addresses.

## Trace a failure

Start with the [exit code](../skills/identedit/references/results.md) and [recovery outcome](../skills/identedit/references/results.md#recovery). For example, a missing or malformed `apply --expect` is a usage error (exit 2). A well-formed but wrong digest fails during execution (exit 1). A failure to deliver either a result or an error can leave you without a usable response (exit 3).

To locate a failed edit, read the [error fields](../skills/identedit/references/results.md#error-details). A JSON pointer identifies a position within one input. Two inputs can both point to `/files/0/edits/0`; check `input` too. Flag edits use equivalent JSON pointers. A decoder’s line and column can be relative to the object named in the message.

Suppose entry 0 checks `./b.py` and entry 1 moves a function from `a.py` before a function in entry 2 (`b.py`). Both spellings refer to the same file, but where the failure occurs matters:

- Missing destination function: `error.file` is `./b.py`, pointer `/files/1/edits/0/op/gap/before` (missing source function points to `/files/1/edits/0/target`).
- Parser rejects `b.py`: origin names `./b.py` at `/files/0` with `scope: "source"` (first spelling of the shared file).
- Stale base on entry 2: origin names `b.py` at `/files/2` with `scope: "entry"`. Neither file-level error repeats `error.file`.

A request, replacement file, diff or plan path is not an edit target. Confirm the intended file before reading it. Use `read FILE --base B` to reject a different [file checksum](plans.md#what-the-transaction-protects). A match doesn’t prove the file is unchanged. Without a base you get a fresh observation.

## Inspect hard links

Replacing a shared file would detach one name. Writing in place instead would change every name. [Check the outcome](../skills/identedit/references/results.md#recovery) before deciding what to do.

- `hard_linked`: find matching names with `find . -samefile ./a.txt` (macOS or GNU `find`; other names may lie outside `.` or in inaccessible directories) or `fsutil hardlink list a.txt` (Windows NTFS).
- `link_count_unavailable`: the link count was zero or unreadable. Check what the path names; if the filesystem cannot report link counts, making a copy on that filesystem won’t solve the problem.

If you intend to separate one name, copy the contents to a **new** file. Confirm bytes match and the copy has link count 1—on macOS/Linux, `cmp ./a.txt ./copy.txt` and `ls -li ./copy.txt` (link count follows permissions). Once concurrent edits are ruled out, replace only the intended name with that verified copy and preview again.
