#!/usr/bin/env python3
"""Reject UI code that derives meaning from localized display status strings.

Error state and failure detail must live in structured fields (for example
`AgentThread::last_error`), not be recovered by matching prefixes or substrings
of localized text in `App::status`.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCAN_ROOTS = (ROOT / "crates" / "teshi-tui" / "src",)
TEST_MODULE = re.compile(
    r"^#\[cfg\(test\)\]\s*\n\s*(?:pub(?:\([^)]*\))?\s+)?mod tests\b",
    re.MULTILINE,
)
RULES = (
    (
        re.compile(r"\b(?:self|app)\.status\.(?:starts_with|ends_with|contains)\s*\("),
        "status text is display-only; keep structured state instead of matching strings",
    ),
    (
        re.compile(r"\b(?:self|app)\.status\s*(?:==|!=)\s*\""),
        "status text is display-only; compare a structured field instead",
    ),
)


def production_source(text: str) -> str:
    match = TEST_MODULE.search(text)
    return text[: match.start()] if match else text


def main() -> int:
    errors: list[str] = []
    for root in SCAN_ROOTS:
        for path in sorted(root.rglob("*.rs")):
            relative = path.relative_to(ROOT).as_posix()
            source = production_source(path.read_text(encoding="utf-8"))
            for lineno, line in enumerate(source.splitlines(), start=1):
                stripped = line.strip()
                if stripped.startswith("//"):
                    continue
                for pattern, reason in RULES:
                    if pattern.search(line):
                        errors.append(f"{relative}:{lineno}: {reason}\n    {stripped}")
    if errors:
        print("UI status-text gates failed:", file=sys.stderr)
        for error in errors:
            print(f"  {error}", file=sys.stderr)
        return 1
    print("UI status-text gates passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
