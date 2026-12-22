# Teshi IM bridge

This optional process polls a trusted direct chat and relays its messages to the
local Agent daemon. It opens no listening socket. Each instance serves one
verified sender and one verified direct thread. The IM client, adapter and
account are supplied by the operator. No IM provider credentials are needed by
Teshi.

## Run

1. Use the `teshi-im-bridge` executable shipped next to `teshi` in Teshi
   installers/archives (or build from source with
   `cargo build --locked -p teshi-im-bridge`). Create a private directory for
   the configuration, scoped credentials, and bridge state.
2. Use the matching Teshi build to run
   `teshi agent channel --output /private/remote.json`.
   Reissue the channel after restarting the daemon. The CLI requires an unused
   destination. Generate a new file, then replace the expired credential in
   the private directory. Keep the default limits unless you explicitly intend
   to enable `--allow-approvals` for file changes, `--allow-commands` for
   command approvals, `--include-summaries` for assistant summaries,
   `--allow-history` for read-only sanitized history, `--allow-open-project`
   to let remote commands open registered project sessions, `--allow-images`
   for image attachments or `--allow-session-manage` for settling, renaming
   and closing idle sessions.
3. Configure two trusted local commands using the format below. For a client
   with a different wire format, place a local translator in front of its
   pull and send commands. Use absolute paths for executables, scripts, and
   local files. JSON strings on Windows can use `C:/tools/...`.
4. Run `teshi-im-bridge --config /private/bridge.json --once`.
   The first successful poll records current IM and daemon positions, ignoring
   earlier history. Then run the same command without `--once` for continuous
   polling. Send `/status` to the configured private chat to inspect active work.

```json
{
  "owner": "verified-user-id",
  "thread": "private-chat-id",
  "channel": "/private/remote.json",
  "state": "/private/im-state.json",
  "pull": ["/opt/im-adapter", "pull"],
  "send": ["/opt/im-adapter", "send"],
  "poll_seconds": 3
}
```

The scoped channel file contains exactly `port` and `token`. The bridge rereads
it for each request and contacts only 127.0.0.1, with proxies and redirects
disabled. Keep it separate from the full user daemon manifest. Use a separate
state file for each chat. The state contains identifiers, cursors and possibly
one pending reply. Keep this directory private to your OS account.

## Adapter contract

Each command receives one UTF-8 JSON line on standard input. Arguments are
fixed. Never evaluate message content as code or interpolate it into a shell
command. The executable must exit within 20 seconds and write at most 1 MiB to
stdout. Nonzero exit indicates failure.

The initial pull receives `{"thread":"private-chat-id","cursor":null}`. Return
the current high-water cursor and an empty message list. Later pulls receive
the last committed cursor as an opaque string. Return messages in order.
Reading a cursor must be repeatable until the next cursor is used.

```json
{
  "cursor": "next-103",
  "messages": [{
    "message_id": "immutable-102",
    "sender": "verified-user-id",
    "thread": "private-chat-id",
    "direction": "inbound",
    "text": "Review the payment tests"
  }]
}
```

Derive sender, direct thread, direction, and immutable message IDs from trusted
IM metadata. Never accept these fields from message bodies or display names.
Exclude group conversations, messages sent by the bridge, and unsupported
attachments. The bridge filters nonmatching senders, threads and directions.
A deployment where the client cannot reliably distinguish sent echoes from
incoming mobile messages is unsafe.

Send receives a fixed recipient, thread, stable delivery ID, and plain text.
Exit successfully only after the IM service accepts the delivery. Deduplicate
on `delivery_id` if the adapter supports it. Stdout is ignored.

```json
{
  "recipient": "verified-user-id",
  "thread": "private-chat-id",
  "delivery_id": "stable-sha256-hex",
  "text": "Request accepted."
}
```

## Mobile commands

| Message | Action |
| --- | --- |
| Ordinary text | Queue a task for the coordinator or selected session |
| `/status` | List active session status (all 7 states), elapsed time, tool activity, errors, projects, and approval numbers |
| `/use pay` | Pin a unique alias to its current session |
| `/use auto` | Clear the pin |
| `/history`, `/history pay`, `/history 5` | Show recent sanitized conversation history (requires `--allow-history`) |
| `/queue`, `/queue pay` | Show queued prompts for the selected or named session |
| `/pop`, `/pop pay` | Remove the newest queued prompt |
| `/clear`, `/clear pay` | Clear all queued prompts |
| `/ok 12`, `/no 12` | Answer a pending approval subject to channel policy |
| `/ok 12 allow_always`, `/no 12 reject_once` | Answer a permission approval with an explicit option ID from `/status` that matches the decision |
| `/stop`, `/stop pay` | Stop the selected task or name the target explicitly |
| `/now`, `/now pay` | Cancel any active turn and immediately send the front queued prompt |
| `/steer new instruction` | Interrupt the active turn and send an immediate follow-up in the same session |
| `/settle`, `/settle pay` | Archive a session (requires `--allow-session-manage`) |
| `/unsettle pay` | Restore an archived session (requires `--allow-session-manage`) |
| `/rename New title`, `/rename @pay New title` | Rename a session (requires `--allow-session-manage`) |
| `/close`, `/close pay` | Close an idle session without interrupting active work (requires `--allow-session-manage`) |
| `/help` | Show available mobile commands |

Approval numbers are local to this bridge. A daemon restart clears active
numbers and the selected session, preserving the counter to prevent old
numbers from authorizing new operations. Remote text is filtered by the daemon
channel policy and clipped to 1200 characters plus an optional ellipsis.
The bridge suppresses common credential markers, code fences and local media
links. This extra filter cannot detect every secret. Enable summaries only
for information approved for delivery to this chat.
This adapter does not transmit images, raw transcripts or media tokens.

## Delivery guarantees and tests

A single writer uses an exclusive lock and atomic JSON checkpoints. A command
ID is reserved on disk before dispatch. If the process stops during dispatch,
the bridge sends an uncertainty notice on recovery. Check task status before
resending. A daemon request is never automatically repeated under the same
mobile message ID. Processed hashes are retained for the life of the state file.

The outbound cursor advances after the adapter accepts a notification. If the
adapter fails after sending or the checkpoint fails, a duplicate notification
is possible without adapter-side deduplication. A gap in the daemon's bounded
history produces a warning. Expired events cannot be reconstructed by the
bridge. A failed outbound adapter delays further polling until delivery resumes.

Run `cargo test --locked -p teshi-im-bridge` for the isolated process test.
It uses Python 3, temporary files and a loopback fixture. It does not read
your IM account, channel file, or a running daemon.

