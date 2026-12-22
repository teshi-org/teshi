#!/usr/bin/env python3
"""Prevent personal absolute paths and user-configured private terms from entering git.

Always checks for hardcoded personal home-directory paths (excluding common
generic placeholders like `/home/user/` or `/Users/alice/`).

Additionally, when a developer maintains a user-local forbidden-terms file at
`$TESHI_FORBIDDEN_TERMS_FILE` or `~/.config/teshi/forbidden-terms.txt`
(one case-insensitive literal or `regex:<pattern>` per line, `#` comments
ignored), every matching occurrence in repository files is rejected.
"""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent

PLACEHOLDER_USERS = {
    "admin",
    "alice",
    "bob",
    "builder",
    "ci",
    "demo",
    "dev",
    "developer",
    "example",
    "guest",
    "me",
    "name",
    "owner",
    "person",
    "root",
    "runner",
    "someone",
    "test",
    "tester",
    "u",
    "user",
    "username",
    "work",
    "you",
    "yourname",
}

HOME_PATH_RE = re.compile(
    r"(?:(?:/home/|/Users/)([A-Za-z0-9._-]+)/|[A-Za-z]:(?:\\{1,2}|/)(?i:users)(?:\\{1,2}|/)([A-Za-z0-9._-]+)(?:\\{1,2}|/))"
)

SKIP_SUFFIXES = {
    ".png",
    ".jpg",
    ".jpeg",
    ".gif",
    ".ico",
    ".webp",
    ".wasm",
    ".pdf",
    ".zip",
    ".tar",
    ".gz",
    ".msi",
    ".exe",
    ".dll",
    ".so",
    ".dylib",
    ".rtf",
    ".ttf",
    ".otf",
    ".woff",
    ".woff2",
}

SKIP_NAMES = {"Cargo.lock"}

# Historical handoff notes recorded before this gate existed.
LEGACY_HOME_PATH_ALLOWLIST = {"docs/agent-handoff-87-88.md"}


def default_terms_paths() -> list[Path]:
    paths: list[Path] = []
    override = os.environ.get("TESHI_FORBIDDEN_TERMS_FILE", "").strip()
    if override:
        paths.append(Path(override).expanduser())
        return paths
    paths.append(Path.home() / ".config" / "teshi" / "forbidden-terms.txt")
    appdata = os.environ.get("APPDATA", "").strip()
    if appdata:
        paths.append(Path(appdata) / "teshi" / "forbidden-terms.txt")
    return paths


def load_forbidden_patterns(terms_file: Path | None = None) -> list[tuple[str, re.Pattern[str]]]:
    candidates = [terms_file] if terms_file is not None else default_terms_paths()
    chosen: Path | None = next((p for p in candidates if p is not None and p.is_file()), None)
    if chosen is None:
        return []
    patterns: list[tuple[str, re.Pattern[str]]] = []
    for index, raw in enumerate(chosen.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("regex:"):
            expr = line[len("regex:") :].strip()
            if not expr:
                continue
            patterns.append((f"private-rule#{index}", re.compile(expr, re.IGNORECASE)))
        else:
            patterns.append((f"private-term#{index}", re.compile(re.escape(line), re.IGNORECASE)))
    return patterns


def _clean_git_env() -> dict[str, str]:
    env = dict(os.environ)
    for var in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_PREFIX"):
        env.pop(var, None)
    return env


def list_target_files(repo_root: Path, staged: bool) -> list[str]:
    env = None if staged else _clean_git_env()
    if staged:
        args = ["git", "-c", "core.quotepath=false", "diff", "--cached", "--name-only", "--diff-filter=ACMR"]
        proc = subprocess.run(
            args,
            cwd=str(repo_root),
            env=env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
        )
        if proc.returncode != 0:
            raise RuntimeError(f"git diff --cached failed: {proc.stderr.strip()}")
        rels = [line.strip() for line in proc.stdout.splitlines() if line.strip()]
    else:
        rels_set: set[str] = set()
        for git_args in (
            ["git", "-c", "core.quotepath=false", "ls-files"],
            ["git", "-c", "core.quotepath=false", "ls-files", "--others", "--exclude-standard"],
        ):
            proc = subprocess.run(
                git_args,
                cwd=str(repo_root),
                env=env,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                check=False,
            )
            if proc.returncode != 0:
                raise RuntimeError(f"{' '.join(git_args)} failed: {proc.stderr.strip()}")
            rels_set.update(line.strip() for line in proc.stdout.splitlines() if line.strip())
        rels = sorted(rels_set)

    filtered: list[str] = []
    for rel in rels:
        path = Path(rel)
        if path.name in SKIP_NAMES or path.suffix.lower() in SKIP_SUFFIXES:
            continue
        filtered.append(rel)
    return filtered


def _read_target_bytes(repo_root: Path, rel: str, staged: bool) -> bytes | None:
    if staged:
        proc = subprocess.run(
            ["git", "show", f":{rel}"],
            cwd=str(repo_root),
            stdin=subprocess.DEVNULL,
            capture_output=True,
            check=False,
        )
        if proc.returncode != 0:
            raise RuntimeError(f"git show :{rel} failed: {proc.stderr.decode('utf-8', errors='replace').strip()}")
        return proc.stdout
    path = repo_root / rel
    if not path.is_file():
        return None
    try:
        return path.read_bytes()
    except OSError:
        return None


def scan_text(
    rel_path: str,
    text: str,
    patterns: list[tuple[str, re.Pattern[str]]],
    current_user: str | None = None,
) -> list[str]:
    del current_user  # Non-placeholder usernames are always rejected unconditionally.
    errors: list[str] = []
    for lineno, line in enumerate(text.splitlines(), 1):
        if rel_path not in LEGACY_HOME_PATH_ALLOWLIST:
            for match in HOME_PATH_RE.finditer(line):
                username = (match.group(1) or match.group(2) or "").strip()
                lowered = username.lower()
                if not lowered or lowered in PLACEHOLDER_USERS or set(lowered) <= {".", "_", "-"}:
                    continue
                errors.append(
                    f"{rel_path}:{lineno}: hardcoded personal home path for user `{username}` "
                    "(use a generic placeholder like `/home/user/` or relative/env path)"
                )
        for label, pattern in patterns:
            if pattern.search(line):
                errors.append(
                    f"{rel_path}:{lineno}: matched forbidden private term ({label})"
                )
    return errors


def check_repo(
    repo_root: Path,
    *,
    staged: bool = False,
    terms_file: Path | None = None,
    current_user: str | None = None,
) -> list[str]:
    patterns = load_forbidden_patterns(terms_file)
    try:
        rels = list_target_files(repo_root, staged=staged)
    except RuntimeError as exc:
        return [str(exc)]
    errors: list[str] = []
    for rel in rels:
        try:
            raw = _read_target_bytes(repo_root, rel, staged=staged)
        except RuntimeError as exc:
            errors.append(str(exc))
            continue
        if raw is None or b"\x00" in raw[:8192]:
            continue
        text = raw.decode("utf-8", errors="replace")
        errors.extend(scan_text(rel, text, patterns, current_user=current_user))
    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo-root", type=Path, default=ROOT)
    parser.add_argument("--staged", action="store_true", help="Scan only staged files")
    parser.add_argument("--terms-file", type=Path, default=None)
    args = parser.parse_args(argv)
    errors = check_repo(
        args.repo_root.resolve(),
        staged=args.staged,
        terms_file=args.terms_file,
    )
    if errors:
        print("Private term & personal path gate failed:", file=sys.stderr)
        for error in errors:
            print(f"  - {error}", file=sys.stderr)
        return 1
    print("Private term & personal path gate passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
