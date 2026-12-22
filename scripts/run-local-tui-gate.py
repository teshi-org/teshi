#!/usr/bin/env python3
"""Run Teshi's terminal PTY acceptance suite locally in parallel across shards.

Mirrors the `tui-build` + `tui-shards` jobs in `.github/workflows/ci.yml` using
the exact same `scripts/run-ci-suite.py` inventory and isolation setup, but:
- compiles once (`prepare`), then runs all selected shards concurrently,
- defaults to `--retries 0` so deterministic UI regressions fail fast,
- executes every shard to completion and prints one consolidated failure report
  with exact single-test reproduction commands,
- supports `--mode auto` to trigger automatically whenever TUI/CLI/runtime/feature
  files changed relative to the base branch (or working tree).
"""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent
if str(Path(__file__).resolve().parent) not in sys.path:
    sys.path.insert(0, str(Path(__file__).resolve().parent))

import ci_suite as suite  # noqa: E402

TUI_IMPACT_PREFIXES = (
    "crates/teshi-tui/",
    "crates/teshi-tui-runner/",
    "apps/teshi-cli/",
    "apps/teshi-daemon/",
    "crates/teshi-core/",
    "crates/teshi-engine/",
    "crates/teshi-agent/",
    "crates/teshi-agent-runtime/",
    "crates/teshi-agent-daemon/",
    "crates/teshi-acp/",
    "crates/teshi-browser-broker/",
    "crates/teshi-web-protocol/",
    "crates/teshi-replay-evidence/",
    "crates/teshi-update/",
    "crates/teshi-update-ui/",
    "features/",
)

TUI_IMPACT_FILES = {
    ".github/terminal-partitions.json",
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "scripts/ci_suite.py",
    "scripts/ci_process.py",
    "scripts/run-ci-suite.py",
    "scripts/run-ci-command.py",
    "scripts/run-local-tui-gate.py",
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
    """Return sorted repo-relative paths changed vs base plus staged/unstaged/untracked files.

    Returns `None` when Git history cannot be queried so callers fail closed.
    """
    base = resolve_base_ref(repo_root, explicit_base)
    if base is None:
        return None
    changed: set[str] = set()
    diff_groups = [
        ("diff", "--no-renames", "--name-only", f"{base}...HEAD"),
        ("diff", "--no-renames", "--name-only", "--cached"),
        ("diff", "--no-renames", "--name-only"),
        ("ls-files", "--others", "--exclude-standard"),
    ]
    for args in diff_groups:
        lines = _git_lines(repo_root, *args)
        if lines is None:
            return None
        changed.update(lines)
    return sorted(changed)


def is_tui_impacting_path(path: str) -> bool:
    normalized = path.replace("\\", "/").lstrip("./")
    if normalized in TUI_IMPACT_FILES:
        return True
    return any(normalized.startswith(prefix) for prefix in TUI_IMPACT_PREFIXES)


def find_tui_impacting_files(changed_files: list[str] | None) -> tuple[bool, list[str]]:
    """Return `(should_run, matching_files)`. Fails closed (`True`) if changed files are unknown."""
    if changed_files is None:
        return True, ["<git diff unavailable; failing closed>"]
    matches = [path for path in changed_files if is_tui_impacting_path(path)]
    return bool(matches), matches


def default_shards() -> list[str]:
    return ["directory", *suite.terminal_shard_names()]


def _should_use_xvfb(shard: str, env: dict[str, str]) -> bool:
    if sys.platform != "linux" or not suite.is_terminal_shard(shard):
        return False
    # `arboard` in `teshi-tui-runner` uses the X11 clipboard backend, so a live
    # X11 DISPLAY (or Xvfb) is required even when WAYLAND_DISPLAY is set.
    if env.get("DISPLAY"):
        return False
    return shutil.which("xvfb-run") is not None


def _run_shard(
    shard: str,
    inventory_path: Path,
    artifacts_root: Path,
    retries: int,
    xvfb_display_base: int = 100,
) -> dict[str, object]:
    shard_artifacts = artifacts_root / shard
    shard_artifacts.mkdir(parents=True, exist_ok=True)
    cmd = [
        sys.executable,
        str(ROOT / "scripts" / "run-ci-suite.py"),
        shard,
        "--inventory",
        str(inventory_path),
        "--artifacts",
        str(shard_artifacts),
        "--retries",
        str(retries),
    ]
    env = _clean_git_env()
    env["PYTHONUTF8"] = "1"
    if suite.is_terminal_shard(shard):
        env["TESHI_LOCALE"] = "en"
    else:
        env.pop("TESHI_LOCALE", None)
    if _should_use_xvfb(shard, env):
        # Distinct starting display numbers prevent parallel xvfb-run -a
        # invocations from colliding on :99 before Xvfb binds its socket.
        cmd = ["xvfb-run", "-a", "-n", str(xvfb_display_base), *cmd]

    started = time.monotonic()
    proc = subprocess.run(
        cmd,
        cwd=str(ROOT),
        env=env,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    elapsed = time.monotonic() - started

    log_path = shard_artifacts / "local-runner.log"
    log_path.write_text(
        (proc.stdout or "") + ("\n--- STDERR ---\n" + proc.stderr if proc.stderr else ""),
        encoding="utf-8",
    )

    failed_tests: list[tuple[str, str]] = []
    exec_path = shard_artifacts / "execution.json"
    if exec_path.is_file():
        try:
            execution = json.loads(exec_path.read_text(encoding="utf-8"))
        except json.JSONDecodeError:
            execution = {}
        for target in execution.get("targets", []):
            target_id = str(target.get("id", "unknown"))
            for item in target.get("tests", []):
                if item.get("result") == "FAILED":
                    failed_tests.append((target_id, str(item.get("name", ""))))
        if not failed_tests and execution.get("errors"):
            for err in execution["errors"]:
                failed_tests.append((shard, str(err)))

    return {
        "shard": shard,
        "returncode": proc.returncode,
        "elapsed": elapsed,
        "failed_tests": failed_tests,
        "log_path": log_path,
        "stderr_tail": (proc.stderr or proc.stdout or "").strip().splitlines()[-12:],
    }


def _repro_command(target_id: str, test_name: str, teshi_bin: Path, inventory_path: Path) -> str:
    if target_id.startswith("test:"):
        module = target_id.split(":", 1)[1]
        if os.name == "nt":
            return (
                f"$env:TESHI_LOCALE='en'; $env:TESHI_SELF_TEST_BIN='{teshi_bin}'; "
                f"cargo test --manifest-path crates/teshi-tui-runner/Cargo.toml --locked "
                f"--test {module} -- --ignored --exact {test_name} --nocapture"
            )
        return (
            f"TESHI_LOCALE=en TESHI_SELF_TEST_BIN='{teshi_bin}' "
            f"cargo test --manifest-path crates/teshi-tui-runner/Cargo.toml --locked "
            f"--test {module} -- --ignored --exact {test_name} --nocapture"
        )
    return f"python scripts/run-ci-suite.py {target_id} --inventory '{inventory_path}'"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--mode",
        choices=("auto", "always", "never"),
        default="auto",
        help="When to run PTY acceptance tests: auto (when TUI-impacting files changed), always, or never.",
    )
    parser.add_argument(
        "--shards",
        default="",
        help="Comma-separated shard subset (defaults to directory + all terminal-* shards).",
    )
    parser.add_argument(
        "--jobs",
        type=int,
        default=0,
        help="Maximum concurrent shards (0 = run all selected shards in parallel).",
    )
    parser.add_argument(
        "--retries",
        type=int,
        default=0,
        help="Flaky test retries per shard (default 0 locally for fast failure).",
    )
    parser.add_argument(
        "--artifacts",
        type=Path,
        default=ROOT / ".teshi" / "artifacts" / "local-tui-gate",
        help="Parent directory for per-run inventory and shard logs.",
    )
    parser.add_argument(
        "--base",
        default=None,
        help="Git base ref for --mode auto change detection.",
    )
    parser.add_argument(
        "--check-impact",
        action="store_true",
        help="Only print whether the current working tree triggers the TUI gate and exit 0.",
    )
    args = parser.parse_args(argv)

    if args.mode == "never":
        print("local-tui-gate: skipped (--mode never)")
        return 0

    if args.mode == "auto" or args.check_impact:
        changed = collect_changed_files(ROOT, explicit_base=args.base)
        should_run, matches = find_tui_impacting_files(changed)
        if args.check_impact:
            if should_run:
                print(f"local-tui-gate: WOULD RUN ({len(matches)} impacting file(s)):")
                for item in matches[:20]:
                    print(f"  - {item}")
                if len(matches) > 20:
                    print(f"  ... and {len(matches) - 20} more")
            else:
                print("local-tui-gate: WOULD SKIP (no TUI/terminal-impacting changes)")
            return 0
        if not should_run:
            print("local-tui-gate: skipped (no TUI/terminal-impacting changes vs base)")
            return 0
        preview = ", ".join(matches[:5])
        extra = f" (+{len(matches) - 5} more)" if len(matches) > 5 else ""
        print(f"local-tui-gate: triggered by {len(matches)} impacting file(s): {preview}{extra}")

    all_shards = default_shards()
    if args.shards.strip():
        requested = [item.strip() for item in args.shards.split(",") if item.strip()]
        unknown = [item for item in requested if item not in all_shards]
        if unknown:
            print(
                f"local-tui-gate: unknown shard(s): {', '.join(unknown)} (valid: {', '.join(all_shards)})",
                file=sys.stderr,
            )
            return 2
        shards = requested
    else:
        shards = all_shards

    artifacts_parent = args.artifacts.resolve()
    artifacts_parent.mkdir(parents=True, exist_ok=True)
    artifacts_root = Path(tempfile.mkdtemp(prefix="run-", dir=artifacts_parent))
    print(f":: local-tui-gate: artifacts: {artifacts_root}", flush=True)
    build_artifacts = artifacts_root / "build"
    build_artifacts.mkdir(parents=True, exist_ok=True)

    total_started = time.monotonic()
    print(":: local-tui-gate: preparing teshi + teshi-tui-runner binaries ...")
    prepare_env = _clean_git_env()
    prepare_env["PYTHONUTF8"] = "1"
    # Keep the caller's dev debuginfo setting so `prepare` reuses artifacts just
    # built by `preflight` / local `cargo test` instead of triggering a full rebuild.
    prep = subprocess.run(
        [
            sys.executable,
            str(ROOT / "scripts" / "run-ci-suite.py"),
            "prepare",
            "--artifacts",
            str(build_artifacts),
        ],
        cwd=str(ROOT),
        env=prepare_env,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    prepare_log = build_artifacts / "prepare.log"
    prepare_log.write_text(
        (prep.stdout or "") + ("\n--- STDERR ---\n" + prep.stderr if prep.stderr else ""),
        encoding="utf-8",
    )
    if prep.returncode != 0:
        print(
            f"local-tui-gate: prepare failed (exit {prep.returncode}); see {prepare_log}",
            file=sys.stderr,
        )
        tail = (prep.stderr or prep.stdout or "").strip().splitlines()[-20:]
        for line in tail:
            print(f"  {line}", file=sys.stderr)
        return prep.returncode

    inventory_path = build_artifacts / "inventory.json"
    inventory = json.loads(inventory_path.read_text(encoding="utf-8"))
    teshi_bin = ROOT / inventory["binaries"]["teshi"]

    max_workers = args.jobs if args.jobs > 0 else min(len(shards), max(1, os.cpu_count() or 1))
    if (
        sys.platform == "linux"
        and any(suite.is_terminal_shard(s) for s in shards)
        and not os.environ.get("DISPLAY")
        and shutil.which("xvfb-run") is None
    ):
        print(
            ":: local-tui-gate: warning: DISPLAY is unset and xvfb-run is not installed; "
            "X11 clipboard tests (chat_selection) require DISPLAY or xvfb-run "
            "(e.g. `sudo pacman -S xorg-server-xvfb` / `sudo apt install xvfb`).",
            file=sys.stderr,
        )
    print(
        f":: local-tui-gate: running {len(shards)} shard(s) in parallel "
        f"(workers={max_workers}, retries={args.retries}): {', '.join(shards)}"
    )

    results_by_shard: dict[str, dict[str, object]] = {}
    with ThreadPoolExecutor(max_workers=max_workers) as pool:
        future_map = {
            pool.submit(
                _run_shard,
                shard,
                inventory_path,
                artifacts_root,
                args.retries,
                100 + idx * 10,
            ): shard
            for idx, shard in enumerate(shards)
        }
        for future in as_completed(future_map):
            res = future.result()
            shard = str(res["shard"])
            results_by_shard[shard] = res
            status = "PASS" if res["returncode"] == 0 else "FAIL"
            print(f"   [{status}] {shard} ({res['elapsed']:.1f}s)")

    total_elapsed = time.monotonic() - total_started
    failures = [results_by_shard[s] for s in shards if results_by_shard[s]["returncode"] != 0]

    if failures:
        print(
            f"\nlocal-tui-gate: FAILED ({len(failures)}/{len(shards)} shard(s) failed in {total_elapsed:.1f}s)",
            file=sys.stderr,
        )
        for res in failures:
            shard = str(res["shard"])
            print(f"\n-- Shard {shard} (log: {res['log_path']}) --", file=sys.stderr)
            failed_tests = res["failed_tests"]
            if failed_tests:
                for target_id, test_name in failed_tests:
                    print(f"  FAIL  {target_id}::{test_name}", file=sys.stderr)
                    print(
                        f"        Repro: {_repro_command(target_id, test_name, teshi_bin, inventory_path)}",
                        file=sys.stderr,
                    )
            else:
                for line in res["stderr_tail"]:
                    print(f"  {line}", file=sys.stderr)
        return 1

    print(
        f"local-tui-gate: OK ({len(shards)} shard(s) passed in {total_elapsed:.1f}s; "
        f"artifacts: {artifacts_root})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
