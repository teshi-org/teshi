# Persistent User-Level Agent Daemon

## Goal

Allow Teshi to run a persistent, user-level background daemon that owns all live
agent runtimes (ACP processes and Native LLM turns) and session persistence so
that:

- Multiple `teshi` TUI windows can run concurrently without conflicting on
  `sessions/*.json`, `global-sidebar.json`, or remote ACP sessions.
- External ACP agents (Cursor, Codex, CodeBuddy, Antigravity, etc.) and Native
  LLM turns keep running in the background after any or all TUI windows close.
- Any newly opened or existing TUI window can attach and take over at any time
  with full live mirror sync of streaming output, queued prompts, ACP settings,
  and pending permission approvals.

## Finalized Design Decisions

1. **User-level global daemon**: A single per-user daemon manages all projects
   and workspaces, matching Teshi's already-global `GlobalSidebarState` and
   `sessions/*.json` storage. It coexists with the existing project-level
   `teshi web` daemon for now, with a clean path to unify web/desktop clients
   later.
2. **Multi-client live mirror sync**: Multiple TUI windows may view and interact
   with the same conversation simultaneously (similar to `tmux` multi-attach).
   Streaming deltas, status changes, queue updates, ACP controls, and permission
   resolutions broadcast in real time to all connected clients.
3. **Background permission parking & host tools**:
   - Manual ACP `session/request_permission` requests park in the daemon until
     answered by any connected TUI, surfaced via sidebar/status alerts.
   - External ACP built-in tools run 100% autonomously with zero TUIs attached.
   - Teshi host tools (`teshi-authoring` MCP bridge and Native tool calls) roll
     out in two phases: client-relayed execution (with `WaitingForClient`
     parking when detached) in Phase 1, followed by headless daemon-side tool
     execution in Phase 2.
4. **Unified runtime ownership (ACP + Native)**: The daemon hosts the entire
   `AgentBackendRuntime` (both `Acp` and `Native`), the shared
   `AcpConnectionPool`, queued follow-up drafts, automatic title generation, and
   all session/sidebar disk writes.
5. **Auto-start, never auto-exit**: Launching the `teshi` TUI automatically
   ensures the user-level daemon is running. The daemon has no idle shutdown
   timer and exits only on explicit `teshi daemon stop` (or `teshi update`).
   A `--standalone` flag (and `TESHI_STANDALONE=1`) remains available for
   isolated tests and debugging.
6. **Simple `Ctrl+Q` UI detach**: Pressing `Ctrl+Q` / `:q` keeps a simple
   two-button confirmation (`[Yes]` / `[No]` or `[Exit UI]` / `[Cancel]`) that
   detaches and closes only the TUI window without stopping the daemon. Copy
   explicitly clarifies that background agents keep running and can be resumed
   anytime. Stopping the daemon is intentionally CLI-only (`teshi daemon stop`)
   so one window cannot accidentally terminate agents used by another window.
7. **CLI surface (`teshi daemon` defaults to global)**:
   - `teshi daemon start | stop [--force] | status | restart | logs` operates on
     the user-level global daemon by default.
   - `teshi daemon --project <PATH> start | stop [--force]` targets the legacy
     project-level web daemon (`.teshi/daemon.json`). Existing project-daemon
     integration tests are updated to pass `--project`.
8. **Closing a running session tab**: Attempting to close a sidebar tab whose
   session is actively running or awaiting approval displays an explicit
   confirmation dialog warning that closing will interrupt/stop the active turn.

---

## System Topology & Crate Boundaries

```text
apps/teshi-cli (single `teshi` binary)
 ├── `--agent-daemon-internal` ──► crates/teshi-agent-daemon (server)
 ├── `--daemon-internal`       ──► apps/teshi-daemon (legacy project web daemon)
 ├── `teshi daemon ...`        ──► CLI management (global default, --project legacy)
 └── default (TUI)             ──► crates/teshi-tui (thin UI + DaemonClient)
```

### New Crate: `crates/teshi-agent-daemon`

- Depends on: `teshi-acp`, `teshi-agent`, `teshi-agent-runtime`, `teshi-core`,
  `teshi-engine`, `teshi-update`, `axum`, `tokio-tungstenite`, `reqwest`.
- `crates/teshi-tui` depends on `crates/teshi-agent-daemon` for protocol types,
  manifest discovery, auto-spawn helper, and `DaemonClient`.
- `apps/teshi-cli` depends on `crates/teshi-agent-daemon` for the
  `--agent-daemon-internal` entrypoint.
- Zero circular dependencies; `apps/teshi-daemon` (web) and `apps/teshi-desktop`
  can connect as clients later using the same crate.

### Shared Model Extraction

Move conversation persistence and shared metadata out of `crates/teshi-tui` into
`crates/teshi-agent-runtime` (or `crates/teshi-agent-daemon::store`) so both the
daemon and TUI use one canonical type set without duplicating serialization:

- `Session`, `PendingAcpWorkspaceTab`, `GlobalSidebarState`,
  `SidebarWorkspaceState` (currently in `crates/teshi-tui/src/session.rs`)
- ACP preference path helpers (`model-preferences`, `session-options`,
  `approval-preferences`) and installed-agent resolution helpers
- Automatic title generation job (`chat_title.rs`)

---

## Process Discovery, Locking, Security & Lifecycle

### State Directory & Files

Default path: `<app_data>/teshi/agent-daemon/` (overridable via
`TESHI_AGENT_DAEMON_DIR` for deterministic, isolated tests).

| File | Purpose |
| :--- | :--- |
| `daemon.json` | Atomically written manifest: `pid`, `port`, `started`, `process_start`, `token`, `protocol_version`, `build_identity`. Written with owner-only permissions (`0600` on Unix; private user directory on Windows). |
| `daemon.lock` | Advisory exclusive lock held during daemon spawn/bootstrap to prevent concurrent TUI startups from racing and launching duplicate daemons. |
| `daemon.log` | Daemon `tracing` log output (rotated/bounded so long-lived daemons do not grow unbounded). |

### Auto-Start Sequence (`ensure_agent_daemon`)

1. Read `daemon.json`. If present, verify:
   - OS process identity matches (`teshi_update::processes::inspect(pid)` matches
     `process_start` and executable image), preventing PID-reuse false positives.
   - Loopback `GET http://127.0.0.1:{port}/api/v1/health` succeeds with
     `Authorization: Bearer <token>`.
   - If healthy, return endpoint + compatibility info.
   - If dead/stale, remove manifest only if it still matches
     (`remove_manifest_if_matches`).
2. Acquire exclusive `daemon.lock` and re-check `daemon.json` (double-checked
   locking so a second TUI waiting on the lock immediately reuses the daemon
   spawned by the first).
3. Spawn detached background process:
   `teshi --agent-daemon-internal --state-dir <dir>`
   - **Unix (Linux/macOS)**: `setsid()` in `pre_exec`, stdio redirected to
     `/dev/null` (daemon initializes file logging internally) so closing the
     parent terminal or sending `SIGHUP`/`SIGINT` never terminates the daemon.
   - **Windows**: Detached hidden process spawn reusing the non-blocking pattern
     in `crates/teshi-engine/src/daemon.rs` (`CREATE_NO_WINDOW` / detached
     launch without console attachment).
4. Child binds `127.0.0.1:0` (OS-selected free loopback port), generates a
   256-bit random bearer token (`getrandom`), registers with
   `teshi_update::processes::register_daemon(port, None)`, and atomically writes
   `daemon.json`.
5. Caller polls until `daemon.json` is live and `/api/v1/health` returns `200`,
   then releases `daemon.lock`.

### Shutdown & Version Compatibility

- **No idle watchdog**: The daemon stays alive across zero connected clients
  indefinitely.
- **Graceful shutdown** (`POST /api/v1/shutdown` or `SIGTERM`/`SIGINT`):
  1. Broadcasts `DaemonShuttingDown` to connected clients.
  2. Flushes all dirty sessions and `global-sidebar.json` to disk.
  3. Requests graceful shutdown of every `AgentBackendRuntime` and the shared
     `AcpConnectionPool` (bounded grace period, then `ProcessTree::terminate`).
  4. Removes `daemon.json` if it still matches this instance.
- **Upgrade coordination**: Registration via `teshi_update::processes` ensures
  `teshi update` discovers and cleanly stops the daemon before replacing
  binaries.
- **Version mismatch handling**:
  - Incompatible `protocol_version`: TUI refuses connection with an actionable
    error telling the user to run `teshi daemon restart`.
  - Compatible `protocol_version` with different `build_identity`: TUI connects
    normally and displays a non-intrusive status notice (`Daemon running older
    build; run 'teshi daemon restart' when idle`) without killing live ACP work.

---

## State Ownership Matrix (SSOT vs Local View)

| Domain | User Daemon (Authoritative SSOT) | TUI Client (Per-Window Local State) |
| :--- | :--- | :--- |
| **Conversations & Sidebar** | `IndexMap<SessionId, ManagedSession>`, sidebar order, `settled`, `collapsed_groups`, `sessions/*.json`, `global-sidebar.json` | Local mirror cache for rendering, currently selected `session_id`, `sidebar_collapsed`, per-session `scroll_offset` / `scroll_anchor_top` / folding state (`ChatState::turns/thoughts/groups`) |
| **Live Agent Execution** | Shared `AcpConnectionPool`, per-session `AgentBackendRuntime` (`Acp` + `Native`), `retiring_backends`, `partial_response`, `partial_reasoning`, `status`, `tool_status`, `task_started`, `token` counters, `acp_controls`, `acp_commands`, `plan_entries`, `title_job` | Renders mirrored status/stream, local output-rate estimators, local animation ticks |
| **Composer & Queue** | Authoritative queued follow-ups (`queue: VecDeque<QueuedPrompt>`) and automatic submission upon normal turn completion | Active unsent `Composer` draft text, pasted blocks, draft images, attached context capsules, Up/Down prompt recall |
| **Permissions & Prompts** | `pending_acp_permission` (parked `oneshot` + choices), `pending_host_tool` (Phase 1) / `pending_file_changes` (Phase 2) | Renders prompt modal when viewing that session (and badge in sidebar for other sessions), tracks focused selection index |
| **Project Files & Editor** | Resolves project/workspace context for agent cwd & `additional_directories` | Open project root, `.feature` `EditorBuffer` ropes, undo/redo stacks, MindMap view, Test Points / Requirements UI tabs |
| **Unseen Completions** | Monotonic `last_completed_seq` per session (plus optional shared `last_seen_seq`) | Highlights unread badge until user views the session in the AI tab |

---

## Wire Protocol

Transport: Local loopback HTTP + single multiplexed WebSocket per TUI client.
All endpoints bind `127.0.0.1` only and require `Authorization: Bearer <token>`.

### HTTP Endpoints

- `GET /api/v1/health` — Returns `{ protocol_version, build_identity, pid, uptime_secs }`.
- `GET /api/v1/status` — Returns daemon stats for `teshi daemon status`: PID,
  port, uptime, connected client count, pooled ACP connections (active/idle),
  and per-session summary (id, title, backend, status, pending permissions).
- `POST /api/v1/shutdown` — Triggers verified graceful shutdown.

### WebSocket Endpoint (`/ws/v1/client`)

1. **Handshake**:
   - Client -> Daemon:
     `ClientHello { client_id, protocol_version, build_identity, active_project_root, since_seq: Option<u64> }`
   - Daemon -> Client:
     - If `since_seq` is present and still inside the daemon's bounded event
       journal (e.g. last 2,048 events): `Replay { events, current_seq }`.
     - Otherwise: `FullSnapshot { seq, daemon_build, sidebar, sessions }` where
       each `SessionSnapshot` includes durable messages, in-flight
       `partial_response` / `partial_reasoning`, `status`, `acp_controls`,
       `acp_commands`, `plan_entries`, `queue`, `pending_acp_permission`, and
       `pending_host_tool`.
   - Client may update its current project context whenever the user switches
     projects (`UpdateClientContext { active_project_root }`), used for routing
     Phase 1 host tool requests.

2. **Client -> Daemon Commands** (`ClientRequest { req_id, command }`):
   - **Session management**: `CreateSession`, `OpenSavedSession`, `CloseSession { session_id, force_interrupt }`, `DeleteSession`, `RenameSession`, `SetSettled`, `ReorderSidebar`, `UpdateSidebarPrefs`
   - **Backend & ACP controls**: `ConnectAcp`, `SwitchBackend`, `SelectAcpAgent`, `SelectProfile`, `SetAcpOption { session_id, id, value, revision }`, `SetAcpPolicy`, `AuthenticateAcp`, `SetInjectPromptSections`
   - **Turn control**: `SendPrompt { session_id, text, images, system_prompt, host_tools_catalog, ... }`, `QueuePrompt`, `RemoveQueuedPrompt`, `ClearQueue`, `CancelTurn`
   - **Interactive responses**: `RespondPermission { session_id, request_id, option_id, remember_scope }`, `SubmitHostToolResult { session_id, call_id, result }`
   - Daemon replies with `CommandAck { req_id, result }` or
     `CommandError { req_id, code, message }`.

3. **Daemon -> All Clients Broadcasts** (`ServerEvent { seq, event }`):
   - `SessionCreated`, `SessionMetaUpdated`, `SessionClosed`, `SessionDeleted`, `SidebarUpdated`
   - `MessageAppended { session_id, index, message }`, `MessageUpdated { session_id, index, message }`
   - `StreamDelta { session_id, kind: Text | Reasoning, delta }` (coalesced at ~16–30ms intervals to avoid WS frame storms)
   - `SessionStatusChanged { session_id, status, tool_status, task_started_ms, task_elapsed_ms }`
   - `AcpControlsUpdated`, `AcpCommandsUpdated`, `PlanUpdated`, `QueueUpdated`
   - `TurnCompleted`, `TurnFailed`, `TurnRetrying`
   - `PermissionRequested { session_id, request_id, options }` / `PermissionResolved { session_id, request_id, resolved_by }`
   - `HostToolRequested { session_id, call_id, project_root, call }` / `HostToolResolved { session_id, call_id }`
   - `ExternalFilesModified { project_root, paths }` (Phase 2)
   - `DaemonShuttingDown`

### Multi-Client Concurrency Rules

- **Permissions**: Broadcast to all connected clients. First valid
  `RespondPermission` resolves the daemon's `oneshot` and broadcasts
  `PermissionResolved`; subsequent answers for the same `request_id` receive an
  idempotent `AlreadyResolved` ack.
- **Prompts while running**: Appended to the session's `queue` and broadcast to
  all clients; dequeued automatically by the daemon when the current turn ends
  normally.
- **ACP config changes**: Serialized per session using monotonic `revision`;
  stale mutations from another client are rejected cleanly.
- **Client disconnect**: Closing or crashing a TUI drops only its WS
  subscription; no backend turn, ACP process, or pending permission is affected.
- **Client auto-reconnect**: If the WS drops unexpectedly, the TUI transitions
  its status indicator to "Reconnecting to daemon..." and retries with capped
  exponential backoff (`200ms -> 2s`), re-syncing via `Resume` / `FullSnapshot`.

---

## Host Tools (`teshi-authoring` MCP & Native Tools) Strategy

### Phase 1: Client-Relayed Host Tools (Minimal Risk, Fast Delivery)

- External ACP agents' own built-in tools (filesystem, shell, search, etc.) run
  completely inside the ACP process managed by the daemon and require **zero
  attached TUIs**.
- When an ACP session invokes a `teshi-authoring` MCP tool (via `ToolBridge`
  running inside the daemon) or a Native LLM session emits `ToolActivity`:
  1. Daemon records `PendingHostTool { call_id, session_id, project_root, call, claimed_by: None }` and broadcasts `HostToolRequested`.
  2. Attached TUI clients whose `active_project_root` matches `project_root`
     can claim and execute the tool via the existing `teshi_agent::execute_tool`
     path (preserving `EditorBuffer`, diff approval UI, MindMap highlights, and
     Test Points review intact).
  3. First client to claim (`ClaimHostTool`) executes it and submits
     `SubmitHostToolResult`. If that client disconnects before completing, the
     claim resets so another client can take over.
  4. If **no matching TUI is currently attached**, the tool call remains parked
     in `WaitingForClient` state (surfaced in sidebar/status) until a TUI
     attaches to that project or the user cancels the turn.

### Phase 2: Headless Daemon-Side Tool Host

- Extract non-UI tools from `crates/teshi-tui/src/agent/mod.rs` into a headless
  host inside the daemon:
  - Read/inspect/validate tools, requirement library tools, browser broker
    tools, and `run_tests` execute directly in the daemon with zero TUIs.
  - Feature mutation tools (`insert_scenario`, `update_step`,
    `create_feature_file`, `delete_scenario`, `rename_scenario`,
    `reorder_steps`) operate on disk and, under `Manual` approval, park a
    `PendingFileChange` diff in the daemon broadcast to all TUIs. Upon
    acceptance, the daemon writes the file atomically and broadcasts
    `ExternalFilesModified` so attached TUIs reload cleanly.
  - Pure UI tools (`highlight_mindmap_nodes`, `apply_mindmap_filter`) broadcast
    as view-hint events to attached TUIs and succeed silently when detached.

---

## CLI & TUI UX Contracts

### CLI Commands

- `teshi daemon start` — Ensure the user-level global daemon is running (print
  PID and port).
- `teshi daemon status [--json]` — Show daemon PID, port, build identity,
  uptime, connected clients, pooled ACP connections, and active/pending sessions.
- `teshi daemon stop [--force]` — Gracefully stop the verified user-level global
  daemon (or force-terminate with `--force` after PID + `process_start` check).
- `teshi daemon restart [--force]` — Stop then start the user-level global
  daemon.
- `teshi daemon logs [--tail N] [--follow]` — Inspect `daemon.log`.
- `teshi daemon --project <PATH> start | stop [--force]` — Target the legacy
  project-level web daemon (`.teshi/daemon.json`), preserving backward
  compatibility for `teshi web` workflows and updated integration tests.
- `teshi --standalone` (or `TESHI_STANDALONE=1`) — Run the TUI in-process
  without connecting to or spawning the user-level daemon.

### `Ctrl+Q` / `:q` Detach UX

- On exit in daemon mode, `crates/teshi-tui/src/lib.rs` skips `stop_agents()`
  and `save_sessions()` (the daemon owns persistence), disconnects WS cleanly,
  and returns to the shell immediately.
- Quit confirmation dialog remains a simple two-option prompt (`[Yes]` / `[No]`)
  with updated EN and ZH copy in `crates/teshi-tui/src/i18n.rs`,
  `crates/teshi-tui/src/ui/help.rs`, and `doc/keybindings.md`:
  - Idle: explains that exiting closes the TUI while the background daemon stays
    running.
  - Active/pending agents: shows exact counts (e.g., `"2 agent(s) running in the
    background (1 awaiting approval). Exiting the UI will not interrupt them;
    reopen teshi anytime to resume."`).
  - Unsaved local file edits: warns about unsaved `.feature` / requirement
    buffers while still noting that background agents keep running.

### Closing a Running Session Tab

- Closing a sidebar tab whose daemon session is `Running`, `WaitingForPermission`,
  or `WaitingForHostTool` opens an explicit confirmation dialog warning that
  closing the tab will interrupt and stop the active session.
- Confirmed close sends `CloseSession { session_id, force_interrupt: true }`,
  cancelling/tearing down the active backend in the daemon and removing it from
  the open sidebar. Archiving (`settled`) remains separate and non-destructive.

---

## Phased Implementation & Verification Plan

### Milestone 1: Core Daemon Crate, Session Store Extraction & CLI

- [x] Extract `Session`, `GlobalSidebarState`, `SidebarWorkspaceState`,
      `PendingAcpWorkspaceTab`, ACP preference helpers, and `chat_title` into a
      shared module usable by both `teshi-agent-daemon` and `teshi-tui`.
- [x] Create `crates/teshi-agent-daemon` with:
      - Manifest + exclusive `daemon.lock` + detached cross-platform spawn +
        `teshi_update::processes` registration.
      - Wire protocol types (`protocol.rs`) with versioned `ClientHello`,
        `FullSnapshot`, `Replay`, commands, and broadcast events.
      - `SessionManager` hosting `AcpConnectionPool`, `AgentBackendRuntime`
        (ACP + Native), queued prompts, permission broker, and single-writer
        disk persistence.
      - Axum HTTP + WebSocket server (`/api/v1/health`, `/api/v1/status`,
        `/api/v1/shutdown`, `/ws/v1/client`).
      - Non-blocking `DaemonClient` (dedicated background tokio task bridging
        WS messages to `mpsc` channels suitable for TUI's synchronous 50ms tick
        loop).
- [x] Wire `--agent-daemon-internal` in `apps/teshi-cli/src/main.rs`.
- [x] Update `teshi daemon` CLI (`start`, `stop`, `status`, `restart`, `logs`,
      and `--project` legacy routing) and update existing project-daemon tests
      (`apps/teshi-cli/tests/daemon_spawn.rs`, `daemon_stop.rs`).
- [x] Add unit & integration tests for locking/auto-spawn race, stale manifest
      cleanup, multi-client broadcast sync, permission first-writer-wins,
      detached turn completion + persistence, and graceful shutdown.

### Milestone 2: TUI Thin-Client Integration & UX Polish

- [x] Add `--standalone` / `TESHI_STANDALONE=1` flag so existing `TestBackend`
      unit tests keep deterministic in-process execution while real TUI sessions
      default to daemon mode.
- [x] Integrate `DaemonClient` into `crates/teshi-tui/src/app.rs`:
      - Hydrate sidebar and open threads from `FullSnapshot`.
      - Apply streamed deltas, status transitions, ACP controls/commands,
        permission prompts, and sidebar mutations from daemon broadcasts.
      - Route user actions (`SendPrompt`, `CancelTurn`, `RespondPermission`,
        `SetAcpOption`, rename, settle, delete, etc.) to daemon RPCs.
      - Implement Phase 1 host tool claim/relay flow (`HostToolRequested` ->
        `execute_tool` -> `SubmitHostToolResult`).
      - Handle WS disconnect/reconnect gracefully with status-bar feedback.
- [x] Update `Ctrl+Q` / `:q` teardown path, EN/ZH i18n copy, footer/help docs.
- [x] Add explicit confirmation dialog when closing a running session tab.
- [x] Verify multi-TUI live mirror sync, detach-while-running + reattach
      takeover, and parked approval resolution end-to-end.

### Milestone 3: Headless Host Tools (Follow-Up)

- [x] Extract non-UI authoring/native tools from `crates/teshi-tui/src/agent/mod.rs`
      into a daemon-side headless `ToolHost`.
- [x] Implement daemon-managed `PendingFileChange` diff approval broadcast +
      `ExternalFilesModified` notification for attached TUIs.
- [x] Convert `highlight_mindmap_nodes` / `apply_mindmap_filter` to broadcast UI
      hints.

### Quality Gates (Every Milestone)

- `cargo fmt --all --check`
- `cargo check --workspace --exclude teshi-web --locked`
- `cargo test --workspace --exclude teshi-web --locked`
- `cargo clippy --workspace --exclude teshi-web --locked --all-targets --all-features -- -D warnings`
- `cargo doc --workspace --exclude teshi-web --locked --no-deps --document-private-items`
