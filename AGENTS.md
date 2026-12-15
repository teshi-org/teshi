# AGENTS.md

## Cursor Cloud specific instructions

`teshi` is a Rust workspace for a terminal-first BDD/Gherkin editor. Standard build/test/run
commands live in `doc/development.md`, `README.md`, and each `Cargo.toml`; general Rust
conventions are in `CLAUDE.md`. Only the non-obvious, environment-specific notes are here.

### Services / products (Linux-runnable)

- `teshi` CLI (`apps/teshi-cli`, binary name `teshi`): the flagship terminal TUI
  (`teshi <project>`, e.g. `teshi . --recursive`) and the entry point for `teshi web`.
  Runs in a real TTY (e.g. tmux). `1`/`2`/`3` switch the Explore/MindMap/AI tabs;
  `e` opens the file editor, `s` saves. See `doc/keybindings.md`.
- `teshi web` (served by `apps/teshi-daemon`): browser GUI. Defaults to `127.0.0.1:20253`.
  It serves the prebuilt **GPUI WASM** frontend from `apps/teshi-web/dist` (see below).
  Flags: `--project PATH`, `--port`, `--host`, `--no-open`, `--dist PATH`.
- `teshi-desktop` (`apps/teshi-desktop`, GPUI) is a Windows-primary native shell; only
  `cargo check`s on this Linux VM (a full build links GPUI — see gotcha below).
- `teshi-web` (`apps/teshi-web`) is the only web frontend and the official **wasm32-only**
  GPUI-in-browser shell. The retired React/Vite application has been removed. Build it with
  `scripts/build-teshi-web.sh`. It does **not** compile on
  the native host and must be excluded from native workspace commands (see below). Building it
  needs the nightly toolchain + `wasm32-unknown-unknown` target + the `wasm-bindgen` CLI, none of
  which are installed by default.

### Build / lint / test (native Linux)

Run from repo root. On native Linux you must `--exclude teshi-web` (it is wasm-only):

- `cargo fmt --all --check`
- `cargo check --workspace --exclude teshi-web --locked`
- `cargo test --workspace --exclude teshi-web --locked`
- `cargo clippy --workspace --exclude teshi-web --locked --all-targets --all-features -- -D warnings`
- `cargo doc --workspace --exclude teshi-web --locked --no-deps --document-private-items`

Gotchas:
- `teshi-desktop` (GPUI) only `cargo check`s in CI, but a full `cargo build -p teshi-desktop`
  links GPUI and requires `libxkbcommon-x11` (plus wayland/vulkan dev libs), already present in the
  VM snapshot. If a fresh environment fails to link with `-lxkbcommon-x11`, install
  `libxkbcommon-x11-dev libwayland-dev libvulkan-dev` (and the CI list of
  xcb/gtk/glib/pango/cairo/atk/graphene dev libs).

### Installing the local build (all agent tools)

Install the CLI from this checkout so `teshi` resolves globally:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/install-local.ps1   # Windows
bash scripts/install-local.sh                                                   # Linux / WSL
```

Both run `cargo install --path apps/teshi-cli --profile dev`. The `--profile
dev` flag is **required**: `cargo install` defaults to `release`, and
`[profile.release]` sets `lto = true`, so each iteration pays a full LTO link
(~4 min) and cannot reuse the `target/debug` cache that `cargo build` fills.
With the dev profile the same command is incremental — ~14 s after a one-line
edit, ~4 s when nothing changed.

Do **not** run bare `cargo install --path apps/teshi-cli`. No Cargo config key
changes the default install profile; `[install] profile = ...` is silently
ignored, so omitting the flag always costs the full release build.

Build the packaged `setup.exe` (see the "Local source build identity" section of
`doc/development.md`) only when the installer or the update path itself is under
test. Routine feature and UI work does not need it.

The dev binary still carries a full `local` build identity
(`0.7.10-local.<stamp>+0800 (<sha7>)`) because `crates/teshi-core/build.rs`
derives the missing `TESHI_BUILD_*` values whenever no CI identity is injected.
Refresh the stamp after committing with `touch crates/teshi-core/build.rs`.

Concurrent cargo invocations share one package-cache lock, so several agents
building at once report `Blocking waiting for file lock on package cache` while
each waits its turn.

### Running `teshi` CLI commands (prefer the installed binary)

For routine CLI operations such as managing requirements (`teshi requirements ...`),
inspecting projects, or running tasks unrelated to testing new CLI changes, **call
the globally installed `teshi` binary directly** instead of `cargo run -p teshi-cli -- ...`.

- Check availability first (`where.exe teshi` on Windows / `which teshi` on Linux) rather
  than defaulting to `cargo run`.
- `cargo run` pays unnecessary compile/link checks, contends for the Cargo lock with other
  concurrent agents, and fails whenever another session has uncommitted work-in-progress
  edits in the working tree.
- Reserve `cargo run -p teshi-cli` (or reinstalling via `scripts/install-local.ps1` /
  `scripts/install-local.sh`) strictly for tasks that need to execute uncommitted changes
  from the current checkout.

### CI / validation notes

- Linux CI uses the native workspace commands above and excludes the wasm-only `teshi-web` crate.
- Validate `teshi-web` separately with `scripts/run-web-ui-smoke.sh`; a native workspace check is
  not a valid gate for that crate.
- There are no allowlisted Rust test or clippy failures. Treat failures from the listed quality
  gates as regressions unless a task documents a new, specific exception.

### Running `teshi web`

The `dist` bundle is a build artifact and must be built once before use:

```
bash scripts/build-teshi-web.sh
```

Then: `./target/debug/teshi web --project <dir> --host 127.0.0.1 --port 20253 --no-open --dist apps/teshi-web/dist`.
Without `dist`, the daemon errors with "GPUI WASM dist not found". The daemon auto-resolves
`apps/teshi-web/dist` when run from the repo root, so `--dist` is optional there.

### Git hooks / preflight

`scripts/preflight.sh` (or `pwsh scripts/preflight.ps1`) runs the CI quality gates locally and
records a verified working-tree stamp in Git's common directory so a subsequent `.githooks/pre-push`
on the same tree skips repeating the full suite (use `--force` / `-Force` or
`TESHI_PREFLIGHT_FORCE=1` to re-run). The `.githooks/` delegate to it; enable them once with
`git config core.hooksPath .githooks`.
