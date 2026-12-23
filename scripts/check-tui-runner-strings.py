#!/usr/bin/env python3
"""Static lint guarding UI string contracts between teshi-tui and teshi-tui-runner.

Checks:
1. `crates/teshi-tui/src/i18n.rs` has no duplicate keys in `en()`/`zh_cn()` and
   every `en()` key has a matching `zh_cn()` translation.
2. Any English UI literal removed or changed in `crates/teshi-tui/src/i18n.rs`
   relative to the comparison base (and no longer present in `crates/teshi-tui/src/`)
   is not still hardcoded in `crates/teshi-tui-runner/tests/*.rs`.

Run in pre-commit, preflight, and CI to catch broken TUI acceptance assertions
in milliseconds before compiling or pushing.
"""

from __future__ import annotations

import argparse
from collections import Counter
import os
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
I18N_REL = "crates/teshi-tui/src/i18n.rs"
TUI_SRC_REL = "crates/teshi-tui/src"
RUNNER_TESTS_REL = "crates/teshi-tui-runner/tests"

TEST_MODULE = re.compile(
    r"^#\[cfg\(test\)\]\s*\n\s*(?:pub(?:\([^)]*\))?\s+)?mod tests\b",
    re.MULTILINE,
)
I18N_ENTRY = re.compile(
    r'^\s*"([^"]+)"\s*=>\s*(?:\{\s*)?"((?:[^"\\]|\\[\s\S])*)"',
    re.MULTILINE,
)
STRING_LITERAL = re.compile(r'"((?:[^"\\]|\\.)*)"')
RUST_ESCAPE_RE = re.compile(r'\\(\r?\n[ \t]*|["\\ntr0])')
TOP_LEVEL_FN_END = re.compile(r"^}\s*$", re.MULTILINE)
MIN_STALE_LITERAL_LEN = 4
MIN_PARTIAL_PHRASE_LEN = 8


def _unescape_rust_string(raw: str) -> str:
    def _replace(match: re.Match[str]) -> str:
        seq = match.group(1)
        if seq[0] in ("\r", "\n"):
            return ""
        return {
            '"': '"',
            "\\": "\\",
            "n": "\n",
            "t": "\t",
            "r": "\r",
            "0": "\0",
        }[seq]

    return RUST_ESCAPE_RE.sub(_replace, raw)


def _extract_top_level_fn_body(prod: str, signature: str) -> str:
    start = prod.find(signature)
    if start == -1:
        raise ValueError(f"could not locate `{signature}` in i18n.rs")
    end_match = TOP_LEVEL_FN_END.search(prod, start)
    if not end_match:
        raise ValueError(f"could not locate closing brace for `{signature}` in i18n.rs")
    return prod[start : end_match.end()]


def production_source(text: str) -> str:
    match = TEST_MODULE.search(text)
    return text[: match.start()] if match else text


def extract_i18n_tables(text: str) -> tuple[list[tuple[str, str]], list[tuple[str, str]]]:
    """Return ordered `(key, value)` pairs for `fn en(...)` and `fn zh_cn(...)`."""
    prod = production_source(text)
    en_body = _extract_top_level_fn_body(prod, "fn en(")
    zh_body = _extract_top_level_fn_body(prod, "fn zh_cn(")
    en_entries = [
        (m.group(1), _unescape_rust_string(m.group(2)))
        for m in I18N_ENTRY.finditer(en_body)
    ]
    zh_entries = [
        (m.group(1), _unescape_rust_string(m.group(2)))
        for m in I18N_ENTRY.finditer(zh_body)
    ]
    return en_entries, zh_entries


def check_i18n_integrity(i18n_text: str) -> list[str]:
    """Verify no duplicate keys and every `en()` key exists in `zh_cn()`."""
    errors: list[str] = []
    try:
        en_entries, zh_entries = extract_i18n_tables(i18n_text)
    except ValueError as exc:
        return [f"{I18N_REL}: {exc}"]

    for label, entries in (("en()", en_entries), ("zh_cn()", zh_entries)):
        counts = Counter(key for key, _ in entries)
        dups = sorted(key for key, count in counts.items() if count > 1)
        for key in dups:
            errors.append(f"{I18N_REL}: duplicate i18n key in {label}: {key!r}")

    en_keys = {key for key, _ in en_entries}
    zh_keys = {key for key, _ in zh_entries}
    missing_zh = sorted(en_keys - zh_keys)
    for key in missing_zh:
        errors.append(f"{I18N_REL}: key {key!r} is defined in en() but missing from zh_cn()")
    return errors


def find_removed_en_literals(
    base_i18n_text: str,
    current_i18n_text: str,
    current_tui_sources: dict[str, str],
) -> list[tuple[str, str, str | None]]:
    """Return `(key, removed_literal, replacement_or_none)` for removed English UI strings.

    Only reports literals that:
    - Existed in `base` `en()` (without format `{placeholder}` templates),
    - No longer appear in any `current` `en()` entry or production source under `crates/teshi-tui/src/`.
    """
    base_en, _ = extract_i18n_tables(base_i18n_text)
    curr_en, _ = extract_i18n_tables(current_i18n_text)

    curr_en_by_key = dict(curr_en)
    curr_en_values = {val for _, val in curr_en}
    combined_tui_source = "\n".join(
        production_source(src) for src in current_tui_sources.values()
    )

    removed: list[tuple[str, str, str | None]] = []
    seen_values: set[str] = set()
    for key, old_val in base_en:
        stripped = old_val.strip()
        if len(stripped) < MIN_STALE_LITERAL_LEN:
            continue
        # Skip template strings with `{var}` placeholders; those are interpolated at runtime.
        if "{" in old_val and "}" in old_val:
            continue
        if old_val in curr_en_values or stripped in seen_values:
            continue
        # If the exact literal still exists in production TUI source (e.g., moved out of i18n.rs),
        # runner assertions matching it are still valid.
        if stripped in combined_tui_source:
            continue
        seen_values.add(stripped)
        removed.append((key, stripped, curr_en_by_key.get(key)))
    return removed


def _literal_matches_removed(
    lit: str,
    old_val: str,
    new_val: str | None,
    combined_tui_source: str,
) -> bool:
    lit_s = lit.strip()
    if not lit_s:
        return False
    # Exact match or full removed phrase embedded in a larger test literal.
    if lit_s == old_val:
        return True
    if old_val in lit and (" " in old_val or len(old_val) >= MIN_PARTIAL_PHRASE_LEN):
        return True
    # Partial match: only flag multi-word UI phrases from the removed string that
    # neither survived into the replacement text nor still exist in production TUI code.
    if (
        len(lit_s) >= MIN_PARTIAL_PHRASE_LEN
        and " " in lit_s
        and lit_s in old_val
        and (new_val is None or lit_s not in new_val)
        and (not combined_tui_source or lit_s not in combined_tui_source)
    ):
        return True
    return False


def scan_runner_stale_literals(
    removed: list[tuple[str, str, str | None]],
    runner_sources: dict[str, str],
    combined_tui_source: str = "",
) -> list[str]:
    """Report runner test lines whose string literals reference removed UI text."""
    if not removed:
        return []
    errors: list[str] = []
    for rel_path in sorted(runner_sources):
        text = runner_sources[rel_path]
        for lineno, line in enumerate(text.splitlines(), start=1):
            stripped_line = line.strip()
            if not stripped_line or stripped_line.startswith("//"):
                continue
            literals = [_unescape_rust_string(m.group(1)) for m in STRING_LITERAL.finditer(line)]
            if not literals:
                continue
            for key, old_val, new_val in removed:
                matched = any(
                    _literal_matches_removed(lit, old_val, new_val, combined_tui_source)
                    for lit in literals
                )
                if matched:
                    hint = f" (key {key!r} is now {new_val!r})" if new_val is not None else f" (key {key!r} was removed)"
                    errors.append(
                        f"{rel_path}:{lineno}: stale UI string {old_val!r}{hint}\n    {stripped_line}"
                    )
    return errors


def _clean_git_env() -> dict[str, str]:
    env = dict(os.environ)
    for var in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_PREFIX"):
        env.pop(var, None)
    return env


def _git_stdout(repo_root: Path, *args: str) -> str | None:
    try:
        proc = subprocess.run(
            ["git", *args],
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
    return proc.stdout


def resolve_base_ref(repo_root: Path, explicit_base: str | None) -> str | None:
    if explicit_base:
        return explicit_base
    gh_base = os.environ.get("GITHUB_BASE_REF", "").strip()
    candidates = []
    if gh_base:
        candidates.extend([f"origin/{gh_base}", gh_base])
    candidates.extend(["origin/main", "main", "HEAD"])
    for ref in candidates:
        merge_base = _git_stdout(repo_root, "merge-base", ref, "HEAD")
        if merge_base and merge_base.strip():
            base_sha = merge_base.strip()
            # If HEAD == base_sha (e.g., uncommitted edits directly on main), still compare against HEAD.
            return base_sha
    head = _git_stdout(repo_root, "rev-parse", "--verify", "HEAD")
    return head.strip() if head and head.strip() else None


def check_repo(repo_root: Path, base_ref: str | None = None) -> tuple[list[str], int]:
    """Run all checks on `repo_root`. Returns `(errors, removed_count)`."""
    i18n_path = repo_root / I18N_REL
    if not i18n_path.is_file():
        return [f"missing {I18N_REL}"], 0
    current_i18n = i18n_path.read_text(encoding="utf-8")

    errors = check_i18n_integrity(current_i18n)

    resolved_base = resolve_base_ref(repo_root, base_ref)
    removed_count = 0
    if resolved_base:
        base_i18n = _git_stdout(repo_root, "show", f"{resolved_base}:{I18N_REL}")
        if base_i18n and base_i18n != current_i18n:
            tui_src_dir = repo_root / TUI_SRC_REL
            current_tui_sources = {
                p.relative_to(repo_root).as_posix(): p.read_text(encoding="utf-8")
                for p in sorted(tui_src_dir.rglob("*.rs"))
            }
            removed = find_removed_en_literals(base_i18n, current_i18n, current_tui_sources)
            removed_count = len(removed)
            if removed:
                combined_tui_source = "\n".join(
                    production_source(src) for src in current_tui_sources.values()
                )
                runner_dir = repo_root / RUNNER_TESTS_REL
                runner_sources = {
                    p.relative_to(repo_root).as_posix(): p.read_text(encoding="utf-8")
                    for p in sorted(runner_dir.glob("*.rs"))
                }
                errors.extend(
                    scan_runner_stale_literals(
                        removed,
                        runner_sources,
                        combined_tui_source=combined_tui_source,
                    )
                )

    return errors, removed_count


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo-root", type=Path, default=ROOT)
    parser.add_argument(
        "--base",
        default=None,
        help="Git revision to compare i18n.rs against (defaults to merge-base with origin/main or HEAD).",
    )
    args = parser.parse_args(argv)
    errors, removed_count = check_repo(args.repo_root.resolve(), base_ref=args.base)
    if errors:
        print("TUI runner string gates failed:", file=sys.stderr)
        for error in errors:
            print(f"  {error}", file=sys.stderr)
        return 1
    detail = f" ({removed_count} removed/changed i18n literal(s) audited)" if removed_count else ""
    print(f"TUI runner string gates passed{detail}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
