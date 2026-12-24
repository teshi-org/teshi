#!/usr/bin/env python3
"""Static architectural gates for ACP interjection, IM-bridge parity, and app packaging.

Prevents three recurring classes of silent drift:
1. Daemon session-control commands added for the TUI without wiring (or explicitly
   excluding) the personal-assistant HTTP API and `teshi-im-bridge`.
2. Core ACP behaviors tested only with fake fixtures without matching opt-in live
   tests (`live_acp_*.rs`) that stay compiled under `clippy --all-targets`.
3. New user-facing executables under `apps/` omitted from `.github/workflows/release.yml`
   and bundle manifests (`scripts/update_manifest.py`).
"""

from __future__ import annotations

import argparse
from pathlib import Path
import re
import sys
import tomllib

ROOT = Path(__file__).resolve().parent.parent

PROTOCOL_REL = "crates/teshi-agent-daemon/src/protocol.rs"
PERSONAL_REL = "crates/teshi-agent-daemon/src/server/personal.rs"
IM_BRIDGE_REL = "apps/teshi-im-bridge/src/main.rs"
RELEASE_YML_REL = ".github/workflows/release.yml"
UPDATE_MANIFEST_REL = "scripts/update_manifest.py"
CARGO_TOML_REL = "Cargo.toml"

# DaemonCommand variants mapped to remote-channel ops exposed by `teshi-im-bridge`.
IM_BRIDGE_MAPPED_COMMANDS: dict[str, str] = {
    "SendPrompt": "send",
    "QueuePrompt": "send",
    "SendQueuedPromptNow": "send_queued_now",
    "PopQueuedPrompt": "pop_queue",
    "ClearQueue": "clear_queue",
    "SteerPrompt": "send",
    "CancelTurn": "stop",
    "RespondPermission": "approve",
    "RespondFileChange": "approve",
    "SetSettled": "set_settled",
    "RenameSession": "rename_session",
    "CloseSession": "close_session",
}

# DaemonCommand variants intentionally kept local to interactive TUI/desktop clients.
IM_BRIDGE_LOCAL_ONLY_COMMANDS: dict[str, str] = {
    "CreateSession": "remote channels target existing approved project sessions only",
    "OpenSavedSession": "remote channels do not open archived sessions directly",
    "DeleteSession": "destructive history deletion is local-only",
    "SetDraft": "unsent composer text belongs to interactive clients",
    "MarkCompletionSeen": "interactive clients acknowledge displayed answers",
    "SetSidebarPrefs": "UI sidebar layout preferences are local-only",
    "SwitchBackend": "backend/provider switching requires local interactive setup",
    "ConnectAcp": "proactive ACP control discovery is local UI setup",
    "SelectProfile": "agent profile selection is local-only",
    "SetAcpOption": "ACP model/mode option tuning is local-only",
    "SetAcpPolicy": "changing permission policies remotely is forbidden by security boundary",
    "SetApprovalMode": "escalating or changing approval mode remotely is forbidden",
    "AuthenticateAcp": "interactive ACP authentication is local-only",
    "SetInjectPromptSections": "MCP/prompt injection toggles are local-only",
    "ClaimHostTool": "host tool execution happens on an attached local client",
    "SubmitHostToolResult": "host tool results come from the claiming local client",
}

# Every core ACP capability must map to BOTH a deterministic fake-agent test
# and an opt-in live local-ACP test (`#[ignore]`), ensuring both stay in sync.
ACP_LIVE_COVERAGE: list[dict[str, str]] = [
    {
        "capability": "ws_immediate_send_interrupt",
        "fake_file": "crates/teshi-agent-daemon/tests/daemon_sync.rs",
        "fake_test": "test_send_prompt_with_interrupt_cancels_active_turn_and_preserves_queue",
        "live_file": "crates/teshi-agent-daemon/tests/live_acp_interjection.rs",
        "live_test": "live_acp_ws_immediate_send_preserves_partial_and_queue_order",
    },
    {
        "capability": "queued_prompt_fast_track",
        "fake_file": "crates/teshi-agent-daemon/tests/daemon_sync.rs",
        "fake_test": "test_send_queued_prompt_now_interrupts_active_turn_and_pops_front",
        "live_file": "crates/teshi-agent-daemon/tests/live_acp_interjection.rs",
        "live_test": "live_acp_remote_channel_steer_and_send_queued_now",
    },
    {
        "capability": "remote_channel_steer_and_now",
        "fake_file": "crates/teshi-agent-daemon/tests/daemon_sync.rs",
        "fake_test": "test_remote_channel_steer_and_send_queued_now_over_acp",
        "live_file": "crates/teshi-agent-daemon/tests/live_acp_interjection.rs",
        "live_test": "live_acp_remote_channel_steer_and_send_queued_now",
    },
    {
        "capability": "im_bridge_live_relay",
        "fake_file": "apps/teshi-im-bridge/tests/relay.rs",
        "fake_test": "trusted_chat_restarts_approvals_and_redelivery",
        "live_file": "apps/teshi-cli/tests/live_acp_im_bridge.rs",
        "live_test": "live_acp_im_bridge_steer_and_now_round_trip",
    },
]

# Workspace crates under `apps/` that are intentionally not shipped as standalone
# native CLI/helper binaries in `release.yml`.
UNSHIPPED_APP_PACKAGES: dict[str, str] = {
    "teshi-daemon": "library crate embedded into `teshi` (`teshi web`)",
    "teshi-terminal-sidecar": "internal terminal-automation helper not packaged in end-user releases",
    "teshi-web": "wasm32-only GPUI web bundle built by scripts/build-teshi-web.*",
}

# Shipped app binaries that are desktop/full-release only (not included in nightly CLI-only).
FULL_RELEASE_ONLY_BINARIES: set[str] = {"teshi-desktop"}


def extract_brace_block(text: str, marker: str) -> str:
    start = text.find(marker)
    if start == -1:
        return ""
    brace = text.find("{", start)
    if brace == -1:
        return ""
    depth = 0
    for idx in range(brace, len(text)):
        ch = text[idx]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return text[brace : idx + 1]
    return ""


def parse_daemon_command_variants(protocol_text: str) -> list[str]:
    body = extract_brace_block(protocol_text, "pub enum DaemonCommand")
    if not body:
        return []
    # Match top-level enum variants (depth 1 inside `pub enum DaemonCommand { ... }`).
    variants: list[str] = []
    depth = 0
    for line in body.splitlines():
        stripped = line.strip()
        if depth == 1:
            match = re.match(r"^([A-Z][A-Za-z0-9_]*)\s*(?:\{|,|$)", stripped)
            if match:
                variants.append(match.group(1))
        depth += line.count("{") - line.count("}")
    return variants


def parse_remote_channel_ops(personal_text: str) -> list[str]:
    # Locate the channel allowlist match inside `async fn agent(...)`.
    match = re.search(
        r"if\s+!matches!\(\s*req\.op\.as_str\(\)\s*,\s*([^)]+)\)",
        personal_text,
        re.DOTALL,
    )
    if not match:
        return []
    return re.findall(r'"([a-z0-9_]+)"', match.group(1))


def check_daemon_im_bridge_parity(
    protocol_text: str,
    personal_text: str,
    im_bridge_text: str,
) -> list[str]:
    errors: list[str] = []
    variants = parse_daemon_command_variants(protocol_text)
    if not variants:
        return [f"{PROTOCOL_REL}: could not parse `pub enum DaemonCommand` variants"]

    known = set(IM_BRIDGE_MAPPED_COMMANDS) | set(IM_BRIDGE_LOCAL_ONLY_COMMANDS)
    overlap = set(IM_BRIDGE_MAPPED_COMMANDS) & set(IM_BRIDGE_LOCAL_ONLY_COMMANDS)
    if overlap:
        errors.append(
            "DaemonCommand variant(s) listed in both mapped and local-only sets: "
            + ", ".join(sorted(overlap))
        )

    missing = [v for v in variants if v not in known]
    if missing:
        errors.append(
            "New DaemonCommand variant(s) missing from IM-bridge parity registry: "
            + ", ".join(missing)
            + "\n    wire the command into `teshi-im-bridge` + `IM_BRIDGE_MAPPED_COMMANDS` "
            "or explicitly justify it in `IM_BRIDGE_LOCAL_ONLY_COMMANDS` in scripts/check-acp-gates.py"
        )

    stale = sorted(known - set(variants))
    if stale:
        errors.append(
            "Stale DaemonCommand parity entry(ies) no longer in protocol.rs: "
            + ", ".join(stale)
        )

    remote_ops = parse_remote_channel_ops(personal_text)
    if not remote_ops:
        errors.append(f"{PERSONAL_REL}: could not locate remote-channel allowed ops list")
    else:
        for variant, op in sorted(IM_BRIDGE_MAPPED_COMMANDS.items()):
            if op not in remote_ops:
                errors.append(
                    f"{PERSONAL_REL}: mapped op `{op}` for `{variant}` is not allowed on remote channels"
                )
        for op in remote_ops:
            if f'"op":"{op}"' not in im_bridge_text and f'"op": "{op}"' not in im_bridge_text:
                errors.append(
                    f"{IM_BRIDGE_REL}: remote-channel op `{op}` is enabled in personal.rs "
                    "but never emitted by teshi-im-bridge"
                )

    return errors


def _has_test_fn(text: str, fn_name: str, require_ignore: bool) -> bool:
    fn_re = re.compile(rf"^\s*(?:async\s+)?fn\s+{re.escape(fn_name)}\s*\(")
    lines = text.splitlines()
    for idx, line in enumerate(lines):
        if not fn_re.match(line):
            continue
        if not require_ignore:
            return True
        # Walk upwards across attributes, doc comments, and blank lines immediately above `fn`.
        attrs: list[str] = []
        cursor = idx - 1
        while cursor >= 0:
            prev = lines[cursor].strip()
            if not prev or prev.startswith("///"):
                cursor -= 1
                continue
            if prev.startswith("#["):
                attrs.append(prev)
                cursor -= 1
                continue
            break
        has_test = any(
            a.startswith("#[test]") or a.startswith("#[tokio::test")
            for a in attrs
        )
        has_ignore = any(a.startswith("#[ignore") for a in attrs)
        if has_test and has_ignore:
            return True
    return False


def check_acp_live_coverage(repo_root: Path) -> list[str]:
    errors: list[str] = []
    for entry in ACP_LIVE_COVERAGE:
        cap = entry["capability"]
        for role, file_key, test_key, require_ignore in (
            ("fake", "fake_file", "fake_test", False),
            ("live", "live_file", "live_test", True),
        ):
            rel = entry[file_key]
            fn_name = entry[test_key]
            path = repo_root / rel
            if not path.is_file():
                errors.append(f"ACP capability `{cap}` missing {role} test file: {rel}")
                continue
            text = path.read_text(encoding="utf-8")
            if not _has_test_fn(text, fn_name, require_ignore=require_ignore):
                qualifier = "#[ignore] test" if require_ignore else "test"
                errors.append(
                    f"ACP capability `{cap}` missing {role} {qualifier} `fn {fn_name}` in {rel}"
                )
    return errors


def discover_app_binaries(repo_root: Path) -> tuple[dict[str, list[str]], list[str]]:
    """Return `({pkg_name: [bin_names...]}, errors)` for every workspace member under `apps/`."""
    errors: list[str] = []
    cargo_toml = tomllib.loads((repo_root / CARGO_TOML_REL).read_text(encoding="utf-8"))
    members = cargo_toml.get("workspace", {}).get("members", [])
    apps: dict[str, list[str]] = {}
    for member in members:
        if not member.startswith("apps/"):
            continue
        manifest_path = repo_root / member / "Cargo.toml"
        if not manifest_path.is_file():
            errors.append(f"Workspace app member missing Cargo.toml: {member}")
            continue
        manifest = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
        pkg_name = manifest["package"]["name"]
        bins = manifest.get("bin", [])
        if bins:
            bin_names = [b["name"] for b in bins if "name" in b]
        else:
            bin_names = [pkg_name]
        apps[pkg_name] = bin_names
    return apps, errors


def check_release_app_packaging(repo_root: Path) -> list[str]:
    apps, errors = discover_app_binaries(repo_root)
    release_text = (repo_root / RELEASE_YML_REL).read_text(encoding="utf-8")
    manifest_path = repo_root / UPDATE_MANIFEST_REL
    manifest_text = manifest_path.read_text(encoding="utf-8") if manifest_path.is_file() else ""

    stale = sorted(set(UNSHIPPED_APP_PACKAGES) - set(apps))
    if stale:
        errors.append(
            "Stale UNSHIPPED_APP_PACKAGES entry(ies) no longer in workspace: "
            + ", ".join(stale)
        )

    for pkg_name, bin_names in sorted(apps.items()):
        if pkg_name in UNSHIPPED_APP_PACKAGES:
            continue
        for bin_name in bin_names:
            if f"--bin {bin_name}" not in release_text:
                errors.append(
                    f"{RELEASE_YML_REL}: workspace app `{pkg_name}` (bin `{bin_name}`) is not built "
                    "in release workflow (add `--bin` + packaging or justify in UNSHIPPED_APP_PACKAGES)"
                )
            if bin_name not in FULL_RELEASE_ONLY_BINARIES:
                if f"{bin_name}.exe" not in release_text:
                    errors.append(
                        f"{RELEASE_YML_REL}: shipped binary `{bin_name}.exe` missing from Windows packaging"
                    )
                if manifest_text and f'"{bin_name}"' not in manifest_text:
                    errors.append(
                        f"{UPDATE_MANIFEST_REL}: shipped binary `{bin_name}` missing from bundle manifest"
                    )
    return errors


def check_repo(repo_root: Path) -> list[str]:
    errors: list[str] = []
    protocol_text = (repo_root / PROTOCOL_REL).read_text(encoding="utf-8")
    personal_text = (repo_root / PERSONAL_REL).read_text(encoding="utf-8")
    im_bridge_text = (repo_root / IM_BRIDGE_REL).read_text(encoding="utf-8")

    errors.extend(check_daemon_im_bridge_parity(protocol_text, personal_text, im_bridge_text))
    errors.extend(check_acp_live_coverage(repo_root))
    errors.extend(check_release_app_packaging(repo_root))
    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo-root", type=Path, default=ROOT)
    args = parser.parse_args(argv)
    errors = check_repo(args.repo_root.resolve())
    if errors:
        print("ACP architecture & packaging gates failed:", file=sys.stderr)
        for error in errors:
            print(f"  - {error}", file=sys.stderr)
        return 1
    print("ACP architecture & packaging gates passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
