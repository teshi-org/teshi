# Known defects

Tracked defects that are quarantined so CI can gate releases. Each entry names the
test that documents the intended contract and how to re-enable it.

## Bracketed paste loses characters

The VT / ConPTY input path delivers a bracketed paste as individual key events
instead of one paste event, and a run of those keys is dropped while a frame is in
flight. Pasting `second line` produces `secline` in the requirement editor.

- Contract test: `vim_bracketed_multiline_unicode_paste_is_one_history_operation`
  in `crates/teshi-tui-runner/tests/requirements_vim.rs`.
- Status: skipped unless `TESHI_RUN_KNOWN_DEFECT_PASTE=1` is set.
- Regression window: present since `f271c4a`; the parser itself keeps split reads
  intact (`bracketed_paste_survives_a_split_read`).
- Fix direction: keep the paste payload intact between the reader thread and the
  event loop instead of degrading it to key events.

## Daemon ACP thought loses chunks after the first chunk

In daemon mode, `AcpBackend` pushes an `acp_reasoning` message on the first
`agent_thought_chunk` and appends subsequent chunks into `last.reasoning_content`
in place. `teshi-agent-daemon` emits `DaemonEvent::MessageAppended` only on the
first chunk and emits `DaemonEvent::StreamDelta { is_reasoning: true, .. }`
without `DaemonEvent::MessageUpdated` for later chunks. `daemon_bridge` writes
those deltas into `mirrored_partial_reasoning` (which is cleared on the next
`MessageAppended` or `TurnCompleted`) instead of updating the `acp_reasoning`
message, so unfolding the turn and expanding the thought row in the TUI still
shows only the opening few words even though the daemon's persisted session log
records the full reasoning.

- Contract test:
  `test_daemon_acp_thought_retains_full_streamed_content_when_unfolded_and_expanded`
  in `crates/teshi-tui/src/daemon_bridge.rs`.
- Status: skipped unless `TESHI_RUN_KNOWN_DEFECT_ACP_THOUGHT=1` is set.
- Fix direction: emit `DaemonEvent::MessageUpdated` (or append reasoning deltas
  into the active `acp_reasoning` message in `daemon_bridge` / coalesce in
  `teshi-agent-daemon`) so the TUI mirrors all `agent_thought_chunk` updates
  before subsequent messages or turn completion clear `mirrored_partial_reasoning`.
