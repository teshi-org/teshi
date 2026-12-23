#!/usr/bin/env python3
"""Local diff-triggered live ACP verification gate.

When ACP, daemon, or IM-bridge code changes relative to the base branch, runs
the opt-in real-agent ACP suites (`live_acp_interjection` and
`live_acp_im_bridge`) against the developer's locally configured ACP stdio
agent.

Configuration (strictly user-local, never committed to git):
1. Environment variables:
   - `TESHI_LIVE_ACP_PROGRAM` (executable path or command on PATH)
   - `TESHI_LIVE_ACP_ARGS_JSON` (optional JSON array, default `["acp"]`)
   - `TESHI_LIVE_ACP_TIMEOUT_SECS` (optional integer, default `120`)
2. Or a user-local JSON file at `$TESHI_LIVE_ACP_CONFIG` or
   `~/.config/teshi/live-acp.json` (on Windows also `%APPDATA%/teshi/live-acp.json`):
   `{"program": "/abs/path/to/local-acp-agent", "args": ["acp"], "timeout_secs": 120}`

In CI (`CI=true` / `GITHUB_ACTIONS=true`), this gate skips cleanly because CI
runners do not host a local model. On a local workstation with ACP changes, it
fails closed unless a local agent is configured or `TESHI_ALLOW_SKIP_LIVE_ACP=1`
is explicitly set. Passed runs are cached by working-tree snapshot + agent
fingerprint inside Git's common directory so unchanged trees do not re-run.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent
if str(Path(__file__).resolve().parent) not in sys.path:
    sys.path.insert(0, str(Path(__file__).resolve().parent))

import preflight_stamp  # noqa: E402

ACP_STAMP_FILENAME = "teshi-live-acp-stamps.json"
MAX_STAMP_ENTRIES = 16

ACP_IMPACT_PREFIXES = (
    "crates/teshi-acp/",
    "crates/teshi-agent-runtime/",
    "crates/teshi-agent-daemon/",
    "apps/teshi-im-bridge/",
)

ACP_IMPACT_FILES = {
    "crates/teshi-tui/src/cli/agent.rs",
    "crates/teshi-tui/src/daemon_bridge.rs",
    "apps/teshi-cli/tests/assistant.rs",
    "apps/teshi-cli/tests/live_acp_im_bridge.rs",
    "scripts/run-local-acp-gate.py",
}


def _clean_git_env() -> dict[str, str]:
    env = dict(os.environ)
    for var in (
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_PREFIX",
        "CARGO",
        "CARGO_TARGET_DIR",
        "CARGO_MANIFEST_DIR",
        "CARGO_MANIFEST_PATH",
        "RUSTC",
        "RUSTUP_TOOLCHAIN",
    ):
        env.pop(var, None)
    return env


def _git_lines(repo_root: Path, *args: str) -> list[str] | None:
    try:
        proc = subprocess.run(
            ["git", "-c", "core.quotepath=false", *args],
            cwd=str(repo_root),
            env=_clean_git_env(),
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
        )
    except OSError:
        return None
    if proc.returncode != 0:
        return None
    return [line.strip().replace("\\", "/") for line in proc.stdout.splitlines() if line.strip()]


def resolve_base_ref(repo_root: Path, explicit_base: str | None) -> str | None:
    if explicit_base:
        return explicit_base
    gh_base = os.environ.get("GITHUB_BASE_REF", "").strip()
    candidates = []
    if gh_base:
        candidates.extend([f"origin/{gh_base}", gh_base])
    candidates.extend(["origin/main", "main", "HEAD"])
    for ref in candidates:
        lines = _git_lines(repo_root, "merge-base", ref, "HEAD")
        if lines:
            return lines[0]
    lines = _git_lines(repo_root, "rev-parse", "--verify", "HEAD")
    return lines[0] if lines else None


def collect_changed_files(repo_root: Path, explicit_base: str | None = None) -> list[str] | None:
    base = resolve_base_ref(repo_root, explicit_base)
    if base is None:
        return None
    changed: set[str] = set()
    for args in (
        ("diff", "--no-renames", "--name-only", f"{base}...HEAD"),
        ("diff", "--no-renames", "--name-only", "--cached"),
        ("diff", "--no-renames", "--name-only"),
        ("ls-files", "--others", "--exclude-standard"),
    ):
        lines = _git_lines(repo_root, *args)
        if lines is None:
            return None
        changed.update(lines)
    return sorted(changed)


def is_acp_impacting_path(path: str) -> bool:
    normalized = path.replace("\\", "/").lstrip("./")
    if normalized in ACP_IMPACT_FILES:
        return True
    return any(normalized.startswith(prefix) for prefix in ACP_IMPACT_PREFIXES)


def find_acp_impacting_files(changed_files: list[str] | None) -> tuple[bool, list[str]]:
    if changed_files is None:
        return True, ["<git diff unavailable; failing closed>"]
    matches = [path for path in changed_files if is_acp_impacting_path(path)]
    return bool(matches), matches


def default_config_paths(env: dict[str, str] | None = None) -> list[Path]:
    source = os.environ if env is None else env
    override = source.get("TESHI_LIVE_ACP_CONFIG", "").strip()
    if override:
        return [Path(override).expanduser()]
    paths = [Path.home() / ".config" / "teshi" / "live-acp.json"]
    appdata = source.get("APPDATA", "").strip()
    if appdata:
        paths.append(Path(appdata) / "teshi" / "live-acp.json")
    return paths


def resolve_live_acp_config(
    env: dict[str, str] | None = None,
    config_file: Path | None = None,
) -> dict[str, str] | None:
    """Resolve local ACP agent config from explicit --config, env, or user-local JSON."""
    source = os.environ if env is None else env
    if config_file is None:
        program = source.get("TESHI_LIVE_ACP_PROGRAM", "").strip()
        if program:
            args_json = source.get("TESHI_LIVE_ACP_ARGS_JSON", "").strip() or '["acp"]'
            timeout = source.get("TESHI_LIVE_ACP_TIMEOUT_SECS", "").strip() or "120"
            return {
                "program": program,
                "args_json": args_json,
                "timeout_secs": timeout,
                "source": "env",
            }
    candidates = [config_file] if config_file is not None else default_config_paths(source)
    chosen = next((p for p in candidates if p is not None and p.is_file()), None)
    if chosen is None:
        return None
    data = json.loads(chosen.read_text(encoding="utf-8"))
    if not isinstance(data, dict):
        raise ValueError(f"{chosen}: config root must be a JSON object")
    program = str(data.get("program", "")).strip()
    if not program:
        raise ValueError(f"{chosen}: missing non-empty `program` field")
    args = data.get("args", ["acp"])
    if not isinstance(args, list) or not all(isinstance(a, str) for a in args):
        raise ValueError(f"{chosen}: `args` must be a JSON array of strings")
    raw_timeout = data.get("timeout_secs", 120)
    if raw_timeout is None or isinstance(raw_timeout, bool):
        raise ValueError(f"{chosen}: `timeout_secs` must be a positive integer")
    timeout = str(int(raw_timeout))
    return {
        "program": program,
        "args_json": json.dumps(args),
        "timeout_secs": timeout,
        "source": str(chosen),
    }


def config_fingerprint(cfg: dict[str, str]) -> str:
    payload = json.dumps(
        {
            "program": cfg["program"],
            "args_json": cfg["args_json"],
        },
        sort_keys=True,
    )
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()[:16]


def _stamp_path(repo_root: Path) -> Path | None:
    common = preflight_stamp.resolve_git_common_dir(repo_root)
    return (common / ACP_STAMP_FILENAME) if common is not None else None


def check_live_stamp(repo_root: Path, tree_sha: str | None, cfg_fp: str) -> bool:
    if not tree_sha:
        return False
    path = _stamp_path(repo_root)
    if path is None or not path.is_file():
        return False
    try:
        entries = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return False
    return isinstance(entries, list) and any(
        isinstance(item, dict) and item.get("tree") == tree_sha and item.get("cfg") == cfg_fp
        for item in entries
    )


def record_live_stamp(repo_root: Path, tree_sha: str | None, cfg_fp: str) -> None:
    if not tree_sha:
        return
    path = _stamp_path(repo_root)
    if path is None:
        return
    with preflight_stamp._stamp_lock(path) as acquired:
        if not acquired:
            return
        entries: list[dict[str, str]] = []
        if path.is_file():
            try:
                loaded = json.loads(path.read_text(encoding="utf-8"))
                if isinstance(loaded, list):
                    entries = [e for e in loaded if isinstance(e, dict)]
            except (OSError, ValueError):
                entries = []
        entries = [e for e in entries if not (e.get("tree") == tree_sha and e.get("cfg") == cfg_fp)]
        entries.append({"tree": tree_sha, "cfg": cfg_fp})
        entries = entries[-MAX_STAMP_ENTRIES:]
        payload = json.dumps(entries, indent=2) + "\n"
        tmp_path: Path | None = None
        try:
            path.parent.mkdir(parents=True, exist_ok=True)
            with tempfile.NamedTemporaryFile(
                mode="w",
                encoding="utf-8",
                dir=str(path.parent),
                prefix=f".{path.name}.",
                suffix=".tmp",
                delete=False,
            ) as tmp:
                tmp_path = Path(tmp.name)
                tmp.write(payload)
                tmp.flush()
                os.fsync(tmp.fileno())
            os.replace(tmp_path, path)
        except OSError:
            if tmp_path is not None:
                try:
                    tmp_path.unlink(missing_ok=True)
                except OSError:
                    pass


def run_live_suites(repo_root: Path, cfg: dict[str, str]) -> int:
    env = _clean_git_env()
    env["TESHI_LIVE_ACP_PROGRAM"] = cfg["program"]
    env["TESHI_LIVE_ACP_ARGS_JSON"] = cfg["args_json"]
    env["TESHI_LIVE_ACP_TIMEOUT_SECS"] = cfg["timeout_secs"]

    commands = [
        ["cargo", "build", "--locked", "--bin", "teshi", "--bin", "teshi-im-bridge"],
        [
            "cargo",
            "test",
            "--locked",
            "-p",
            "teshi-agent-daemon",
            "--test",
            "live_acp_interjection",
            "--",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ],
        [
            "cargo",
            "test",
            "--locked",
            "-p",
            "teshi-cli",
            "--test",
            "live_acp_im_bridge",
            "--",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ],
    ]
    started = time.monotonic()
    for cmd in commands:
        print(f":: live-acp-gate: {' '.join(cmd)}", flush=True)
        proc = subprocess.run(cmd, cwd=str(repo_root), env=env, check=False)
        if proc.returncode != 0:
            print(
                f"live-acp-gate: FAILED ({' '.join(cmd)}, exit {proc.returncode})",
                file=sys.stderr,
            )
            return proc.returncode
    elapsed = time.monotonic() - started
    print(f"live-acp-gate: OK ({elapsed:.1f}s)")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo-root", type=Path, default=ROOT)
    parser.add_argument("--mode", choices=("auto", "always", "never"), default="auto")
    parser.add_argument("--base", default=None)
    parser.add_argument("--config", type=Path, default=None)
    parser.add_argument("--force", action="store_true")
    args = parser.parse_args(argv)

    repo_root = args.repo_root.resolve()
    env = dict(os.environ)

    if args.mode == "never":
        print("live-acp-gate: skipped (--mode never)")
        return 0

    if preflight_stamp.is_ci_env(env):
        print("live-acp-gate: skipped in CI (no local ACP model)")
        return 0

    if args.mode == "auto":
        changed = collect_changed_files(repo_root, args.base)
        should_run, matches = find_acp_impacting_files(changed)
        if not should_run:
            print("live-acp-gate: skipped (no ACP/daemon/IM-bridge changes)")
            return 0
        preview = ", ".join(matches[:5]) + (" ..." if len(matches) > 5 else "")
        print(f"live-acp-gate: triggered by {len(matches)} file(s): {preview}")

    try:
        cfg = resolve_live_acp_config(env=env, config_file=args.config)
    except (ValueError, TypeError) as exc:
        print(f"live-acp-gate: invalid local ACP config: {exc}", file=sys.stderr)
        return 1

    if cfg is None:
        if preflight_stamp.is_truthy(env.get("TESHI_ALLOW_SKIP_LIVE_ACP")):
            print("live-acp-gate: skipped (TESHI_ALLOW_SKIP_LIVE_ACP=1 and no local ACP configured)")
            return 0
        print(
            "live-acp-gate: ACP/daemon/IM-bridge files changed, but no local ACP agent is configured.\n"
            "  Configure ~/.config/teshi/live-acp.json (or set TESHI_LIVE_ACP_PROGRAM),\n"
            "  e.g. {\"program\": \"/abs/path/to/local-acp-agent\", \"args\": [\"acp\"]}.\n"
            "  To explicitly bypass on a machine without a local ACP agent, set TESHI_ALLOW_SKIP_LIVE_ACP=1.",
            file=sys.stderr,
        )
        return 1

    tree_sha = preflight_stamp.compute_working_tree_sha(repo_root)
    cfg_fp = config_fingerprint(cfg)
    if not args.force and not preflight_stamp.is_forced(env, False):
        if check_live_stamp(repo_root, tree_sha, cfg_fp):
            print("live-acp-gate: cached pass for current working tree")
            return 0

    code = run_live_suites(repo_root, cfg)
    if code == 0:
        end_tree = preflight_stamp.compute_working_tree_sha(repo_root)
        if tree_sha and end_tree == tree_sha:
            record_live_stamp(repo_root, tree_sha, cfg_fp)
    return code


if __name__ == "__main__":
    raise SystemExit(main())
