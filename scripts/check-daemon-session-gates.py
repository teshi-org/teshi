#!/usr/bin/env python3
"""Keep daemon-mirrored session state connected to the TUI architecture.

The persistent agent daemon was added after the local-session TUI code, so
features can silently read local-only state (for example `saved_session`) or
forget to mirror a new `SessionSnapshot` field. That is how the daemon chat
header lost its session ID. This gate rejects those regressions before CI.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PROTOCOL = ROOT / "crates" / "teshi-agent-daemon" / "src" / "protocol.rs"
DAEMON_BRIDGE = ROOT / "crates" / "teshi-tui" / "src" / "daemon_bridge.rs"
APP = ROOT / "crates" / "teshi-tui" / "src" / "app.rs"
PERF_BENCH = ROOT / "crates" / "teshi-tui" / "src" / "perf_bench.rs"
TUI_SRC = ROOT / "crates" / "teshi-tui" / "src"

# Snapshot fields handled outside `apply_daemon_snapshot`, with their reason.
SNAPSHOT_ALLOWLIST = {
    "workspace_id": "derived from member_dir/project_root when needed",
    "task_started_ms": "derived from task_elapsed_ms and active status",
    "plan_entries": "not presented by the TUI",
    "pending_file_change": "queued through reconcile_daemon_snapshot",
    "pending_host_tool": "claimed through reconcile_daemon_snapshot/events",
    "last_completed_seq": "daemon-internal acknowledgement cursor",
}

TEST_MODULE = re.compile(
    r"^#\[cfg\(test\)\]\s*\n\s*(?:pub(?:\([^)]*\))?\s+)?mod tests\b",
    re.MULTILINE,
)
DIRECT_SESSION_FIELD = re.compile(r"\.(?:saved_session|daemon_session_id)\b")


def production_source(text: str) -> str:
    match = TEST_MODULE.search(text)
    return text[: match.start()] if match else text


def strip_comments(text: str) -> str:
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.DOTALL)
    return re.sub(r"//[^\n]*", "", text)


def block_body(text: str, marker: str) -> str:
    start = text.find(marker)
    if start == -1:
        return ""
    brace = text.find("{", start)
    if brace == -1:
        return ""
    depth = 0
    for index in range(brace, len(text)):
        if text[index] == "{":
            depth += 1
        elif text[index] == "}":
            depth -= 1
            if depth == 0:
                return text[brace : index + 1]
    return ""


def snapshot_fields(text: str) -> list[str]:
    body = block_body(text, "pub struct SessionSnapshot")
    return re.findall(r"^\s*pub\s+([a-z_][a-z0-9_]*)\s*:", body, re.MULTILINE)


def check() -> list[str]:
    errors: list[str] = []

    protocol_text = PROTOCOL.read_text(encoding="utf-8")
    fields = snapshot_fields(protocol_text)
    if not fields:
        errors.append("could not locate `SessionSnapshot` fields in protocol.rs")
        return errors

    bridge_text = production_source(DAEMON_BRIDGE.read_text(encoding="utf-8"))
    apply_body = block_body(bridge_text, "fn apply_daemon_snapshot")
    if not apply_body:
        errors.append("could not locate `apply_daemon_snapshot` in daemon_bridge.rs")
    else:
        referenced = set(re.findall(r"\bsnap\.([a-z_][a-z0-9_]*)\b", apply_body))
        missing = [
            field
            for field in fields
            if field not in referenced and field not in SNAPSHOT_ALLOWLIST
        ]
        if missing:
            errors.append(
                "SessionSnapshot field(s) not mirrored by apply_daemon_snapshot: "
                + ", ".join(missing)
                + "\n    mirror the field or add it to SNAPSHOT_ALLOWLIST with a reason"
            )
        stale = [field for field in SNAPSHOT_ALLOWLIST if field not in fields]
        if stale:
            errors.append(
                "SNAPSHOT_ALLOWLIST entry(ies) no longer exist in SessionSnapshot: "
                + ", ".join(sorted(stale))
            )

    app_text = production_source(APP.read_text(encoding="utf-8"))
    session_id_body = strip_comments(block_body(app_text, "fn session_id(&self)"))
    if not session_id_body:
        errors.append("could not locate `AgentThread::session_id` in app.rs")
    else:
        daemon_at = session_id_body.find("daemon_session_id")
        saved_at = session_id_body.find("saved_session")
        if daemon_at == -1:
            errors.append(
                "AgentThread::session_id must resolve daemon_session_id before saved_session"
            )
        elif saved_at != -1 and saved_at < daemon_at:
            errors.append(
                "AgentThread::session_id must resolve daemon_session_id before saved_session"
            )
    current_id_body = strip_comments(block_body(app_text, "fn current_session_id(&self)"))
    if not current_id_body:
        errors.append("could not locate `AgentThread::current_session_id` in app.rs")
    elif "session_id(" not in current_id_body and "daemon_session_id" not in current_id_body:
        errors.append(
            "AgentThread::current_session_id must use the effective session identity"
        )

    # Outside the two modules that own the fields (and the bench-only harness
    # that synthesizes daemon sessions), callers must use the daemon-aware
    # accessors (`session_id`, `current_session_id`, etc.).
    for path in sorted(TUI_SRC.rglob("*.rs")):
        if path in (APP, DAEMON_BRIDGE, PERF_BENCH):
            continue
        source = production_source(path.read_text(encoding="utf-8"))
        for lineno, line in enumerate(source.splitlines(), start=1):
            if line.strip().startswith("//"):
                continue
            if DIRECT_SESSION_FIELD.search(line):
                relative = path.relative_to(ROOT).as_posix()
                errors.append(
                    f"{relative}:{lineno}: TUI code must use session_id()/current_session_id(), "
                    "not local-only saved_session or daemon_session_id"
                )

    return errors


def main() -> int:
    errors = check()
    if errors:
        print("Daemon session parity gates failed:", file=sys.stderr)
        for error in errors:
            print(f"  {error}", file=sys.stderr)
        return 1
    print("Daemon session parity gates passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
