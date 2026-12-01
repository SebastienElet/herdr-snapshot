# herdr-snapshot

Read Herdr state, save a stable JSON snapshot, and emit a JSON diff only when that
state changes. A supervisor can poll cheaply and wake an agent only on exit `10`.
No LLM or network service is involved.

## Install and run

Requires Herdr on `PATH`. The CLI contract was exercised with Herdr **0.9.5**.
Supported systems are macOS and Linux; Windows is not supported in this release.
The pinned Rust toolchain is installed by rustup when building.

```sh
cargo install --path . --locked
herdr-snapshot
herdr-snapshot --session example --state /tmp/example-snapshot.json
herdr-snapshot --help
```

The default session is explicitly `default`, regardless of the calling pane's
inherited session. Session names accept 1–64 ASCII letters, digits, underscores
and hyphens. `--herdr PATH` selects another executable; `--timeout-ms MS` sets a
per-command timeout (default 5000 ms, range 1–30000).

The default snapshot path is
`$XDG_STATE_HOME/herdr-snapshot/<session>.json`, falling back to
`$HOME/.local/state/herdr-snapshot/<session>.json` on both supported systems.
Relative `XDG_STATE_HOME` is ignored. Use a separate state file per session and
observer; sharing one intentionally shares its comparison baseline.

| Exit | Meaning | stdout |
| --- | --- | --- |
| `0` | No change; or `--help` / `--version` | Empty during polling |
| `10` | Initial snapshot or observed change | One JSON diff followed by a newline |
| `2` | Argument, executable, protocol, storage or output error | Empty before output; interrupted stdout can be partial |

A successful first observation is a change even for an empty or unreachable
session. Errors before replacement preserve the previous snapshot. Diagnostics
contain fixed messages and an OS error category, never raw Herdr stderr, JSON
values or project paths.

## Signals and read boundary

Each reachable observation executes only these commands, with the selected
`--session` explicitly prepended:

```text
herdr --session default status --json
herdr --session default workspace list
herdr --session default tab list
herdr --session default pane list
```

`agent_status` preserves Herdr's `blocked`, `idle`, `done`, `working` and `unknown`
at workspace, tab and pane level. Pane records also contain the detected agent kind,
or `null` for an ordinary terminal. Unknown future statuses or agent kinds fail
parsing instead of silently appearing unchanged.

Herdr 0.9.5 exposes no separate question/input-wait or process-exit field in these
responses. `blocked` can mean a question or approval dialog. `idle` and `done` do
not prove all background work has finished; `unknown` is not a death signal.
A disappearing pane is reported as a removal, without guessing whether it was
closed, moved or its process exited. A process exit that Herdr does not expose
cannot be detected by this tool.

`status --json` reporting `server.running = false` produces `reachable: false`.
This is an observed session-unreachable signal, not an executable failure. The
last known entities are retained while unreachable to avoid inventing removals;
they are not live observations. Recovery changes reachability back to `true` and
compares the new topology. A missing executable, timeout, nonzero Herdr exit,
incompatible server or malformed response is exit `2`, without advancing state.
If the server disappears between commands, that attempt also returns `2`.

List reads are sequential, not a transactional Herdr snapshot. Duplicate IDs,
invalid identifiers and missing workspace/tab parents refuse the observation.
Other changes between reads may be visible on a later poll. There is no retry or
pane-content read. Each command and saved snapshot has an 8 MiB read limit;
oversized command output is checked during execution and before parsing.
Timeout cleanup kills and reaps the direct CLI child, not detached descendants of
a custom `--herdr` executable.

## Snapshot and diff

Only the session identifier, public topology IDs, agent kind and status are kept.
Labels, agent names, conversation titles, terminal text, prompts, working
directories, worktree paths, focus, scroll, revisions and sequence counters are
excluded. The fixtures under `tests/fixtures/` retain the response shape captured
from Herdr 0.9.5, with all free-form strings and paths emptied and only two
anonymous workspaces retained.

A snapshot has this shape:

```json
{
  "schema_version": 1,
  "session": "default",
  "reachable": true,
  "entities": [
    {"kind": "workspace", "workspace_id": "w1", "agent_status": "idle"},
    {"kind": "tab", "workspace_id": "w1", "tab_id": "w1:t1", "agent_status": "idle"},
    {"kind": "pane", "workspace_id": "w1", "tab_id": "w1:t1", "pane_id": "w1:p1", "agent": "codex", "agent_status": "idle"}
  ]
}
```

The file contains compact JSON with one trailing newline. Entities are sorted
lexicographically by workspace ID, then kind (`workspace`, `tab`, `pane`), then
entity ID. There is no timestamp. Equivalent observations produce identical bytes.

Diffs use the same ordering and entity records:

```json
{
  "schema_version": 1,
  "session": "default",
  "initial": false,
  "reachability": null,
  "added": [],
  "removed": [],
  "transitions": [
    {
      "before": {"kind": "pane", "workspace_id": "w1", "tab_id": "w1:t1", "pane_id": "w1:p1", "agent": "codex", "agent_status": "idle"},
      "after": {"kind": "pane", "workspace_id": "w1", "tab_id": "w1:t1", "pane_id": "w1:p1", "agent": "codex", "agent_status": "blocked"}
    }
  ]
}
```

`added` and `removed` hold complete entity records. `transitions` pairs the old
and new records for the same kind and ID, including agent-kind or tab changes.
`reachability` is `null` when unchanged, otherwise
`{"before": true, "after": false}` (or the reverse). On initialization, `initial`
is `true`, `before` is `null`, and all observed entities are additions.

## State and polling

The tool holds a nonblocking file lock across collection, comparison and save.
A second cooperating writer using the same state path returns `2`. Keep the
adjacent `.lock` file: deleting it while a writer runs defeats that coordination.
Use a trusted local directory; locking across aliases, symlinked directories or
network filesystems is not supported. Snapshot and lock leaf symlinks are refused.
New state directories use mode `0700`; new state and lock files use `0600`.

Changed snapshots are synced to a temporary file in the destination directory,
then atomically renamed over the previous file. Unchanged snapshots are left
untouched. This prevents partial JSON reads; it does not promise persistence of the
directory entry after sudden power loss. Corrupt snapshots, unsupported schema
versions and session mismatches return `2`. Move the state file aside deliberately
to initialize a new baseline.

The baseline is saved before stdout is written. A failed stdout write returns `2`
but the baseline has already advanced. A successful poll acknowledges observation,
not notification delivery; use a durable downstream queue if delivery must survive
consumer failures.

For a scheduled shell routine (including a shell using `set -e`):

```sh
status=0
herdr-snapshot > /tmp/herdr-diff.json || status=$?
case "$status" in
  0)  ;;
  10) supervisor-on-change < /tmp/herdr-diff.json ;;
  *)  exit "$status" ;;
esac
```

`supervisor-on-change` represents your consumer. Give each concurrent routine its
own output file. The state file contains the current baseline; stdout contains the
diff for that observation.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

Tests exercise parsing, content exclusion, deterministic bytes, diffs, process
failures/timeouts, CLI exit codes, locking and atomic replacement on a real local
filesystem. CLI integration tests substitute Herdr with a local executable and
never operate a live session. CI runs lint and Linux/macOS tests in parallel; the
`ci` job aggregates every result and is the check to require in branch protection.
No npm package or publication workflow is included. License: BSD-2-Clause.
