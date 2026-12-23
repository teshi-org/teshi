"""Content-addressed pass stamps for local preflight runs.

Records successful `scripts/preflight.sh` and `scripts/preflight.ps1` runs
keyed by the exact Git working-tree snapshot SHA, toolchain versions, and
check mode inside Git's common directory. When `.githooks/pre-push` or a manual
invocation runs against the same verified snapshot, preflight can return
immediately instead of repeating full Cargo test and Clippy builds.
"""

from __future__ import annotations

import argparse
from contextlib import contextmanager
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
from typing import Any, Iterator

STAMP_SCHEMA_VERSION = 2
STAMP_FILENAME = "teshi-preflight-stamps.json"
MAX_STAMP_ENTRIES = 32
LOCK_TIMEOUT_SECONDS = 2.0
LOCK_POLL_SECONDS = 0.025
STALE_LOCK_SECONDS = 30.0
IO_RETRY_ATTEMPTS = 6
IO_RETRY_DELAY_SECONDS = 0.02
VALID_MODES = ("full", "no-terminal", "no-tests")
MODE_RANK = {"no-tests": 0, "no-terminal": 1, "full": 2}
GIT_ENV_VARS_TO_STRIP = (
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_PREFIX",
)
ENV_FINGERPRINT_KEYS = (
    "schema_version",
    "platform",
    "python_minor",
    "rustc",
    "cargo",
    "rustflags",
    "cargo_encoded_rustflags",
)


def is_truthy(value: str | None) -> bool:
    """Return True when an environment variable value represents an enabled flag."""
    if value is None:
        return False
    return value.strip().lower() in ("1", "true", "yes", "on")


def is_ci_env(env: dict[str, str]) -> bool:
    """Return True when running inside CI, where local stamps must not skip checks."""
    return is_truthy(env.get("CI")) or is_truthy(env.get("GITHUB_ACTIONS"))


def is_forced(env: dict[str, str], force_flag: bool) -> bool:
    """Return True when the caller explicitly requested a full re-run."""
    return force_flag or is_truthy(env.get("TESHI_PREFLIGHT_FORCE"))


def _clean_git_env(base_env: dict[str, str] | None = None) -> dict[str, str]:
    env = dict(os.environ if base_env is None else base_env)
    for key in GIT_ENV_VARS_TO_STRIP:
        env.pop(key, None)
    return env


def _format_git_alternate_dir(path: str) -> str:
    """Quote an alternate object directory entry when it contains separators or quotes."""
    if os.pathsep in path or '"' in path or "\\" in path:
        escaped = path.replace("\\", "\\\\").replace('"', '\\"')
        return f'"{escaped}"'
    return path


def _run_stdout(
    args: list[str],
    cwd: Path,
    env: dict[str, str] | None = None,
) -> str | None:
    try:
        result = subprocess.run(
            args,
            cwd=str(cwd),
            env=env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
        )
    except OSError:
        return None
    if result.returncode != 0:
        return None
    output = result.stdout.strip()
    return output or None


def resolve_git_common_dir(repo_root: Path) -> Path | None:
    """Resolve Git's common directory for this repository or worktree."""
    raw = _run_stdout(
        ["git", "rev-parse", "--git-common-dir"],
        cwd=repo_root,
        env=_clean_git_env(),
    )
    if not raw:
        return None
    path = Path(raw)
    if not path.is_absolute():
        path = (repo_root / path).resolve()
    return path


def _resolve_git_path(repo_root: Path, git_path: str, git_env: dict[str, str]) -> Path | None:
    raw = _run_stdout(
        ["git", "rev-parse", "--git-path", git_path],
        cwd=repo_root,
        env=git_env,
    )
    if not raw:
        return None
    path = Path(raw)
    if not path.is_absolute():
        path = (repo_root / path).resolve()
    return path


def compute_working_tree_sha(repo_root: Path) -> str | None:
    """Compute the exact Git tree SHA of the working tree without mutating Git state.

    Copies the current index into a temporary file so Git reuses its stat cache,
    redirects new object writes to a temporary object directory backed by the
    real objects dir as an alternate, stages all tracked and non-ignored
    untracked files into that temporary index, and writes a tree object hash.
    The real index, object store, and working tree remain untouched.
    """
    git_env = _clean_git_env()
    real_index = _resolve_git_path(repo_root, "index", git_env)
    real_objects = _resolve_git_path(repo_root, "objects", git_env)
    if real_index is None or real_objects is None:
        return None

    with tempfile.TemporaryDirectory(prefix="teshi-preflight-index-") as tmpdir:
        tmp_dir = Path(tmpdir)
        tmp_index = tmp_dir / "index"
        tmp_objects = tmp_dir / "objects"
        tmp_objects.mkdir(parents=True, exist_ok=True)

        if real_index.is_file():
            try:
                shutil.copy2(real_index, tmp_index)
            except OSError:
                try:
                    tmp_index.unlink()
                except OSError:
                    pass

        index_env = dict(git_env)
        index_env["GIT_INDEX_FILE"] = str(tmp_index)
        index_env["GIT_OBJECT_DIRECTORY"] = str(tmp_objects)
        alt_entry = _format_git_alternate_dir(str(real_objects))
        existing_alts = index_env.get("GIT_ALTERNATE_OBJECT_DIRECTORIES", "").strip()
        index_env["GIT_ALTERNATE_OBJECT_DIRECTORIES"] = (
            f"{alt_entry}{os.pathsep}{existing_alts}" if existing_alts else alt_entry
        )

        # Disable split-index and fsmonitor so temporary index operations cannot
        # touch `.git/sharedindex.*` or external monitor daemons.
        git_base = ["git", "-c", "core.splitIndex=false", "-c", "core.fsmonitor=false"]
        try:
            add_res = subprocess.run(
                [*git_base, "add", "-A"],
                cwd=str(repo_root),
                env=index_env,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                check=False,
            )
        except OSError:
            return None
        if add_res.returncode != 0:
            return None

        return _run_stdout([*git_base, "write-tree"], cwd=repo_root, env=index_env)


def collect_environment_fingerprint(
    repo_root: Path,
    env: dict[str, str] | None = None,
) -> dict[str, Any] | None:
    """Collect toolchain and build-flag metadata that invalidates cached passes."""
    active_env = os.environ if env is None else env
    rustc_bin = active_env.get("RUSTC") or "rustc"
    rustc = _run_stdout([rustc_bin, "--version"], cwd=repo_root, env=dict(active_env))
    cargo = _run_stdout(["cargo", "--version"], cwd=repo_root, env=dict(active_env))
    if not rustc or not cargo:
        return None
    return {
        "schema_version": STAMP_SCHEMA_VERSION,
        "platform": sys.platform,
        "python_minor": f"{sys.version_info.major}.{sys.version_info.minor}",
        "rustc": rustc,
        "cargo": cargo,
        "rustflags": active_env.get("RUSTFLAGS", ""),
        "cargo_encoded_rustflags": active_env.get("CARGO_ENCODED_RUSTFLAGS", ""),
    }


def stamp_file_path(repo_root: Path) -> Path | None:
    """Return the path to the stamp cache inside Git's common directory."""
    common_dir = resolve_git_common_dir(repo_root)
    if common_dir is None:
        return None
    return common_dir / STAMP_FILENAME


@contextmanager
def _stamp_lock(stamp_path: Path, timeout_seconds: float = LOCK_TIMEOUT_SECONDS) -> Iterator[bool]:
    """Acquire a short-lived exclusive lock file beside the stamp cache."""
    lock_path = stamp_path.parent / f".{STAMP_FILENAME}.lock"
    stamp_path.parent.mkdir(parents=True, exist_ok=True)
    deadline = time.monotonic() + timeout_seconds
    acquired = False

    while not acquired:
        try:
            fd = os.open(str(lock_path), os.O_CREAT | os.O_EXCL | os.O_WRONLY)
            try:
                os.write(fd, f"{os.getpid()}\n".encode("ascii", errors="ignore"))
            finally:
                os.close(fd)
            acquired = True
            break
        except FileExistsError:
            try:
                age = time.time() - lock_path.stat().st_mtime
                if age > STALE_LOCK_SECONDS:
                    lock_path.unlink()
                    continue
            except OSError:
                pass
            if time.monotonic() >= deadline:
                break
            time.sleep(LOCK_POLL_SECONDS)
        except OSError:
            break

    try:
        yield acquired
    finally:
        if acquired:
            try:
                lock_path.unlink()
            except OSError:
                pass


def load_stamps(path: Path) -> list[dict[str, Any]]:
    """Load recorded stamps from disk, returning an empty list on missing or corrupt data."""
    if not path.is_file():
        return []
    raw_text: str | None = None
    for attempt in range(IO_RETRY_ATTEMPTS):
        try:
            raw_text = path.read_text(encoding="utf-8")
            break
        except PermissionError:
            if attempt + 1 >= IO_RETRY_ATTEMPTS:
                return []
            time.sleep(IO_RETRY_DELAY_SECONDS)
        except OSError:
            return []
    if raw_text is None:
        return []
    try:
        payload = json.loads(raw_text)
    except json.JSONDecodeError:
        return []
    if not isinstance(payload, dict):
        return []
    entries = payload.get("entries")
    if not isinstance(entries, list):
        return []
    return [entry for entry in entries if isinstance(entry, dict)]


def save_stamps(path: Path, entries: list[dict[str, Any]]) -> None:
    """Atomically write stamp entries to disk with Windows sharing-violation retries."""
    path.parent.mkdir(parents=True, exist_ok=True)
    payload = json.dumps(
        {"schema_version": STAMP_SCHEMA_VERSION, "entries": entries[-MAX_STAMP_ENTRIES:]},
        indent=2,
        sort_keys=True,
    ) + "\n"
    tmp_path: Path | None = None
    try:
        with tempfile.NamedTemporaryFile(
            mode="w",
            encoding="utf-8",
            dir=str(path.parent),
            prefix=".teshi-preflight-stamps-",
            suffix=".tmp",
            delete=False,
        ) as handle:
            handle.write(payload)
            tmp_path = Path(handle.name)

        for attempt in range(IO_RETRY_ATTEMPTS):
            try:
                os.replace(tmp_path, path)
                tmp_path = None
                break
            except PermissionError:
                if attempt + 1 >= IO_RETRY_ATTEMPTS:
                    raise
                time.sleep(IO_RETRY_DELAY_SECONDS)
    finally:
        if tmp_path is not None and tmp_path.exists():
            try:
                tmp_path.unlink()
            except OSError:
                pass


def mode_satisfies(recorded_mode: str, requested_mode: str) -> bool:
    """Return True when a previously verified mode covers the requested mode.

    Strength order: `full` > `no-terminal` > `no-tests`.
    A `full` run (including auto/forced local TUI PTY checks) satisfies all modes;
    `no-terminal` satisfies `no-terminal` and `no-tests` but never skips the PTY
    gate in a `full` run; `no-tests` satisfies only `no-tests`.
    """
    if recorded_mode not in MODE_RANK or requested_mode not in MODE_RANK:
        return False
    return MODE_RANK[recorded_mode] >= MODE_RANK[requested_mode]


def _matches_env(entry: dict[str, Any], env_fp: dict[str, Any]) -> bool:
    return all(entry.get(key) == env_fp.get(key) for key in ENV_FINGERPRINT_KEYS)


def find_matching_stamp(
    entries: list[dict[str, Any]],
    tree_sha: str,
    env_fp: dict[str, Any],
    requested_mode: str,
) -> dict[str, Any] | None:
    """Return the newest recorded stamp that satisfies the requested tree and mode."""
    for entry in reversed(entries):
        if entry.get("tree_sha") != tree_sha:
            continue
        if not _matches_env(entry, env_fp):
            continue
        recorded_mode = entry.get("mode")
        if isinstance(recorded_mode, str) and mode_satisfies(recorded_mode, requested_mode):
            return entry
    return None


def check_stamp(
    repo_root: Path,
    mode: str,
    *,
    force: bool = False,
    env: dict[str, str] | None = None,
    env_fp: dict[str, Any] | None = None,
) -> tuple[bool, dict[str, Any] | None]:
    """Check whether the current working tree already has a valid pass stamp."""
    active_env = dict(os.environ if env is None else env)
    if is_forced(active_env, force) or is_ci_env(active_env):
        return False, None

    path = stamp_file_path(repo_root)
    if path is None:
        return False, None

    tree_sha = compute_working_tree_sha(repo_root)
    if not tree_sha:
        return False, None

    resolved_fp = (
        collect_environment_fingerprint(repo_root, env=active_env)
        if env_fp is None
        else env_fp
    )
    if resolved_fp is None:
        return False, None

    entries = load_stamps(path)
    match = find_matching_stamp(entries, tree_sha, resolved_fp, mode)
    return (match is not None), match


def record_stamp(
    repo_root: Path,
    mode: str,
    *,
    expected_tree: str | None = None,
    env: dict[str, str] | None = None,
    env_fp: dict[str, Any] | None = None,
) -> tuple[bool, str, str]:
    """Record a verified pass stamp for the current working tree.

    Returns `(ok, detail_or_tree_sha, effective_mode)`. If `expected_tree` is
    supplied and the checkout changed while preflight was running, the stamp is
    not recorded so unverified edits are never cached.
    """
    if mode not in VALID_MODES:
        return False, f"invalid mode: {mode}", mode

    path = stamp_file_path(repo_root)
    if path is None:
        return False, "not inside a git repository", mode

    current_tree = compute_working_tree_sha(repo_root)
    if not current_tree:
        return False, "could not compute git working tree SHA", mode

    if expected_tree and current_tree != expected_tree:
        return (
            False,
            f"working tree changed during run ({expected_tree[:12]} -> {current_tree[:12]}); skipping stamp update",
            mode,
        )

    active_env = dict(os.environ if env is None else env)
    resolved_fp = (
        collect_environment_fingerprint(repo_root, env=active_env)
        if env_fp is None
        else env_fp
    )
    if resolved_fp is None:
        return False, "could not determine rustc/cargo versions", mode

    with _stamp_lock(path) as locked:
        if not locked:
            return False, "timed out waiting for stamp lock; skipping stamp update", mode

        entries = load_stamps(path)
        existing_stronger_entry = next(
            (
                entry
                for entry in reversed(entries)
                if entry.get("tree_sha") == current_tree
                and _matches_env(entry, resolved_fp)
                and isinstance(entry.get("mode"), str)
                and MODE_RANK.get(str(entry.get("mode")), -1) > MODE_RANK[mode]
            ),
            None,
        )
        effective_mode = (
            str(existing_stronger_entry["mode"])
            if existing_stronger_entry is not None
            else mode
        )
        verified_at = (
            str(existing_stronger_entry.get("verified_at"))
            if existing_stronger_entry is not None
            and existing_stronger_entry.get("verified_at")
            else datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        )

        filtered = [
            entry
            for entry in entries
            if not (entry.get("tree_sha") == current_tree and _matches_env(entry, resolved_fp))
        ]
        new_entry = dict(resolved_fp)
        new_entry.update(
            {
                "tree_sha": current_tree,
                "mode": effective_mode,
                "verified_at": verified_at,
            }
        )
        filtered.append(new_entry)

        try:
            save_stamps(path, filtered)
        except OSError as exc:
            return False, f"failed to write stamp file: {exc}", effective_mode
    return True, current_tree, effective_mode


def _parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Manage local preflight pass stamps.")
    parser.add_argument(
        "--repo-root",
        type=Path,
        default=Path.cwd(),
        help="Repository or worktree root directory (defaults to current directory).",
    )
    sub = parser.add_subparsers(dest="command", required=True)

    sub.add_parser("tree", help="Print the current working-tree snapshot SHA.")

    check_cmd = sub.add_parser("check", help="Exit 0 if a matching pass stamp exists.")
    check_cmd.add_argument("--mode", choices=VALID_MODES, default="full")
    check_cmd.add_argument("--force", action="store_true")

    record_cmd = sub.add_parser("record", help="Record a verified pass stamp.")
    record_cmd.add_argument("--mode", choices=VALID_MODES, default="full")
    record_cmd.add_argument("--expected-tree", default=None)

    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(sys.argv[1:] if argv is None else argv)
    repo_root = args.repo_root.resolve()

    if args.command == "tree":
        tree_sha = compute_working_tree_sha(repo_root)
        if not tree_sha:
            return 1
        print(tree_sha)
        return 0

    if args.command == "check":
        matched, entry = check_stamp(repo_root, args.mode, force=args.force)
        if matched and entry is not None:
            sha_short = str(entry.get("tree_sha", ""))[:12]
            recorded_mode = entry.get("mode", args.mode)
            print(
                f"preflight: already verified for tree {sha_short} "
                f"(mode={recorded_mode}; set TESHI_PREFLIGHT_FORCE=1 or pass --force to re-run)"
            )
            return 0
        return 1

    if args.command == "record":
        ok, detail, effective_mode = record_stamp(
            repo_root,
            args.mode,
            expected_tree=args.expected_tree or None,
        )
        if ok:
            print(
                f"preflight: recorded verified stamp for tree {detail[:12]} "
                f"(mode={effective_mode})"
            )
        else:
            print(f"preflight: note: {detail}")
        return 0

    return 2


if __name__ == "__main__":
    raise SystemExit(main())
