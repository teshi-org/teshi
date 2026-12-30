# Runner routing and protocol v1

Teshi does not execute steps itself for most projects. A **runner** executes
scenarios and reports results as NDJSON events. One project can use several
runners (for example the built-in API dispatch for `@api`, the TUI runner for
`@tui`, and a project-specific `behave` adapter or the [pytest adapter](../python/teshi-pytest/README.md) for the rest).

This document is the contract for `teshi run`, the TUI `r` key and the agent
`run_tests` tool.

## Routing: `[[runners]]` in `teshi.toml`

```toml
[[runners]]
name = "api"
builtin = "dispatch"
[runners.match]
tags = ["@api"]

[[runners]]
name = "backend"
cmd = "python"
args = ["-m", "my_runner"]
cwd = "."                       # relative to the project root
env = { PYTHONUTF8 = "1" }
[runners.match]
paths = ["features/backend/**/*.feature"]
```

Each rule has a unique `name` and exactly one executor:

| Field | Meaning |
|-------|---------|
| `builtin = "dispatch"` | In-process API/mixed dispatch (`[API]` steps and Jinja templates) |
| `builtin = "tui"` | The packaged `teshi-tui-runner` for `.tui.json` sidecars (`TESHI_TUI_RUNNER` overrides its path) |
| `builtin = "browser"` | `teshi browser replay` of confirmed web bindings, one process per scenario |
| `builtin = "winapp"` | `teshi winapp replay` of confirmed Windows UI bindings, one process per scenario |
| `builtin = "manual"` | Nothing runs; each scenario is reported as `case_skipped` with reason `manual verification required`, so manual scenarios have an owner without counting as passed or failed |
| `cmd` (+ `args`, `cwd`, `env`) | An external process that speaks protocol v1 |

A relative `cmd` that contains a path separator (`target/debug/my-runner`) is
resolved against the project root; a bare name (`python`) is looked up on
`PATH`. On Windows `.exe` is implied. `cwd` is relative to the project root.
Teshi exports `TESHI_BIN` (its own executable) to external runners unless the
environment or the rule's `env` already sets it, so runners that drive Teshi
test the binary that started them.

`[runners.match]` must declare `tags`, `paths`, or both; when both are set a
scenario must satisfy both. Use `paths = ["**"]` to match everything.

- **Tags** are compared against the scenario's effective tags (Feature tags
  plus scenario tags), case-insensitively and with or without the leading `@`.
  Any listed tag matches.
- **Paths** are glob patterns with `/` separators, relative to the project
  root. `*` never crosses a `/`; `**` matches any number of directories,
  including none (`**/*.feature` matches `sample.feature`).
- **`exclude_tags` / `exclude_paths`** disqualify a scenario that would
  otherwise match. They let a broad rule (`tags = ["@cli"]`) step aside for a
  narrower one (`tags = ["@validation-e2e"]`) so each scenario keeps exactly
  one owner. There is no rule priority.

### Browser and WinApp executors

The `browser` and `winapp` builtins replay confirmed bindings scenario by
scenario and report step events and one result per scenario. Target
availability is checked before any step runs, and an unavailable target is
reported as **blocked**, never as a failure:

| Category | Browser | WinApp |
|----------|---------|--------|
| `target_unconfigured` | No `.teshi/cdp-endpoint.json` for the project | — |
| `target_unavailable` | Endpoint unreachable or page snapshot fails (`teshi browser doctor`) | WinApp service cannot start, or no window is attached |
| `platform_unsupported` | — | Not running on Windows |
| `replay_plan_incomplete` | — | Selected steps lack confirmed bindings or have other replay coverage gaps |
| `replay_plan_unavailable` | — | The selected replay plan could not be loaded |

Once steps run, any error is a failure. Each scenario keeps its own replay
evidence run under `.teshi/runs/`.

### Project root

Relative paths given to `teshi run` are rooted at the working directory. For an
absolute path, the project is the nearest ancestor containing `teshi.toml` or
a `.teshi` directory; the search stops at the user's home directory, so a
stray `~/.teshi` never captures Features below it.

### Every scenario routes to at most one runner (subset mode vs `--strict`)

Before anything starts, every selected scenario is resolved. Ambiguous matches
(more than one rule), unreadable scenarios, or a selection where **zero**
scenarios match any rule reject the whole run with a list of offending
scenarios. Nothing is guessed, and there is no fallback runner.

When a selection mixes matched scenarios and unmatched scenarios:

- **Default (runnable-subset mode)** — `teshi run` and interactive Explore runs
  execute every matched batch and report unmatched scenarios as `unmapped`
  (`case_unmapped` events in NDJSON, `UNMAPPED` lines under `--progress`,
  `status: "unmapped"` in `--report`, and `NOT STARTED` in Explore Run Details).
- **Strict mode (`teshi run --strict`)** — rejects the whole run before starting
  if any selected scenario is unmatched (recommended for CI gates).

Use `teshi run --explain` (or `--explain --json`) to print the decision for each
scenario without executing anything.

Matched scenarios are grouped into one batch per rule, in order of first
appearance, and the batches run sequentially. The combined stream has one
`start_run`, one aggregated `end_run` and every case receives a terminal
event: a case its runner never reported is failed, and cases left behind by a
cancellation are skipped.

### External batches and concurrency

A single external rule receives its entire `cases` array in one process, even
when the selection spans different Features. Reuse expensive setup within the
batch. The [pytest runner](../python/teshi-pytest/README.md) uses one pytest
invocation and supports optional parallel execution via pytest-xdist.

A runner may execute independent cases concurrently. Serialize complete NDJSON
lines on stdout, preserve event order within each step, include the owning
`case_id` on each step and emit exactly one terminal event per case after
teardown. The host correlates interleaved events by case and step identity.
Emit `end_run` after all workers have finished.

### Removed configuration

The following are rejected with a migration message instead of being
translated:

- the `[runner]` section of `teshi.toml`
- `TESHI_RUNNER_CMD`, `TESHI_RUNNER_ARGS`, `TESHI_RUNNER_CWD`
- implicit selection of the TUI runner from `.tui.json` sidecars, implicit
  dispatch of `@api` scenarios, Python engine auto-detection and daemon hand-off

`--runner-cmd` (with `--runner-arg`, `--runner-cwd`) still exists for ad-hoc
runs: it sends every selected scenario to one external v1 runner and ignores
`[[runners]]`.

In the TUI a migration or rule error is shown when a run is requested, so a
project with an old configuration still opens. A `teshi.toml` that cannot be
read or parsed still blocks opening the project.

## Protocol v1

### Request

Teshi writes one JSON line to the runner's stdin:

```json
{"command":"run","protocol_version":1,"cases":[{"id":"f0:s1","feature_path":"/abs/login.feature","scenario":"Successful login","line_number":12,"until_line":15}],"meta":{"project_root":"/abs","runner_name":"backend","evidence_run_directory":"/abs/.teshi/runs/<run>"}}
```

`case.id` is opaque; echo it back unchanged.

### Handshake

The first protocol event on stdout **must** be `start_run` with the protocol
version and the optional event families the runner will emit:

```json
{"type":"start_run","total":1,"protocol_version":1,"capabilities":["steps","artifacts"]}
```

| Capability | Unlocks |
|------------|---------|
| `steps` | `start_step`, `end_step` |
| `artifacts` | `artifact` |
| `blocked` | `case_blocked` |
| `http_exchange` | `http_exchange` |
| `metrics` | `metric` |
| `evidence` | `evidence` |

Unknown capability names are ignored. A runner without optional events
declares `"capabilities": []`.

Only stdout lines that are JSON objects with a string `type` are protocol
events. Other lines are kept in `stdout.ndjson` as diagnostics.

A run is rejected as a **protocol violation** when:

- the first protocol event is not `start_run`,
- `protocol_version` is missing or not `1`,
- `capabilities` is missing,
- an event from an undeclared family is emitted, or
- an `evidence` event fails the validation rules below.

On a violation Teshi records a `protocol_error`, stops the runner process tree
and ignores its remaining output. A runner that exits without any handshake is
reported the same way.

### Events

```json
{"type":"start_case","case_id":"f0:s1","name":"Successful login"}
{"type":"start_step","case_id":"f0:s1","step_id":"f0:s1:L13","text":"I log in"}
{"type":"end_step","case_id":"f0:s1","step_id":"f0:s1:L13","status":"passed"}
{"type":"artifact","case_id":"f0:s1","step_id":"f0:s1:L13","kind":"screenshot","path":"/abs/.teshi/runs/<run>/after-login.png"}
{"type":"metric","case_id":"f0:s1","step_id":"f0:s1:L13","name":"realized_containers","value":36,"unit":"cards","expected":"<= 48","passed":true}
{"type":"http_exchange","exchange_id":"e1","case_id":"f0:s1","step_id":"f0:s1:L14","template":"login.json.j2","method":"POST","url":"https://example.test/login","status":200}
{"type":"case_passed","case_id":"f0:s1","duration_ms":1234}
{"type":"case_failed","case_id":"f0:s2","duration_ms":567,"error":{"message":"Assertion failed","stack":"...","attachments":[{"kind":"screenshot","path":"/abs/a.png","step_id":"f0:s2:L9"}]}}
{"type":"case_skipped","case_id":"f0:s3","reason":"Not implemented"}
{"type":"case_blocked","case_id":"f0:s4","reason":"browser session unavailable","category":"target_unavailable"}
{"type":"log","case_id":"f0:s1","message":"..."}
{"type":"end_run","passed":1,"failed":1,"skipped":1,"blocked":1}
```

### Evidence correlation

`evidence`, `artifact`, `metric`, `log`, and `http_exchange` accept an optional `step_id`. When it
is absent, the evidence belongs to the case: Explore Run Details shows it on
every step of that case. When it is present, the row is shown only on the
matching step. `case_failed.error.attachments[]` accepts the same optional
`step_id`.

For each `http_exchange`, provide a unique `exchange_id` and the matching
`case_id`. Run Details displays `method`, `url`, `status`, `duration_ms`,
`request_headers`, `request_body`, `response_headers`, `response_body`,
`asserts`, `extract` and `template` when supplied. Header maps are JSON objects.
An assertion may include `expected` and `actual` alongside `name`, `passed`
and a legacy `value`. Teshi displays that value separately, since it can
represent the result of evaluating an expression.

External runners must mask sensitive data **before** writing any events,
logs or artifacts. Raw process output is recorded. The `redacted` flag describes
the supplied data and does not apply masking. The TUI includes only HTTP
summaries explicitly marked `redacted: true` in failure context for AI. Headers
and bodies stay out of that summary.

`metric` requires `name` and `value`; `unit`, `expected` (alias `threshold`),
and `passed` (`true`/`false`) are optional. Metrics appear in `--progress`,
`--report`, and the `Metrics` tab of Explore Run Details.

Artifact paths may be absolute or relative to the project root, but the UI
opens them only when they resolve under
`.teshi/runs/<run>/`. Run Details displays them relative to
the project root.

### Structured evidence for external programs

Declare the optional `evidence` capability in the v1 handshake. Each event
describes one operation. A new `kind` creates a filter in TUI Run Details.
Sections use built-in renderers. The Explore pane shows each operation as a
foldable card with failed checks first. For a CLI operation use `kind: "cli"`,
a `Command` section in `code` or `text` format, and a `key_value` section with
an integer `exit_code` (or `exit`). Name output sections `stdout` and `stderr`.
The card displays the exit code as reported, including expected nonzero exits.

Put checks in an `assertions` section of the operation, or send them later as
a separate evidence record with `parent_id` set to the operation's `id`.
The reference must resolve to a single top-level operation in the same case
and run. Explore shows the whole card on the steps of the operation and its
checks. Missing or ambiguous references leave the checks independent.
The original records, their step IDs and their order remain in the run report.

```json
{"type":"evidence","id":"cmd-1","case_id":"f0:s1","step_id":"f0:s1:L13","kind":"cli","title":"Collect records","duration_ms":27,"redacted":true,"sections":[{"title":"Exit","format":"assertions","data":[{"name":"exit code","passed":true,"expected":0,"actual":0}]},{"title":"Output","format":"json","source":{"type":"file","path":"payloads/records.json","size_bytes":23}}]}
```

- Supply a stable `id`, `case_id`, `kind`, `title`, `redacted: true` and 1–64
  sections. Optional fields include `step_id`, `summary`, `duration_ms` and
  `status`. Use single-line, nonempty labels of up to 512 UTF-8 bytes
  (64 bytes for `kind`). Use the same step ID as the corresponding step events.
- Each section requires a `title`, a `format` and exactly one of `data` or
  `source`. Public inline data stays in the manifest and CLI report.
- A `failed` or `error` status or a failed inline metric or assertion marks
  the row failed. Continue to emit step and case outcomes. Teshi never reads a
  file to infer a test result.
- Mask secrets before writing stdout, stderr or any file. The marker is the
  producer's declaration. Invalid evidence triggers a protocol error and is
  replaced by a placeholder in the stdout archive. A runner can still leak
  secrets through diagnostic output or an incorrectly marked payload.

| Format | Value |
| --- | --- |
| `text`, `code` | String, or UTF-8 file content |
| `json` | Any JSON value |
| `key_value` | JSON object |
| `assertions` | Array of checks with `name`, boolean `passed` and optional `expected`, `actual`, `value` |
| `metric` | Object with the same fields as a metric event |
| `image`, `file` | File reference only |
| Other | Plain string or formatted JSON for inline values, plain UTF-8 for files |

Write public files under `meta.evidence_run_directory` before emitting the
event. Use `source.type = "file"` with a slash-separated path under
`payloads/`, `images/`, `logs/` or `files/`. The optional `size_bytes`
is a display hint. Absolute paths, traversal and links outside the run are
forbidden. The host owns the run ID and ignores nested `run_evidence` markers. The TUI reads text sections on demand
up to 8 MiB and offers `o` for image sections. Generic files remain references.
GPUI shows inline sections and reference metadata. AI failure context uses
redacted titles and failed inline assertion comparisons, never file contents.

See [the command runner](../demo/runner-evidence/README.md) for a runnable
example. The CLI includes the owning project-relative `directory` on each
record in `cases[].evidence` in the JSON report.

### Blocked

`case_blocked` means the scenario could not be judged because a prerequisite
was missing, such as a target window, credentials, or confirmed replay
bindings. `category` gives the machine-readable reason.

## `teshi run` output

`teshi run` prints the merged stream of all batches as protocol v1 NDJSON on
stdout, so its output can itself be consumed as a v1 runner stream:

- it opens with one `start_run` declaring every capability,
- runner events are forwarded, including runner-specific events Teshi does not
  interpret (for example `end_example`),
- it closes with one aggregated `end_run`, then `runner_exit`
  (`{"type":"runner_exit","success":false}`) or `runner_error`
  (`{"type":"runner_error","message":"..."}`) when a runner failed to run or
  violated the protocol.

Runner stderr is forwarded as `log` events. Teshi's own errors go to stderr.
Use `--progress` for readable progress and outcomes on stdout. Use `--report PATH`
to retain case and step results and attachment paths. If routing is rejected,
the report records `not_started` and gives the reason for each selected case.

Exit codes:

| Exit code | Meaning |
|-----------|---------|
| `0` | Every scenario passed |
| `1` | A scenario failed, a runner errored, or the run did not complete |
| `3` | No failures, but at least one scenario was blocked |

## Evidence

Each external batch writes its own run under
`.teshi/runs/<run>/` with `stdout.ndjson`, `stderr.txt`
and the recorded events, including `runner_handshake` and any
`protocol_error`. Generic external `cmd` runners speaking protocol v1 do not
require per-step `step_screenshot` captures to pass acceptance; visual replay
completeness applies only to visual replay builtins (`browser`, `winapp`,
`tui`). See [replay-evidence.md](replay-evidence.md).
