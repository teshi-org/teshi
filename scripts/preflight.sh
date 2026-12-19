#!/usr/bin/env bash
# Run the same quality gates CI enforces, before pushing.
#
# The terminal runner is a separate Cargo workspace, so it has its own
# formatting and lint commands. teshi-web is wasm32-only and must stay out of
# native workspace commands.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

# Git hooks export repository bindings. Quality gates must inspect this
# checkout on disk, not the caller's GIT_DIR or index lock.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_PREFIX

# Git Bash and WSL do not always inherit the Windows cargo location.
[[ -d "$HOME/.cargo/bin" ]] && PATH="$HOME/.cargo/bin:$PATH"
if ! command -v cargo >/dev/null 2>&1 && [[ -n "${USERPROFILE:-}" ]]; then
    cargo_bin="$USERPROFILE/.cargo/bin"
    command -v cygpath >/dev/null 2>&1 && cargo_bin="$(cygpath -u "$USERPROFILE")/.cargo/bin"
    [[ -d "$cargo_bin" ]] && PATH="$cargo_bin:$PATH"
fi
command -v cargo >/dev/null 2>&1 || {
    echo "preflight: cargo not found on PATH" >&2
    exit 1
}

PYTHON_BIN=""
for candidate in python3 python python3.13 python3.12 python3.11; do
    if command -v "$candidate" >/dev/null 2>&1 && "$candidate" -c "import sys; raise SystemExit(0 if sys.version_info >= (3, 11) else 1)" >/dev/null 2>&1; then
        PYTHON_BIN="$candidate"
        break
    fi
done
if [[ -z "$PYTHON_BIN" ]]; then
    for candidate in python3 python; do
        if command -v "$candidate" >/dev/null 2>&1 && "$candidate" -c "import sys" >/dev/null 2>&1; then
            PYTHON_BIN="$candidate"
            break
        fi
    done
fi
if [[ -z "$PYTHON_BIN" ]]; then
    echo "preflight: python3/python not found on PATH" >&2
    exit 1
fi

NO_TESTS=0
FORCE=0
for arg in "$@"; do
    case "$arg" in
        --no-tests) NO_TESTS=1 ;;
        --force) FORCE=1 ;;
        *)
            echo "preflight: unknown argument: $arg" >&2
            echo "usage: bash scripts/preflight.sh [--no-tests] [--force]" >&2
            exit 2
            ;;
    esac
done

PREFLIGHT_MODE="full"
if [[ "$NO_TESTS" -eq 1 ]]; then
    PREFLIGHT_MODE="no-tests"
fi

CHECK_ARGS=(scripts/preflight_stamp.py check --mode "$PREFLIGHT_MODE")
if [[ "$FORCE" -eq 1 ]]; then
    CHECK_ARGS+=(--force)
fi
if "$PYTHON_BIN" "${CHECK_ARGS[@]}"; then
    exit 0
fi

START_TREE="$("$PYTHON_BIN" scripts/preflight_stamp.py tree 2>/dev/null || true)"

run() {
    echo ":: $*"
    "$@"
}

run cargo fmt --all --check
run cargo fmt --manifest-path crates/teshi-tui-runner/Cargo.toml --check

# Fast contract and partition gates catch catalog/CI regressions in seconds.
run "$PYTHON_BIN" scripts/check-feature-e2e-catalog.py
run "$PYTHON_BIN" scripts/check-ui-status-gates.py
run "$PYTHON_BIN" scripts/check-daemon-session-gates.py
run "$PYTHON_BIN" scripts/run-ci-suite.py check
run "$PYTHON_BIN" scripts/test-hosted-ui-transport.py
run "$PYTHON_BIN" scripts/test-release-workflow-contract.py
run "$PYTHON_BIN" scripts/test-nightly-workflow-contract.py
run "$PYTHON_BIN" -m unittest discover -s scripts/tests -p 'test_ci_*.py'
if "$PYTHON_BIN" -c "import sys; raise SystemExit(0 if sys.version_info >= (3, 10) else 1)" >/dev/null 2>&1; then
    run "$PYTHON_BIN" scripts/test-browser-agent-package.py
else
    echo ":: Skipping test-browser-agent-package.py (requires Python >= 3.10)"
fi
if "$PYTHON_BIN" -c "import sys; raise SystemExit(0 if sys.version_info >= (3, 11) else 1)" >/dev/null 2>&1; then
    run "$PYTHON_BIN" scripts/test_update_manifest.py
else
    echo ":: Skipping test_update_manifest.py (requires Python >= 3.11)"
fi

if [[ "$NO_TESTS" -eq 0 ]]; then
    run cargo test --workspace --exclude teshi-web --locked
    run cargo test --manifest-path crates/teshi-tui-runner/Cargo.toml --locked
fi

# Run --all-features clippy after default-feature tests (matching CI) to avoid feature-flip rebuilds.
run cargo clippy --workspace --exclude teshi-web --locked --all-targets --all-features -- -D warnings
run cargo clippy --manifest-path crates/teshi-tui-runner/Cargo.toml --locked --all-targets -- -D warnings

if [[ -n "$START_TREE" ]]; then
    "$PYTHON_BIN" scripts/preflight_stamp.py record --mode "$PREFLIGHT_MODE" --expected-tree "$START_TREE" || true
else
    echo "preflight: note: start tree snapshot unavailable; skipping stamp update"
fi

echo "preflight: OK"
