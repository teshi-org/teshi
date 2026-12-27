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
# Avoid inheriting Cargo/rustup env from a parent `cargo run` session (which can
# pin CARGO/RUSTUP_TOOLCHAIN to another toolchain or redirect teshi-tui-runner's target dir).
unset CARGO CARGO_TARGET_DIR CARGO_MANIFEST_DIR CARGO_MANIFEST_PATH RUSTC RUSTUP_TOOLCHAIN
# Keep unit tests isolated from caller locale overrides; terminal PTY shards
# explicitly pin TESHI_LOCALE=en inside ci_suite / run-local-tui-gate.py.
unset TESHI_LOCALE
export PYTHONUTF8=1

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

PINNED_RUST="$(grep -m1 '^channel = ' rust-toolchain.toml 2>/dev/null | tr -d '\r' | sed -E 's/^channel = "([^"]+)".*/\1/' || true)"
ACTIVE_RUST="$(rustc --version 2>/dev/null | awk '{print $2}' || true)"
if [[ -n "$PINNED_RUST" ]] && [[ -z "$ACTIVE_RUST" || "$PINNED_RUST" != "$ACTIVE_RUST" ]]; then
    echo "preflight: active rustc (${ACTIVE_RUST:-unavailable}) does not match pinned rust-toolchain.toml ($PINNED_RUST)" >&2
    echo "preflight: run 'rustup toolchain install ${PINNED_RUST} --component clippy --component rustfmt'" >&2
    exit 1
fi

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
NO_TERMINAL=0
FORCE_TERMINAL=0
FORCE=0
for arg in "$@"; do
    case "$arg" in
        --no-tests) NO_TESTS=1 ;;
        --no-terminal) NO_TERMINAL=1 ;;
        --terminal) FORCE_TERMINAL=1 ;;
        --force) FORCE=1 ;;
        *)
            echo "preflight: unknown argument: $arg" >&2
            echo "usage: bash scripts/preflight.sh [--no-tests] [--no-terminal] [--terminal] [--force]" >&2
            exit 2
            ;;
    esac
done

PREFLIGHT_MODE="full"
if [[ "$NO_TESTS" -eq 1 ]]; then
    PREFLIGHT_MODE="no-tests"
elif [[ "$NO_TERMINAL" -eq 1 ]]; then
    PREFLIGHT_MODE="no-terminal"
fi

TUI_GATE_MODE="auto"
if [[ "$NO_TESTS" -eq 1 || "$NO_TERMINAL" -eq 1 ]]; then
    TUI_GATE_MODE="never"
elif [[ "$FORCE_TERMINAL" -eq 1 ]]; then
    TUI_GATE_MODE="always"
fi

ACP_GATE_MODE="auto"
if [[ "$NO_TESTS" -eq 1 ]]; then
    ACP_GATE_MODE="never"
fi

CHECK_ARGS=(scripts/preflight_stamp.py check --mode "$PREFLIGHT_MODE")
if [[ "$FORCE" -eq 1 || "$FORCE_TERMINAL" -eq 1 ]]; then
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

# Fast contract, static lint, and partition gates catch regressions in seconds.
run "$PYTHON_BIN" scripts/check-feature-e2e-catalog.py
run "$PYTHON_BIN" scripts/check-ui-status-gates.py
run "$PYTHON_BIN" scripts/check-app-data-isolation.py
run "$PYTHON_BIN" scripts/check-daemon-session-gates.py
run "$PYTHON_BIN" scripts/check-acp-gates.py
run "$PYTHON_BIN" scripts/check-private-terms.py
run "$PYTHON_BIN" scripts/check-tui-runner-strings.py
run "$PYTHON_BIN" scripts/check-ci-preflight-parity.py
run "$PYTHON_BIN" scripts/run-ci-suite.py check
run "$PYTHON_BIN" scripts/test-hosted-ui-transport.py
run "$PYTHON_BIN" scripts/test_release_package.py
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

# Deterministic browser broker and WinApp contract tests (matching CI quality job).
run "$PYTHON_BIN" -m unittest discover -s resources/tests -p 'test_browser_agent_broker.py'
run "$PYTHON_BIN" -m unittest discover -s resources/tests -p 'test_browser_service_http.py'
run "$PYTHON_BIN" -m unittest discover -s resources/tests -p 'test_browser_service_agent_flow.py'
if "$PYTHON_BIN" -c "import PIL, websockets" >/dev/null 2>&1; then
    run "$PYTHON_BIN" -m unittest discover -s resources/tests -p 'test_winapp*.py'
else
    echo ":: Skipping resources/tests/test_winapp*.py (optional deps Pillow/websockets not installed)"
fi
if "$PYTHON_BIN" -c "import playwright" >/dev/null 2>&1; then
    run "$PYTHON_BIN" -m unittest discover -s resources/tests -p 'test_browser_p2_privileged.py' -k setup_failure
else
    echo ":: Skipping resources/tests/test_browser_p2_privileged.py (optional dep playwright not installed)"
fi
if command -v node >/dev/null 2>&1; then
    run node --test extension/teshi-bridge/tests/protocol.test.mjs extension/teshi-bridge/tests/network-capture.test.mjs
else
    echo ":: Skipping extension/teshi-bridge Node tests (node not found on PATH)"
fi

run cargo run --locked -p teshi-cli -- check --all

if [[ "$NO_TESTS" -eq 0 ]]; then
    run cargo test --workspace --exclude teshi-web --locked
    run cargo test --manifest-path crates/teshi-tui-runner/Cargo.toml --locked
fi

# Run --all-features clippy and rustdoc after default-feature tests (matching CI).
run cargo clippy --workspace --exclude teshi-web --locked --all-targets --all-features -- -D warnings
run cargo clippy --manifest-path crates/teshi-tui-runner/Cargo.toml --locked --all-targets -- -D warnings
run cargo doc --workspace --exclude teshi-web --locked --no-deps --document-private-items

if [[ "$TUI_GATE_MODE" != "never" ]]; then
    run "$PYTHON_BIN" scripts/run-local-tui-gate.py --mode "$TUI_GATE_MODE"
fi

if [[ "$ACP_GATE_MODE" != "never" ]]; then
    ACP_GATE_ARGS=(scripts/run-local-acp-gate.py --mode "$ACP_GATE_MODE")
    if [[ "$FORCE" -eq 1 ]]; then
        ACP_GATE_ARGS+=(--force)
    fi
    run "$PYTHON_BIN" "${ACP_GATE_ARGS[@]}"
fi

SKIP_LIVE_ACP_LOWER="$(printf '%s' "${TESHI_ALLOW_SKIP_LIVE_ACP:-}" | tr '[:upper:]' '[:lower:]')"
if [[ "$ACP_GATE_MODE" != "never" ]] && [[ "$SKIP_LIVE_ACP_LOWER" == "1" || "$SKIP_LIVE_ACP_LOWER" == "true" || "$SKIP_LIVE_ACP_LOWER" == "yes" || "$SKIP_LIVE_ACP_LOWER" == "on" ]]; then
    echo "preflight: note: TESHI_ALLOW_SKIP_LIVE_ACP set; skipping $PREFLIGHT_MODE stamp update"
elif [[ -n "$START_TREE" ]]; then
    "$PYTHON_BIN" scripts/preflight_stamp.py record --mode "$PREFLIGHT_MODE" --expected-tree "$START_TREE" || true
else
    echo "preflight: note: start tree snapshot unavailable; skipping stamp update"
fi

echo "preflight: OK"
