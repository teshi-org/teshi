# Personal assistant CLI

`teshi agent` connects to the same user-level daemon as the TUI, starting it
when necessary. It can run outside any project. A TUI started with
`--standalone` has its own in-process conversations.

## Start a conversation

```sh
teshi agent status --json
teshi agent send --text "list projects"
teshi agent history --coordinator --json
```

The coordinator is the default target. Open a project conversation in the
TUI or register a workspace first. Replace `payments` with a project alias
on your machine. A leading `@payments` routes through the coordinator.
`--session` addresses a session ID or unambiguous alias directly.

```sh
teshi agent send --text "@payments Check the failing tests"
teshi agent send --session payments --text "Check the failing tests"
teshi agent history --session payments --json
teshi agent send --session payments --image screenshot.png --text "Explain this error"
teshi agent send --session payments --mode queue --text "Summarize the failures"
teshi agent send --session payments --mode steer --text "Focus on the refund tests"
teshi agent now --session payments
teshi agent stop --session payments
```

`send` returns the daemon's acknowledgment. Use `history` or `events` to
observe the result. `queue` is the default mode. `steer` cancels the running
turn (preserving partial output in history and keeping the ACP session alive)
before submitting the new prompt immediately, or queues safely if the agent is
still connecting. `now` cancels any active turn and immediately dispatches the
front queued prompt. Cancellation cannot undo completed file or tool
changes. Repeating `--image` attaches up to four images using the TUI's image
size and format checks. Queues hold plain text. Send images to an idle
session or explicitly choose `--mode steer` to interrupt a running turn.

## Approvals and notifications

```sh
teshi agent status --json
teshi agent approve 12 --deny
teshi agent approve 13 --allow
teshi agent events --mode digest --since-seq 0 --jsonl
```

Check each pending request before choosing a response. Each approval command
requires exactly one of `--allow` or `--deny`. Short IDs are decimal numbers.
If an ID includes a leading `#`, quote it to prevent the shell treating it as
a comment. For scripts, pass `--epoch` from the request event or status
snapshot to reject a stale approval after a daemon restart.

`events` polls the daemon for digest batches. It follows until interrupted,
or returns one batch with `--once`. To resume a cursor, pass the previous
sequence number with `--since-seq` and its daemon epoch with `--epoch`.
Each JSONL event carries both `seq` and `epoch`.
A warning on stderr reports a history gap. Check current session status and
history after a gap. A replay buffer cannot guarantee delivery across
arbitrarily long outages.

## Inspect an operation timeline

Copy the diagnostic ID shown with a send or an error and run:

```sh
teshi diagnostics show <id> --json
```

The query reads the retained JSONL generations under the Teshi application
data directory's `diagnostics/` folder. Run it with the same
`TESHI_APP_DATA_DIR` override as the client and daemon when using an isolated
profile. Teshi rotates the active file at 5 MiB and retains two older files.

A timeline can link TUI or browser image capture to preparation, an ACP turn
and its previews. For an interrupted turn, compare `cancel_delivery`,
`cancel_ack` and `dispatched_to_acp`. A completed prompt with a
`no_output` outcome received a prompt response without answer chunks or tool activity.
A timeline ending at `dispatched_to_acp` has no recorded response yet.
The build version identifies which binary produced each event.

Diagnostic records contain metadata. ACP stderr appears on transport or
handshake failures as a short list of recognized diagnostic terms. Teshi
omits arbitrary stderr text, prompt and response content, clipboard text,
image bytes, file paths and credentials from these records.

## Launch the local browser UI

```sh
teshi web --agent
teshi web --agent --dist /absolute/path/to/teshi-web/dist --no-open
```

The assistant requires a local GPUI WASM bundle. From a source checkout,
build it with `bash scripts/build-teshi-web.sh`. The CLI checks for
`teshi-web/dist` next to its executable, then the original build checkout's
`apps/teshi-web/dist`. Use `--dist` to supply a trusted bundle explicitly.
The current working directory never selects a bundle implicitly.

`--no-open` prints a launch URL containing a one-time login ticket. Keep the
URL private. The ticket expires after 90 seconds. Running `teshi web --agent`
again replaces any unused ticket. Use only a trusted local machine.
Project options such as `--project`, `--host`, `--port` and
`--start-embedded` apply only to the existing `teshi web` workbench.

## Create an IM bridge credential

```sh
teshi agent channel --output /private/directory/remote.json
```

Choose a private directory outside the repository. The command creates a new
credential file with the daemon port and scoped token, refuses an existing
destination and keeps the token off stdout. Keep the full daemon manifest
private. Use the scoped file for the [IM bridge](../apps/teshi-im-bridge/README.md).
The daemon accepts one channel token at a time. Issuing a new one invalidates
the previous token. Restarting the daemon also invalidates it.

File approval, command approval and sharing assistant summaries are separate
opt-ins. The respective flags are `--allow-approvals`, `--allow-commands`
and `--include-summaries`. Enable only the permissions allowed for the
destination. Summaries can contain private project information.
