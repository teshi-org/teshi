#!/usr/bin/env python3
"""Meta-lint keeping CI quality gates, local preflight scripts, hooks, and Rust toolchain aligned.

Prevents silent drift where CI enforces a new check or newer Rust version that
local `scripts/preflight.sh` / `scripts/preflight.ps1` and `.githooks/` miss.
"""

from __future__ import annotations

import argparse
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parent.parent

CI_YML_REL = ".github/workflows/ci.yml"
RELEASE_YML_REL = ".github/workflows/release.yml"
TOOLCHAIN_REL = "rust-toolchain.toml"
PREFLIGHT_SH_REL = "scripts/preflight.sh"
PREFLIGHT_PS1_REL = "scripts/preflight.ps1"
PRE_COMMIT_REL = ".githooks/pre-commit"
PRE_PUSH_REL = ".githooks/pre-push"

PINNED_SEMVER_RE = re.compile(r"^\d+\.\d+\.\d+$")
TOOLCHAIN_CHANNEL_RE = re.compile(r'^\s*channel\s*=\s*"([^"]+)"', re.MULTILINE)
WORKFLOW_RUST_STEP_RE = re.compile(
    r"uses:\s*dtolnay/rust-toolchain@([^\s#]+)(.*?)(?=\n\s*-\s+[A-Za-z0-9_-]+:|\n\s{2}[a-zA-Z0-9_-]+:|\Z)",
    re.DOTALL,
)
WORKFLOW_TOOLCHAIN_INPUT_RE = re.compile(r'^\s*toolchain:\s*["\']?([^"\'\s#]+)["\']?', re.MULTILINE)
CI_SCRIPT_REF_RE = re.compile(r"\bscripts/[A-Za-z0-9_.-]+\.py\b")
CI_UNITTEST_PATTERN_RE = re.compile(r"unittest\s+discover\s+-s\s+([^\s]+)\s+-p\s+['\"]([^'\"]+)['\"]")
CI_NODE_TEST_RE = re.compile(r"extension/teshi-bridge/tests/[A-Za-z0-9_.-]+\.test\.mjs")

# Scripts invoked in CI `quality` that are only meaningful inside CI itself.
CI_ONLY_SCRIPTS: set[str] = set()


def extract_quality_job_block(ci_yml_text: str) -> str:
    """Return the YAML slice belonging to the `quality:` job in `ci.yml`."""
    match = re.search(r"^  quality:\s*$", ci_yml_text, re.MULTILINE)
    if not match:
        raise ValueError("could not locate `quality:` job in .github/workflows/ci.yml")
    rest = ci_yml_text[match.end() :]
    next_job = re.search(r"^  [a-zA-Z0-9_-]+:\s*$", rest, re.MULTILINE)
    return rest[: next_job.start()] if next_job else rest


def check_toolchain_pin(
    toolchain_text: str,
    workflows: dict[str, str],
) -> list[str]:
    """Ensure `rust-toolchain.toml` pins an exact SemVer and workflows match it."""
    errors: list[str] = []
    match = TOOLCHAIN_CHANNEL_RE.search(toolchain_text)
    if not match:
        return [f"{TOOLCHAIN_REL}: missing `channel = \"...\"` entry"]
    channel = match.group(1).strip()
    if not PINNED_SEMVER_RE.match(channel):
        errors.append(
            f"{TOOLCHAIN_REL}: channel must be pinned to an exact Rust version "
            f"(e.g. \"1.100.1\"), got {channel!r}"
        )
        return errors

    for rel_path, text in sorted(workflows.items()):
        steps = list(WORKFLOW_RUST_STEP_RE.finditer(text))
        if not steps:
            errors.append(f"{rel_path}: no dtolnay/rust-toolchain step found")
            continue
        for step in steps:
            ref = step.group(1).strip()
            body = step.group(2)
            if ref == "stable":
                errors.append(
                    f"{rel_path}: dtolnay/rust-toolchain@stable floats; pin toolchain: \"{channel}\" "
                    f"using dtolnay/rust-toolchain@master to match {TOOLCHAIN_REL}"
                )
                continue
            tc_match = WORKFLOW_TOOLCHAIN_INPUT_RE.search(body)
            if not tc_match:
                errors.append(
                    f"{rel_path}: dtolnay/rust-toolchain@{ref} must explicitly set `toolchain: \"{channel}\"`"
                )
            elif tc_match.group(1).strip() != channel:
                errors.append(
                    f"{rel_path}: toolchain {tc_match.group(1).strip()!r} does not match "
                    f"{TOOLCHAIN_REL} channel {channel!r}"
                )
    return errors


def _normalize_ps_and_sh(text: str) -> str:
    """Normalize quoting and PowerShell array syntax so command tokens can be matched reliably."""
    # Collapse PowerShell `@('cargo', 'fmt', ...)` into space-separated tokens.
    normalized = text.replace("'", " ").replace('"', " ").replace(",", " ")
    return re.sub(r"\s+", " ", normalized)


def check_quality_parity(
    ci_yml_text: str,
    preflight_sh_text: str,
    preflight_ps1_text: str,
    pre_commit_text: str,
    pre_push_text: str,
) -> list[str]:
    """Verify every CI `quality` check is mirrored in both preflight scripts and hooks."""
    errors: list[str] = []
    try:
        quality = extract_quality_job_block(ci_yml_text)
    except ValueError as exc:
        return [str(exc)]

    targets = (
        (PREFLIGHT_SH_REL, preflight_sh_text, _normalize_ps_and_sh(preflight_sh_text)),
        (PREFLIGHT_PS1_REL, preflight_ps1_text, _normalize_ps_and_sh(preflight_ps1_text)),
    )

    # 1. Every Python gate script invoked by CI `quality` must be invoked by both preflight scripts.
    ci_scripts = sorted(set(CI_SCRIPT_REF_RE.findall(quality)) - CI_ONLY_SCRIPTS)
    for script in ci_scripts:
        for rel_path, raw, _ in targets:
            if script not in raw:
                errors.append(f"{rel_path}: missing CI quality gate script `{script}`")

    # 2. Every unittest discover suite in CI `quality` must appear in both preflight scripts.
    for suite_dir, pattern in sorted(set(CI_UNITTEST_PATTERN_RE.findall(quality))):
        for rel_path, raw, _ in targets:
            if suite_dir not in raw or pattern not in raw:
                errors.append(
                    f"{rel_path}: missing CI unittest suite `-s {suite_dir} -p '{pattern}'`"
                )

    # 3. Every Node bridge test file in CI `quality` must appear in both preflight scripts.
    for node_test in sorted(set(CI_NODE_TEST_RE.findall(quality))):
        for rel_path, raw, _ in targets:
            if node_test not in raw:
                errors.append(f"{rel_path}: missing CI Node test `{node_test}`")

    # 4. Core Cargo commands enforced by CI `quality`.
    required_cargo_phrases = [
        ("cargo fmt --all --check", "workspace formatting check"),
        ("cargo fmt --manifest-path crates/teshi-tui-runner/Cargo.toml --check", "runner formatting check"),
        ("cargo run --locked -p teshi-cli -- check --all", "Gherkin feature validation"),
        ("cargo test --workspace --exclude teshi-web --locked", "workspace tests"),
        ("cargo clippy --workspace --exclude teshi-web --locked --all-targets --all-features -- -D warnings", "workspace clippy"),
        ("cargo clippy --manifest-path crates/teshi-tui-runner/Cargo.toml --locked --all-targets -- -D warnings", "runner clippy"),
        ("cargo doc --workspace --exclude teshi-web --locked --no-deps --document-private-items", "rustdoc build check"),
    ]
    norm_quality = _normalize_ps_and_sh(quality)
    for phrase, label in required_cargo_phrases:
        if phrase not in norm_quality:
            errors.append(f"{CI_YML_REL}: expected `{phrase}` ({label}) in quality job")
        for rel_path, _, norm_text in targets:
            if phrase not in norm_text:
                errors.append(f"{rel_path}: missing CI `{phrase}` ({label})")

    # 5. Local TUI PTY + live ACP gates and locale pinning must be wired into both preflight scripts.
    for rel_path, raw, _ in targets:
        if "scripts/run-local-tui-gate.py" not in raw:
            errors.append(f"{rel_path}: must wire `scripts/run-local-tui-gate.py` for TUI PTY acceptance coverage")
        if "scripts/run-local-acp-gate.py" not in raw:
            errors.append(f"{rel_path}: must wire `scripts/run-local-acp-gate.py` for live local ACP coverage")
        if "TESHI_LOCALE" not in raw:
            errors.append(f"{rel_path}: must manage `TESHI_LOCALE` to match CI")

    # 6. Hooks must enforce fast static string/ACP/privacy checks and delegate pre-push to preflight.
    if "scripts/check-tui-runner-strings.py" not in pre_commit_text:
        errors.append(f"{PRE_COMMIT_REL}: must run `scripts/check-tui-runner-strings.py`")
    if "scripts/check-app-data-isolation.py" not in pre_commit_text:
        errors.append(f"{PRE_COMMIT_REL}: must run `scripts/check-app-data-isolation.py`")
    if "scripts/check-acp-gates.py" not in pre_commit_text:
        errors.append(f"{PRE_COMMIT_REL}: must run `scripts/check-acp-gates.py`")
    if "scripts/check-private-terms.py" not in pre_commit_text:
        errors.append(f"{PRE_COMMIT_REL}: must run `scripts/check-private-terms.py`")
    if "scripts/check-ci-preflight-parity.py" not in pre_commit_text:
        errors.append(f"{PRE_COMMIT_REL}: must run `scripts/check-ci-preflight-parity.py`")
    if "scripts/preflight.sh" not in pre_push_text:
        errors.append(f"{PRE_PUSH_REL}: must invoke `scripts/preflight.sh`")

    return errors


def check_repo(repo_root: Path) -> list[str]:
    required_paths = [
        CI_YML_REL,
        RELEASE_YML_REL,
        TOOLCHAIN_REL,
        PREFLIGHT_SH_REL,
        PREFLIGHT_PS1_REL,
        PRE_COMMIT_REL,
        PRE_PUSH_REL,
    ]
    missing = [rel for rel in required_paths if not (repo_root / rel).is_file()]
    if missing:
        return [f"missing required file: {rel}" for rel in missing]

    ci_yml = (repo_root / CI_YML_REL).read_text(encoding="utf-8")
    release_yml = (repo_root / RELEASE_YML_REL).read_text(encoding="utf-8")
    toolchain = (repo_root / TOOLCHAIN_REL).read_text(encoding="utf-8")
    preflight_sh = (repo_root / PREFLIGHT_SH_REL).read_text(encoding="utf-8")
    preflight_ps1 = (repo_root / PREFLIGHT_PS1_REL).read_text(encoding="utf-8")
    pre_commit = (repo_root / PRE_COMMIT_REL).read_text(encoding="utf-8")
    pre_push = (repo_root / PRE_PUSH_REL).read_text(encoding="utf-8")

    errors: list[str] = []
    errors.extend(
        check_toolchain_pin(
            toolchain,
            {CI_YML_REL: ci_yml, RELEASE_YML_REL: release_yml},
        )
    )
    errors.extend(
        check_quality_parity(
            ci_yml,
            preflight_sh,
            preflight_ps1,
            pre_commit,
            pre_push,
        )
    )
    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo-root", type=Path, default=ROOT)
    args = parser.parse_args(argv)
    errors = check_repo(args.repo_root.resolve())
    if errors:
        print("CI/preflight parity gates failed:", file=sys.stderr)
        for error in errors:
            print(f"  {error}", file=sys.stderr)
        return 1
    print("CI/preflight parity gates passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
