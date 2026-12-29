# Replay evidence and acceptance

UI replay captures are runner responsibilities. Gherkin does not need explicit
screenshot steps. Web captures the tested page, WinApp captures the tested
window, and TUI captures the real PTY viewport as SVG, PNG preview, and text.
CLI and API-only steps explicitly report `not_applicable` and retain execution
output and assertion events.

Existing runs under `.teshi/logs/replay-screenshots/` remain readable in place.
Teshi leaves their files unchanged. When both stores contain the same run ID,
the current store takes precedence.

Each execution creates a new UUID directory under
`.teshi/runs/<run-id>/`. `run.json` is the authoritative,
incrementally published record shared by CLI, desktop GPUI, and web GPUI.
`index.json` remains a compatibility index. Previous runs are never reused to
fill evidence gaps.

## Common contract

`teshi-core::replay_evidence` defines coverage and acceptance. The native
`teshi-replay-evidence` crate owns durable manifests, image validation, history,
and project-scoped artifact access. Backend adapters capture their own targets.

The schema version 2 snapshot exposes `test_status`, `acceptance_status`, and
`evidence` and `evidence_status`. Its compatibility `status` is the acceptance status. A passing test
with missing required evidence is `incomplete`, never an unqualified pass.
Failed assertions retain their original result even if capture also fails.
Historical manifests without an expected step plan remain inspectable with
unknown evidence completeness and unverified acceptance; they are not rewritten.

Coverage counts step executions: `required`, `saved`, `failed`,
`not_executed`, `missing`, and `not_applicable`. `required` equals the sum of
saved, failed, not executed, and missing. One image does not cover a Feature.
Invalid or missing image files are rejected when recording and reopening a run;
TUI coverage additionally requires its SVG and text companions.

Adapters publish `planned_step` before execution, then `start_step`, an
execution outcome, and `step_screenshot`. Events associate Feature, expanded
case/example, step, and `attempt` (default 1). Repeated business executions must
use a new attempt; capture retries must not repeat the business operation.
Capture failures retain the backend error, including codes such as
`executor_busy`, while later test steps remain executable.

Capture metadata includes source, timing, timestamp, file, and image dimensions.
The snapshot records the runner build separately from target identity. Native
launches record the executable content hash when available; unknown target
versions retain an explicit reason. Backend/client code may publish a
`target_identity` event with the application's actual version or deployment ID.

## Teardown and failure

Captures happen after each step, including a failed assertion, before session
cleanup. Explicit close/exit actions capture with `before_close` timing.
For clicks or keystrokes that close their target, set `capture_before: true` on
the confirmed binding's `primary` object, or on the TUI step binding. This is
runner metadata, not an additional Gherkin step.

A failed launch or disconnected session reports capture failure with its
original reason. Planned steps that never execute remain `not_executed`.
GPUI projects missing outcomes with `step_not_executed` or
`capture_outcome_not_recorded`; these rows do not fabricate an execution or an image. The writer finalizes
missing outcomes into the manifest when the run completes or is interrupted.

## External runners

For external command batches, the host appends normalized events to a temporary
`events.ndjson` journal before forwarding them. It checkpoints `run.json` and
`summary.json` after planning, on incoming events about once a second, and at
completion. If an append fails, the host switches to full snapshots for the
current and subsequent events. It keeps the journal until a snapshot succeeds.
The replay reader merges complete journal lines beyond the running snapshot.
If the writer dies, recovery keeps the recorded events, ignores a
partial last line and marks the run interrupted. The final snapshot is
self-contained and the host removes the journal after publishing it.

The NDJSON host retains stdout, stderr, assertion events, and the process exit
code in the same run. It supplies `meta.evidence_run_directory` so specialized
adapters write artifacts directly into that run instead of creating duplicates.
The TUI adapter also supports standalone execution with its own managed run.

External visual adapters must emit per-step capture outcomes correlated to the
planned case/step identity. `artifact` and `http_exchange` events may carry a
`step_id`; without one, Run Details treats the evidence as case-level and shows
it on every step. Artifact paths must resolve inside the run directory under
`.teshi/runs/<run>/`; the UI shows them relative to the
project root and refuses to open anything outside that root. Missing capture
integration leaves acceptance incomplete. Explicit `@cli`, `@logic`, `@unit`, or API-only cases (or
`meta.runner_mode=cli`) are nonvisual; arbitrary UI backends cannot opt out merely
because capture is unsupported. Chrome capture still requires an explicit
target and screenshot capability; the common layer does not select an unrelated
tab or bypass a lease.

The legacy engine protocol receives `screenshot_policy=required` and a managed
`screenshot_dir`. Each `STEP_EXECUTED` must report a fresh `screenshot_path`.
Steps marked `capture_before` must additionally confirm
`capture_timing=before_close`. A returned frame with unconfirmed teardown timing
is retained for inspection but fails evidence acceptance.

Engine attempt IDs default to 1 for older adapters. Report each business retry
with its own `attempt`; reporting self-healing without the corresponding
attempt evidence explicitly fails evidence acceptance.
