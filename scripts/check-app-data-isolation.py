#!/usr/bin/env python3
"""Reject unit tests that persist Teshi app settings without TESHI_APP_DATA_DIR.

Cargo tests that call persist APIs without isolating the app-data directory
overwrite the developer's real settings.json (UI locale, prompt injection,
requirement views). `teshi_engine::save_settings` panics in that case; this
scan fails faster at pre-commit before a full test run.
"""

from __future__ import annotations

import argparse
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parent.parent
APP_DATA_RS_REL = "crates/teshi-engine/src/app_data.rs"

SCAN_ROOTS = (
    ROOT / "crates",
    ROOT / "apps",
)

TEST_ATTR = re.compile(
    r"^[ \t]*#\[(?:[^\]]*::)*test[^\]]*\][ \t]*$",
    re.MULTILINE,
)
FN_HEADER = re.compile(
    r"^[ \t]*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn[ \t]+([A-Za-z0-9_]+)\s*\(",
    re.MULTILINE,
)
PERSIST_CALL = re.compile(
    r"\b(?:try_set_iteration_filter|toggle_group_mode|cycle_project_filter|"
    r"set_project_filter|save_settings|update_settings|remember_project_parent)\s*\("
)
ISOLATION_HELPER = re.compile(
    r"with_isolated_app_data|with_app_data_dir|with_isolated_env|"
    r"TESHI_APP_DATA_DIR"
)
SAVE_SETTINGS_FN = re.compile(
    r"pub fn save_settings\s*\([^)]*\)[^{]*\{",
    re.MULTILINE,
)


def extract_braced_body(source: str, brace_at: int) -> str | None:
    """Return the `{...}` body starting at `brace_at`, or None if unbalanced."""
    if brace_at >= len(source) or source[brace_at] != "{":
        return None
    depth = 0
    in_string = False
    string_char = ""
    escaped = False
    for index in range(brace_at, len(source)):
        ch = source[index]
        if in_string:
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == string_char:
                in_string = False
            continue
        if ch in ('"', "'"):
            in_string = True
            string_char = ch
            continue
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return source[brace_at : index + 1]
    return None


def iter_test_functions(source: str) -> list[tuple[str, int, str]]:
    """Return `(name, line_number, body)` for each `#[test]` function."""
    tests: list[tuple[str, int, str]] = []
    for attr in TEST_ATTR.finditer(source):
        header = FN_HEADER.search(source, attr.end())
        if header is None:
            continue
        # Skip attributes that belong to a later item when `fn` is too far.
        gap = source[attr.end() : header.start()]
        if gap.count("\n") > 6:
            continue
        brace_at = source.find("{", header.end())
        if brace_at < 0:
            continue
        body = extract_braced_body(source, brace_at)
        if body is None:
            continue
        line = source.count("\n", 0, header.start()) + 1
        tests.append((header.group(1), line, body))
    return tests


def check_save_settings_guard(app_data_source: str) -> list[str]:
    """Require the Cargo-test isolation panic to stay wired into `save_settings`."""
    match = SAVE_SETTINGS_FN.search(app_data_source)
    if not match:
        return [f"{APP_DATA_RS_REL}: missing `pub fn save_settings`"]
    body = extract_braced_body(app_data_source, match.end() - 1)
    if body is None:
        return [f"{APP_DATA_RS_REL}: could not parse `save_settings` body"]
    if "deny_unisolated_test_app_data_writes()" not in body:
        return [
            f"{APP_DATA_RS_REL}: save_settings must call deny_unisolated_test_app_data_writes() "
            "so Cargo tests cannot overwrite the developer's settings.json"
        ]
    return []


def check_test_isolation(relative: str, source: str) -> list[str]:
    """Flag `#[test]` functions that persist settings without isolating app data."""
    errors: list[str] = []
    for name, line, body in iter_test_functions(source):
        if not PERSIST_CALL.search(body):
            continue
        if ISOLATION_HELPER.search(body):
            continue
        errors.append(
            f"{relative}:{line}: test `{name}` persists app settings without "
            "TESHI_APP_DATA_DIR isolation (wrap with with_isolated_app_data / "
            "with_app_data_dir / with_isolated_env)"
        )
    return errors


def check_repo(repo_root: Path) -> list[str]:
    """Run isolation gates against `repo_root`."""
    errors: list[str] = []
    app_data = repo_root / APP_DATA_RS_REL
    if not app_data.is_file():
        return [f"missing required file: {APP_DATA_RS_REL}"]
    errors.extend(check_save_settings_guard(app_data.read_text(encoding="utf-8")))

    for scan_root in (repo_root / "crates", repo_root / "apps"):
        if not scan_root.is_dir():
            continue
        for path in sorted(scan_root.rglob("*.rs")):
            relative = path.relative_to(repo_root).as_posix()
            source = path.read_text(encoding="utf-8")
            errors.extend(check_test_isolation(relative, source))
    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo-root", type=Path, default=ROOT)
    args = parser.parse_args(argv)
    errors = check_repo(args.repo_root.resolve())
    if errors:
        print("App-data isolation gates failed:", file=sys.stderr)
        for error in errors:
            print(f"  {error}", file=sys.stderr)
        return 1
    print("App-data isolation gates passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
