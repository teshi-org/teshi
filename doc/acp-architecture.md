# ACP Client architecture

ACP support is separate from Teshi's native LLM backend.

```text
                  Teshi Workflow
                        │
                  Agent Backend
                  /           \
                 /             \
        Native Backend      ACP Backend
             │                  │
         teshi-engine       teshi-acp
             │                  │
         LLM Provider       ACP stdio
                                │
                          External Agent
                                │
                             Cursor
```

## Native Agent vs ACP Agent

The native backend keeps using `teshi-engine` and its OpenAI/Anthropic-compatible LLM transport plus Teshi tool calls. ACP is not an LLM provider and is not implemented in `llm.rs`.

`teshi-acp` launches an external ACP agent such as Cursor CLI (`agent acp`). That external agent owns its reasoning and tool loop. Teshi acts as the ACP client: it initializes, negotiates capabilities, creates sessions, sends prompts, receives `session/update` events, answers permission requests, and shuts the process down.

## What lives where

- `teshi-acp`: JSON-RPC line framing, request correlation, stdio process launching, Cursor command defaults, permission policy, lifecycle state, ACP Registry parsing/fetching.
- `teshi-agent`: generic product concepts such as `ApprovalMode`, generation stages, and backend taxonomy (`Native` vs `Acp`).
- `teshi-engine`: native LLM transport remains unchanged.
- UI/frontends: choose a backend and render connection/auth/streaming/permission/error states without blocking their event loop.

## Lifecycle

```text
Created -> Starting -> Initialized -> Authenticated -> Ready -> ShuttingDown -> Exited
```

Invalid transitions return typed errors. Process exit fails pending requests so callers are not stranded.

## Permission flow

ACP `session/request_permission` is mapped to Teshi approval policy:

- Manual: forwarded to a host/UI callback.
- Auto: chooses the least-permissive supplied allow option, preferring allow-once.
- Bypass: chooses the broad supplied allow option, preferring allow-always.

In Manual mode the TUI offers Allow once, Remember (`w`), and Reject. Remembered grants live in `<app_data>/approvals.json`, scoped to a workspace or standalone folder, and later prompts in that scope are auto-answered with the least-permissive allowing option. `teshi approval list|clear` inspects or forgets those grants. Grants do not change the in-process Manual/Auto/Bypass policy.

Teshi never fabricates an option. If no safe allowing option exists, it rejects with a protocol error. These ACP permissions are independent from Teshi's human test-point review gate.

## Turn cancellation

Cancelling a turn (Esc in the AI tab, after the "Interrupt the current run?"
confirmation) ends that turn, not the conversation:

1. The backend sends `WorkerCommand::Cancel`; the worker notifies the agent with
   `session/cancel` and answers any pending `session/request_permission` as
   `cancelled`.
2. The worker keeps the ACP process and session, keeps polling the turn until the
   agent reports `stopReason: cancelled`, and drops the chunks that the stopped
   turn still emits.
3. A prompt sent while the cancelled turn is draining is deferred and then run in
   the same session, so the agent keeps its context. A newer immediate prompt
   sent before `cancel_ack` supersedes the previously parked deferred prompt, and
   an explicit cancel while draining clears any parked deferred prompt.

### Immediate send (`SendImmediately`) over ACP 1.0

ACP 1.0 has no dedicated mid-turn immediate-send RPC, so Teshi implements
immediate send (`Alt+Enter` / `Ctrl+Enter` / `Ctrl+Shift+Enter` in the TUI) on
top of turn cancellation:

1. Preflight validation (such as image attachment checks) runs before cancelling
   so invalid input never interrupts live work.
2. Automatic queue draining is paused (`queue_ready = false`) so existing queued
   messages do not jump ahead during the cancel-to-send transition.
3. In daemon mode, the client sends one atomic `DaemonCommand::SendPrompt` with
   `interrupt: true` (or `DaemonCommand::SendQueuedPromptNow` when fast-tracking
   the front queued item), so cancellation and submission cannot be interleaved by
   another client.
4. The runtime sends `session/cancel`, drains the active `session/prompt` until
   `stopReason: cancelled`, and then dispatches the deferred new `session/prompt`
   in the same ACP session while preserving partial output from the interrupted
   turn.

The connection is torn down only for a real transport failure, a project switch,
`/new`, an explicit stop, or an agent that does not acknowledge the cancel within
the cancel budget. When a conversation checkpoint includes an ACP `sessionId`,
the next process prefers `session/resume`, then `session/load`, so the agent
keeps its remote context while Teshi keeps showing its own transcript. Only when
restore is unavailable or fails does the first prompt fall back to re-seeding
the saved transcript as `[Restored conversation history]`.

## Registry role

Teshi parses the official ACP Registry for discovery, metadata (`version`, `distribution`), platform resolution, and managed installation into `<app_data>/acp/packages/<id>`.

## ACP Runtime Manager

Each configured `AcpAgentProfile` can be backed by a **System Runtime** (a user-installed CLI on the host, such as `agy acp` for `antigravity-acp`) and/or a **Managed Runtime** (installed by Teshi from the ACP Registry).

### Runtime modes

- `Auto` (default for newly installed profiles): before creating a new session, probes the System Runtime (with cached compatibility results) and prefers it when its executable exists and passes ACP `initialize` compatibility; otherwise falls back to the Managed Runtime.
- `System`: requires the host System Runtime; fails explicitly if unavailable.
- `Managed`: forces the Teshi-managed package.
- **Legacy migration**: existing `installed.json` entries without an explicit `runtime_mode` default to `Managed` on load so upgrades preserve prior launch behavior.

### Safety and session isolation boundaries

- Runtime selection and startup-failure fallback happen **only before session creation**, never mid-session or mid-turn.
- Fallback never masks authentication failures, permission denials, hook refusals, or security policy blocks.
- Managed package updates (Phase 2) use per-version directories (`versions/<ver>/`) + atomic profile reference switching so `update` and `rollback` never overwrite running binaries on Windows.
- `teshi acp doctor` (Phase 3) separates diagnostics into five layers (L1 Discovery, L2 Protocol, L3 Authentication, L4 Session `--deep`, L5 Tool Execution `--deep`) with agent-specific diagnostics isolated under `teshi-acp::diagnostics`, and never mutates user hook configs.

## Custom ACP configuration

Custom and Registry-installed agents share one user-level JSON file:

```text
<local-data-dir>/teshi/acp/installed.json
```

Run `teshi acp config-path` to print the exact absolute path on the current platform. Manage custom entries without editing JSON by hand:

```text
teshi acp list
teshi acp show codex --json
teshi acp add codex --program codex-acp --name "Codex" --arg acp
teshi acp add company-agent --program company-acp --arg --stdio --env API_KEY=COMPANY_ACP_KEY
teshi acp remove company-agent
```

`--arg` is repeatable and passes each value directly to the process; Teshi does not invoke a shell. `--env CHILD=SOURCE` records an environment-variable reference, and `--env NAME` is shorthand for `NAME=NAME`. Teshi reads the source variable only when it starts that agent. List, show, and the configuration file contain the source variable name, never its resolved value.

The configuration file is an array of definitions and may also be edited directly:

```json
[
  {
    "id": "company-agent",
    "name": "Company Agent",
    "program": "C:\\Tools\\company-acp.exe",
    "args": ["--stdio"],
    "env_from": {
      "API_KEY": "COMPANY_ACP_KEY"
    }
  }
]
```

IDs contain only ASCII letters, numbers, `-`, and `_`. IDs must be unique; names and programs must be non-empty. Invalid manual edits fail closed and are not partially loaded or rewritten. The legacy `env` object remains readable for Registry packages and existing records, but custom credentials should use `env_from` so secret values stay outside this file.

Adding an existing ID replaces that definition. Configuration does not select an agent globally: use `/agent` in the TUI to select one for the current conversation.

## Interactive session settings

Selecting an installed ACP agent connects and discovers its settings before the
first prompt. The TUI shows clickable controls beside the composer. Use
`/settings` or `Ctrl+,` to open all settings; `More` retains access on narrow
terminals. In the picker, Up/Down select, Enter confirms, Left returns to the
settings list, and Escape closes. The footer also provides Agent and Approvals
actions (`a` and `p`).

Settings are advertised by the agent: models, modes, reasoning effort, speed,
and additional categories are not hard-coded. Select options can be grouped;
boolean options show On/Off. Unknown option types remain visible as unsupported.
Modern `configOptions` take precedence over legacy modes/models per category.
Legacy controls use `session/set_mode` or `session/set_model`.

The runtime owns a configuration snapshot per conversation. Mutations are
serialized, reject stale selections, and retain the last confirmed values until
the agent responds. Complete option lists replace prior choices, including
reasoning options changed by a model selection. Idle `session/update`
notifications refresh controls. A timed-out mutation requires reconnection to
discover confirmed values. Settings are not persisted by Teshi.

Agent modes and Teshi approvals are independent. Approvals control Teshi's
responses to tool permission requests, not the external agent's sandbox.
In ACP conversations, `/approval` (also `/approve` or `/app`) opens the agent's
advertised approval/permission settings, falling back to advertised session modes.
Changes use `session/set_config_option`, or `session/set_mode` for legacy modes,
on the current session. If no such settings exist, the picker explains that the
capability is unavailable. Agent rejection retains the last confirmed value.
Use `/approval local` or the approval badge for Teshi's Manual/Auto/Bypass policy;
in native conversations `/approval` still opens that local policy picker.
Changing approvals updates future requests; an already pending request still
requires an explicit answer. `TESHI_ACP_PERMISSION_POLICY=auto` overrides the
user selection and the badge displays the effective policy. Test-point review
gates remain independent. Settings cannot be changed during an active turn.

For a live smoke test using the same runtime as the TUI, run
`cargo run -p teshi-agent-runtime --example acp-settings -- <program> <args...>`.
It uses an isolated temporary project, discovers settings, changes supported
model/effort values on the same session, restores the original model, and checks
a bounded text-only prompt. This invokes the configured provider.

## ACP vs MCP

ACP is Agent-to-Client integration: Teshi connects to an external agent. MCP is Agent-to-Tool integration: an agent connects to external tools. They are intentionally not conflated.

### Live Teshi tools in ACP conversations

The TUI supplies a `teshi-authoring` STDIO MCP server in each ACP
`session/new` request. This server exposes the selected profile's built-in
Teshi tools, including requirement inspection, `submit_requirements`,
`propose_test_points`, `generate_plan`, and Feature editing and validation.
An external agent may prefix these names with the MCP server name.

Calls return to the owning live TUI through an authenticated loopback bridge;
the existing AgentHost executes them on the UI thread. Under the default Strict
review policy, test points appear in the Test Points tab and require human
review followed by Continue; Auto/Bypass file permissions do not grant that
review. Under the user-authorized Direct (no-review) policy the generation goes
straight to planning/writing and `propose_test_points` is not used. Manual file
edits keep their MCP response pending until acceptance or rejection. Accepted
scenario edits remain in editor buffers until the user saves, matching native
editing; validation checks those buffers. Cancelled or disconnected pending edits
cannot be accepted. Replacing or stopping the backend closes its bridge.
If a manual acceptance fails, its MCP caller receives the error and the failed
approval is cleared. The STDIO proxy continues reading while calls wait;
MCP cancellation closes the matching host connection, and STDIN EOF closes all
pending connections. Selecting an Agent Profile reconnects ACP with that
profile's permitted tools so the agent rediscovers additions and removals.
The saved transcript is included on the first prompt of the new connection.

The internal proxy uses the currently running Teshi executable, requires no
global agent MCP configuration, and keeps its ephemeral token in the MCP
child environment. It does not expose the bridge outside loopback.
Restart an older Teshi binary and create a new ACP connection to use this path.

Run the isolated provider interoperability probe with:

```text
cargo run -p teshi-agent-runtime --example acp-authoring-probe -- <installed-agent-id> <new-teshi-executable>
```

This invokes the real provider and verifies two calls through the actual
STDIO MCP proxy. Its host is non-writing; it does not establish visual TUI
acceptance. Deterministic TUI tests separately exercise persistence, review,
planning, editing, validation, saving, and file approval through the live host.
