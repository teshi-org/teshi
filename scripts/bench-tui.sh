#!/usr/bin/env bash
# Keep saved chats, workspace settings and user credentials out of the fixtures.
# Usage: scripts/bench-tui.sh [bench|dev] [--baseline]
set -euo pipefail
cd "$(dirname "$0")/.."
sandbox="$(mktemp -d)"
trap 'rm -rf -- "$sandbox"' EXIT
export XDG_CONFIG_HOME="$sandbox/config" XDG_DATA_HOME="$sandbox/data"
export TESHI_SESSION_DIR="$sandbox/sessions" LANG=C.UTF-8
export CARGO_PROFILE_BENCH_LTO=false

if [[ ${2:-} == --baseline ]]; then
    # Replay the same harness on the original production sources. No checkout
    # or reset in the working tree. Adapt only the two changed fixture types.
    mkdir "$sandbox/source"
    git archive 0012134f251503b5fd5f251e5667262b4ca0a51a | tar -x -C "$sandbox/source"
    crate=crates/teshi-tui
    cp "$crate/Cargo.toml" "$sandbox/source/$crate/"
    sed -e 's/agent_has_backlog/daemon_has_backlog/g' \
        -e 's/exchanges: exchanges.into_iter().map(Into::into).collect(),/exchanges,/' \
        "$crate/src/perf_bench.rs" > "$sandbox/source/$crate/src/perf_bench.rs"
    export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
    cd "$sandbox/source"
fi

cargo bench --profile "${1:-bench}" --locked -p teshi-tui --features bench --bench tui_perf
