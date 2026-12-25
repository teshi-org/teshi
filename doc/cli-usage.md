# CLI & Configuration

## Commands

### Open files (TUI)

```bash
teshi                    # load the current project's localized features/
teshi .                  # same Feature loading as teshi
teshi path/to/project/   # load path/to/project/features/ with the same language rules
teshi --workspace teshi  # open the TUI from a registered workspace's primary directory
teshi -R                 # recursively scan the entire current directory
teshi path/to/project -R # recursively scan the entire selected project
teshi path/to/file.feature # open a single file directly
```

`--workspace <name|id>` is mutually exclusive with `PATH`. The name match is case-insensitive; a unique id prefix also works. If the primary directory is missing, Teshi prints the workspace name and the missing path and exits.

Without `-R`, all directory forms prefer the selected project's `features` folder:

- Without language subdirectories, load all `.feature` files recursively under `features`.
- With language directories such as `zh-CN` or `en-US`, load only the directory that matches
  the resolved TUI UI language (`/preferences` → UI Language, or `TESHI_LOCALE`) and its
  descendants, excluding root-level files and other languages. Changing UI Language retargets
  that directory in the open session (unless started with `-R`, or Feature buffers are dirty).
  This applies to the project opened at startup: switching projects in-session scans the new
  project root recursively. This does not rewrite Gherkin dialect keywords inside `.feature`
  files.
- Match the complete language tag case-insensitively. `en-US` also accepts a bare `en`
  directory. An explicit `TESHI_FEATURE_LANGUAGE` environment override still wins for
  Feature-directory selection (including deterministic acceptance fixtures).
- Missing `features` loads only `.feature` files directly in the project root, including
  during background refresh. Subdirectories require `-R`/`--recursive`. If no files match,
  the project opens empty without creating `features`.
- A missing language match reports an error.

`-R`/`--recursive` explicitly disables language selection and scans all Feature files in
its target directory. `teshi -R` and `teshi . -R` are equivalent. The unrestricted initial
walk and periodic directory discovery run in a single background worker per active
project so directory traversal does not block terminal input. Switching projects discards
results from the previous worker. No new directory exclusions are implied by `-R`.

Background discovery retains the startup scope. Project configuration, history, and
relative runner working directories stay rooted at the selected project, not the language
folder or the launcher's cwd. Bare `teshi` preserves the All projects requirements view;
explicit directory arguments preserve the Current project view.

Performance thresholds and the directory exclusion/cancellation policy remain separate
acceptance decisions; asynchronous scanning alone is not a quantified performance pass.

Global flag (all subcommands): `--requirements-root PATH` overrides the user-level requirement library for this process.

### Application updates (`teshi update`)

```bash
teshi update                         # check, download, and hand off installation automatically
teshi update --check                 # metadata only; no archive, helper, or install
teshi update --check --json          # one JSON object; progress still goes to stderr
teshi update --channel nightly       # explicit channel switch
teshi update --yes                   # compatibility flag; automatic installation is already default
teshi update --status                # last local helper result without contacting GitHub
teshi update --retry-install         # retry the last cached installation offline
teshi update --force-close           # close remaining processes from this installation after a graceful-exit timeout
teshi update --retry-install --force-close
```

`teshi update` starts installation automatically after it finds a verified candidate. Before
checking GitHub or downloading, it enumerates processes that belong to the exact installation
being updated. On an interactive terminal it lists their PIDs and executable paths and asks
`Close them and continue? [y/N]`; only an explicit `y`/`yes` grants the verified force close
(and the graceful request still runs first). `--json` and other non-interactive invocations
never prompt: they fail with exit code 1 and a `busy` error that names every process and the
next command, so no payload is downloaded and no helper transaction starts. `--check` never
runs this preflight. `--yes` is retained for compatibility and does not bypass operating-system
elevation, process coordination, or installation ownership checks. `--json` prints one final
object; progress still goes to stderr.

A pending update asks long-running console processes to exit through an
installation-scoped marker (`exit-request.json` next to the transaction). The TUI observes it
and routes through the ordinary quit ladder, so unsaved work still asks first; desktop windows
receive a normal close request, and registered daemons get a verified HTTP shutdown. Processes
with no graceful channel (for example MCP servers) are reported and require
`--force-close`. `teshi update --status` prints `Next:` with the exact retry command and
whether a verified payload is cached.

| Exit code | Meaning |
|-----------|---------|
| 0 | The requested operation completed, including `--check` when an update is available |
| 1 | Failure |
| 2 | Invalid arguments |
| 3 | Helper accepted a pending installation; the next invocation reports the persisted result |

Pending MUST NOT be printed as installed. Only the Windows per-user setup.exe install can replace files. Portable archives, MSI, source/Cargo builds, and explicitly externally managed installs can check for a release but cannot replace files. See [Installation](installation.md) for the install matrix, first-release bootstrap, checksum trust boundary, and proxy/TLS notes.

GitHub metadata and payload downloads follow `HTTPS_PROXY`/`ALL_PROXY`/`NO_PROXY` and the static Windows/macOS system proxy. PAC/WPAD is not supported. Windows update TLS skips online CRL lookups but still verifies certificates; it never uses `danger_accept_invalid_certs`.

Interrupted payloads are retained and resumed with HTTP Range. A server returning a full
response restarts that transfer; every completed payload is checked against its declared
size and SHA256. Transfers have at most three attempts per invocation. Verified payloads
survive setup, staging and helper failures, and regular `update` reuses them after checking
release metadata and revalidating the cached bytes.

`--retry-install` uses the last cached candidate for this installation without contacting
GitHub or initializing a network client. It requires a complete verified payload and an
unchanged installed build; missing, damaged or stale cache is refused with instructions
to run regular `update`. It conflicts with `--check`, `--channel` and `--status`. Both paths
retain the installation lock, helper transaction, inventory validation, smoke check and
rollback. `--status` includes `last_failure` with its phase, error code, pinned payload
identity and expected retry behavior, in addition to `previous_transaction`.

During helper handoff, Teshi requests normal shutdown of registered daemons and desktop
windows from the same installation. It waits for process exit before replacing files.
TUI/MCP processes that remain open are reported by PID and executable path; the default
operation fails safely after the exit deadline. `--force-close` explicitly permits the
helper to terminate remaining processes from that installation after the deadline and
can discard unsaved work. It never means “kill every teshi.exe”: executable paths must
match the installed inventory, and OS creation identities are rechecked on process
handles before termination. Other installation directories are excluded.

The permission applies to one invocation and must be supplied again on an offline retry.
`--yes` does not grant force-close permission. `--force-close` conflicts with `--check`
and `--status`; `--status` itself is read-only and includes `running_processes`.
Each transaction records process-close attempts in `processes.json`; failure diagnostics
distinguish `process_exit` from file commit failures. Legacy processes without a verified
shutdown endpoint may need to be closed manually or with explicit `--force-close`.

### Stop the user-level agent daemon

`teshi daemon` without `--project` targets the persistent user-level agent daemon:

```powershell
teshi daemon stop          # request graceful shutdown of the global agent daemon
teshi daemon stop --force  # force-close the verified global daemon if graceful shutdown fails
```

### Stop the project web daemon

The legacy project-level `teshi web` daemon is addressed with `--project`:

```powershell
teshi daemon --project PATH stop          # request graceful shutdown of that project's web daemon
teshi daemon --project PATH stop --force  # force-close the verified project daemon if graceful shutdown fails
```

Stop remains available while an updater holds the installation gate. The command bypasses
HTTP proxies for loopback requests, checks HTTP status and daemon process/project identity,
and only reports success after the captured process generation exits. Failed shutdowns
retain the manifest; cleanup cannot remove a replacement daemon's manifest. Force close
requires a matching process creation identity recorded by the daemon, and uses Windows
process handles or Linux pidfds. Legacy manifests without that identity are refused for
force close. Other Unix platforms support graceful shutdown but not force close.

### Requirement library (`teshi requirements`)

Requirement Markdown lives in a **user-level store**, not in the project you have open. Test points remain per-project under `testpoints/testpoints.json`.

```bash
teshi requirements path
teshi requirements import-project --dry-run
teshi requirements import-project --yes
teshi --requirements-root D:\Docs\teshi-requirements requirements path

teshi requirements list                         # current working directory project
teshi requirements list --project ../other
teshi requirements list --all-projects
teshi requirements list --unassigned-project    # no project associations
teshi requirements list --iteration "Sprint 12" --json
teshi requirements list --unassigned
teshi requirements show doc-12
teshi requirements show doc-12 --json
teshi requirements edit doc-12
teshi requirements edit doc-12 --file body.md
teshi requirements edit doc-12 --file body.md --force
teshi requirements set-iteration doc-12 doc-13 --iteration "Sprint 12"
teshi requirements clear-iteration doc-12 doc-13
teshi requirements create --title "Login" --tags auth,ui --project .
teshi requirements add-tags doc-12 doc-13 --tags auth
teshi requirements remove-tags doc-12 --tags ui
teshi requirements clear-tags doc-12
teshi requirements list --tag auth --tag ui      # both tags required
teshi requirements set-tag-style ui --color red --prefix
teshi requirements set-tag-style ui --no-prefix  # keeps the color
teshi requirements clear-tag-style ui
teshi requirements list-tag-styles --json
```

`teshi` with no subcommand still opens the TUI. Only explicit `teshi requirements ...` runs the non-interactive store commands.

Document arguments (`<REF>`) resolve in this order: exact document ID, then store-relative path (`\` is treated as `/`), then a unique exact title. If a title matches more than one document, the command exits `2` and prints the candidates; use the document ID. `--json` failures print `{ "code": "...", "error": "..." }` to stdout (`ambiguous_requirement_ref` includes `matches`).

`list --json` returns a stable envelope:

```json
{
  "store_id": "reqstore-...",
  "store_path": "C:\\Users\\...\\requirements",
  "documents": [
    {
      "id": "doc-12",
      "title": "Login",
      "path": "auth/login.md",
      "iteration": "Sprint 12",
      "tags": ["auth"],
      "revision": "..."
    }
  ]
}
```

Unassigned documents use JSON `null` for `iteration`. `show` prints Markdown only; `show --json` adds the same metadata plus `body`.

`edit` on a TTY copies the current body to a temporary `.md` file and opens `$VISUAL`, then `$EDITOR`. On Windows, if both are unset, Teshi falls back to `notepad`. After the editor exits, Teshi writes through the store API and updates `_teshi.json` revision and title from the first-line H1 (`# Title`). Renaming preserves the document ID and file path. Empty titles or a missing first-line H1 fail with `invalid_requirement_title` without changing the saved document. Non-interactive agents should pass `--file` or stdin; a non-TTY with neither input fails instead of launching an editor. If the on-disk revision changed during the edit, Teshi refuses to overwrite unless `--force` is set and leaves the temp file path in the error.

`--iteration` and `--unassigned` cannot be combined. The iteration value for `set-iteration` must be `--iteration <name>` so multiple refs can be listed.

Tags are free-form, case-sensitive document metadata shared by every project. `--tags` accepts a comma-separated list; names are trimmed and empty names are rejected with `invalid_tag_name`. `add-tags` is idempotent, `remove-tags` ignores tags the document does not have, and `clear-tags` removes the whole set. Repeating `list --tag` requires every listed tag (AND). Editing tags never changes the document revision.

Tag display settings are global like the tags themselves and live in `_teshi.json` under `tag_styles`. Each tag has an optional color (`red`, `green`, `blue`, `yellow`, `magenta`, `cyan`, `gray`; case-insensitive) and a prefix flag. Prefix tags appear as colored badges before the title in the Requirements tree; other tags stay as `#tag` after the title, colored when a color is set. `set-tag-style` needs at least one of `--color`, `--no-color`, `--prefix`, `--no-prefix`, changes only the settings you name, and is idempotent. The tag does not have to be in use yet. Unknown colors fail with `invalid_tag_color` and leave the settings unchanged. `clear-tag-style` restores the default display. `list-tag-styles --json` prints `{ "tags": [{ "tag": "ui", "color": "red", "prefix": true }] }`. Style changes never change document revisions.

| Platform | Default store |
|----------|----------------|
| Windows | `%APPDATA%\teshi\requirements\` |
| Linux | `$XDG_DATA_HOME/teshi/requirements` |
| macOS | `dirs::data_dir()/teshi/requirements` |

Path resolution: `--requirements-root` → non-empty `TESHI_REQUIREMENTS_DIR` → `<app_data>/requirements`. Put the store in a separate Git repo if you want version control independent of application projects. Import copies legacy `<project>/requirements/` into the current store and rewrites that project's test-point links; it does not delete the source directory.

See [Requirements shared across projects](requirement-projects.md) for `link-project`,
`unlink-project`, `set-project-status`, and `export-project`, including identity
sharing and legacy unassigned documents.

### Test points (`teshi testpoints`) — 0.7.10+

Test points are per-project (`testpoints/testpoints.json`), while their requirement links point into the **user-level requirement store**. These commands therefore resolve both at once: `--project` (default: current directory) for the test points and `--requirements-root` (or the default store) for the linked documents.

```bash
teshi testpoints list --project .
teshi testpoints list --project . --json

teshi testpoints link add    tp-1 --project . --document doc-9 --range 0:14 --json
teshi testpoints link remove tp-1 --project . --document doc-12 --json
teshi testpoints link update tp-1 --project . --to-document doc-9 --to-range 0:14 --json
```

Ranges are `START:END` half-open **Unicode scalar** offsets into the target document body, matching the anchors the TUI writes.

`list --json` returns a stable envelope:

```json
{
  "ok": true,
  "store_id": "reqstore-...",
  "test_points": [
    {
      "id": "tp-1",
      "title": "Login",
      "review_state": "proposed",
      "links": [
        {
          "document_id": "doc-9",
          "store_id": "reqstore-...",
          "revision": "...",
          "position": { "start": 0, "end": 14 },
          "resolution": "resolved",
          "quote": "# Checkout\n\nSh"
        }
      ]
    }
  ]
}
```

`resolution` is recomputed on every read, so `list` reports `stale` as soon as an edited document no longer contains a link's quoted text. `review_state` is one of `proposed`, `approved`, `rejected`, `needs_review`.

`link remove` and `link update` select the affected link with `--document` and/or `--range`; with no selector the test point must have exactly one link. `link add` always appends, while `link update` replaces the matched link in place. Any link change on an `approved` test point resets it to `proposed`: approving is a human-only action in the Test Points tab (`5`, then `A`), and no command moves a test point back to `approved`.

`--json` failures print `{ "code": "...", "error": "..." }` to stdout and exit `1`. Codes: `unknown_test_point`, `unknown_document`, `invalid_range`, `link_not_found`, `ambiguous_link`, `requirement_store_uninitialized`, `testpoints_io`.

When the project directory belongs to a workspace (see below), every workspace directory reads and writes one shared file, `<app_data>/workspaces/<workspace-id>/testpoints/testpoints.json`, instead of the per-project path.

### Workspaces (`teshi workspace`)

A workspace groups several directories, such as a repository and its linked git worktrees, so they share test points and generated state. The registry lives at `<app_data>/workspaces/index.json`; each workspace also has a state directory `<app_data>/workspaces/<workspace-id>/`.

```bash
# Group existing directories
teshi workspace new --name teshi --dir D:/src/teshi --dir D:/src/teshi-wt

# Create a linked worktree on a new branch; the repository becomes the first directory
teshi workspace new --name teshi --from D:/src/teshi --branch dev/x --worktree D:/src/teshi-x

# Add another worktree (or an existing directory) to the workspace
teshi workspace attach D:/src/teshi-y --from D:/src/teshi --branch dev/y --base origin/main
teshi workspace attach D:/src/other-checkout

teshi workspace list --json
teshi workspace show             # the workspace owning the current directory
teshi workspace rename teshi teshi-app
teshi workspace add-ref ~/docs/specs --label specs
teshi workspace remove-ref specs
teshi workspace delete teshi     # unregisters workspace and removes its state dir; directories stay
teshi workspace init             # re-apply workspace.toml to every directory
teshi workspace archive teshi-y  # removes a linked worktree, keeps its branch
```

`list` and `show` mark missing workspace or reference directories. `add-ref` attaches a reference context directory for agents (advised as read-only in system prompts); it is not a workspace directory, is not initialized from `workspace.toml`, and is not scanned for `.feature` files. The same reference directory may be shared by several workspaces. Names `Unspecified` and `未指定` are reserved.

All requests are validated before `--from` creates anything, and a worktree whose registration then fails is removed together with its new branch. `archive` refuses a worktree with uncommitted changes, or one whose state git cannot report, unless `--force` is given. It also refuses a worktree that contains the shared build directory, because removing the worktree deletes it; with `--force` the worktree is removed and the workspace stops sharing a build directory. It never deletes a plain directory and never archives the last directory.

`<workspace-id>/workspace.toml` declares how a newly added directory is prepared. `attach` and `init` apply it; `attach --no-init` skips it:

```toml
include = ["teshi.toml", ".env.local"]  # copied from the first directory; existing files are kept
setup = ["npm ci"]                       # run inside the directory (cmd /C on Windows, sh -c elsewhere)

[env]
NODE_ENV = "development"                 # extra environment for setup commands
```

Each workspace owns a block of 100 ports starting at 20300 (the next workspace gets 20400, and so on), and each directory gets `port_base + slot`. For a Cargo project, `--target-dir` defaults to `<first directory>/target`, so workspace directories can reuse one dependency build.

Agents started from a workspace directory receive `TESHI_WORKSPACE_ID`, `TESHI_WORKSPACE_NAME`, `TESHI_WORKSPACE_ROOT`, `TESHI_WORKSPACE_STATE_DIR`, `TESHI_WORKSPACE_PORT`, `TESHI_WORKSPACE_MEMBERS` (JSON list of workspace directories; the variable name is kept), `TESHI_WORKSPACE_REF_DIRS` (JSON of `{label, path, available}`), `TESHI_WORKTREE_NAME`, `TESHI_WORKTREE_BRANCH`, and, when a shared build directory is set, `TESHI_WORKSPACE_TARGET_DIR` and `CARGO_TARGET_DIR`. Sibling directories are described in `TESHI_WORKSPACE_MEMBERS` and `get_workspace_info`; they are not automatically added as ACP extra directories. Explicit `reference_dirs` are the only extra context directories. Available reference directories are sent as ACP `additionalDirectories` when the agent advertises that capability (note: the ACP wire field does not enforce read-only access, so write boundaries depend on the external ACP agent and permission policy). Missing reference directories warn once in the TUI and do not fail session start. Native and ACP system prompts include a short workspace summary when prompt injection is on. A `CARGO_TARGET_DIR` already set in Teshi's own environment takes precedence. In the TUI AI tab, each agent conversation runs in one workspace directory, so several agents can work in different worktrees at the same time from one `teshi` window. The composer directory button shows the selected chat's working directory path. Use the button or `/dir <path>` to switch the active project and chat directory together. Requirements, Test Points, Explore, and Mind Map follow the active project. A chat with history stays in its original directory, and Teshi opens a new chat in the selected directory. The Chats sidebar groups conversations by workspace: every directory and worktree of the same workspace stays in one cluster whether or not that workspace is current. Conversations without a recorded directory default to the opened project directory, and chats that belong to no workspace appear under Unspecified. `/workspace` opens an overlay to inspect directories and reference directories, rename or unregister the workspace, and add or remove a reference; `/workspace <name|id>` switches the TUI to that workspace's primary directory. Teshi's feature and requirement tools act on the active project. Saved chats retain their working directory and restore their workspace environment when reopened.

The top bar shows `Workspace: <workspace> (<parent>/<directory>)` for the selected conversation in the AI tab and for the active project in other tabs. The directory label uses the last two components of the path, and the mobile layout shows only the workspace name. Select the label to open workspace details with that directory highlighted. From the AI tab, opening Explore or Mind Map uses the selected conversation's directory as the active project. The same chat stays selected. Teshi prompts before switching away from unsaved project edits or running project tasks.

### Remembered ACP permissions (`teshi approval`)

Grants live in `<app_data>/approvals.json` and remember an explicit ACP `session/request_permission` allow for a workspace or a standalone folder. Teshi's in-process Manual/Auto/Bypass policy is unchanged; this store is extra memory for a TUI **Remember** choice (`w` on the permission prompt). Later prompts in the same scope are auto-answered with the least-permissive allowing option.

```bash
teshi approval list
teshi approval list --workspace teshi --json
teshi approval list --workdir D:/src/orphan
teshi approval clear --workspace teshi
teshi approval clear --workdir D:/src/orphan
teshi approval clear --all
```

`list` without a filter shows every grant. `clear` requires `--workspace`, `--workdir`, or `--all`. `--json` failures print `{ "code": "...", "error": "..." }` only when a command uses that envelope; successful `--json` prints `{ "ok": true, ... }`.

### Browser GUI (`teshi web`)

Latest GPUI WASM workspace UI hosted at `https://teshi-org.github.io/app/`; the local
daemon supplies authenticated WebSocket control and preview channels:

```bash
teshi web [--project PATH] [--port PORT] [--no-open] [--dist PATH]
```

The default port is OS-selected on `127.0.0.1`; the CLI opens a one-time
fragment URL containing the port and session token. Nightly packages do not
bundle `share/web`. `--dist` is reserved for explicit local diagnostics:

```bash
bash scripts/run-web-ui-smoke.sh
teshi web --project PATH
```

See [hosted-web-ui.md](hosted-web-ui.md) for the handshake, compatibility gate,
and staged REST migration.

### Native desktop (`teshi desktop` / `teshi-desktop`)

GPUI desktop shell sharing its browser-session and settings views with GPUI Web:

```bash
teshi desktop [--project PATH]
teshi desktop path/to/project          # positional shortcut
teshi-desktop --project path/to/project
teshi-desktop path/to/project
```

Development: `cargo run -p teshi-desktop`.

### Run tests (headless)

For CI and scripts; streams runner protocol v1 events as NDJSON to stdout:

```bash
teshi run                              # all scenarios under current directory
teshi run path/to/file.feature         # all scenarios in one file
teshi run path/to/project/             # all scenarios in a directory tree
teshi run --scenario "Successful login" path/to/file.feature
teshi run --explain path/              # show which runner each scenario routes to
teshi run --explain --json path/       # the same, as JSON
teshi run --progress --report run.json path/to/file.feature
teshi run --runner-cmd "behat" --runner-cwd app path/   # ad-hoc: one runner for everything
```

Scenarios are routed by `[[runners]]` in `teshi.toml`; each selected scenario
must match exactly one rule or the run is rejected before it starts.
`--runner-cmd` bypasses routing for one run. Exit codes: `0` all passed, `1`
failure or runner error, `3` blocked only (no failures). The removed `[runner]`
section and `TESHI_RUNNER_*` variables fail with a migration hint. See
[runner-protocol.md](runner-protocol.md).

Use `--progress` to read scenario and step progress, outcomes, and evidence
locations in the terminal. `--report` writes a JSON record for later inspection,
including why a selection could not be routed. In Explore, press `r` and select a
scenario or step to inspect its current outcome and evidence in Run Details.

Requirement-library CLI E2E lives in `features/en-US/` and `features/zh-CN/` as `@cli` files and uses `teshi-requirement-cli-runner`. English CLI files are `requirement_*.feature`; Chinese CLI files use titles such as `需求列表.feature`. Run one locale's CLI files, not the whole language directory (that also contains `@web-ui` scenarios):

```bash
cargo build -p teshi-cli -p teshi-requirement-cli-runner
TESHI_BIN=./target/debug/teshi teshi run --runner-cmd ./target/debug/teshi-requirement-cli-runner features/en-US/requirements/documents/requirement_listing.feature
TESHI_BIN=./target/debug/teshi teshi run --runner-cmd ./target/debug/teshi-requirement-cli-runner features/en-US/requirements/documents/requirement_authoring.feature
TESHI_BIN=./target/debug/teshi teshi run --runner-cmd ./target/debug/teshi-requirement-cli-runner features/en-US/requirements/documents/requirement_tab.feature
TESHI_BIN=./target/debug/teshi teshi run --runner-cmd ./target/debug/teshi-requirement-cli-runner features/zh-CN/需求/文档/需求列表.feature
TESHI_BIN=./target/debug/teshi teshi run --runner-cmd ./target/debug/teshi-requirement-cli-runner features/zh-CN/需求/文档/需求编写.feature
TESHI_BIN=./target/debug/teshi teshi run --runner-cmd ./target/debug/teshi-requirement-cli-runner features/zh-CN/需求/文档/需求标签页.feature
```

The validation command and execution gates have a separate bilingual
self-bootstrap suite. It uses an independent runner and launches the selected
Teshi build as a child process, so malformed source is fixture data rather than
the executable test Feature itself:

```bash
cargo test --locked -p teshi-cli --test validation_cli_bdd -- --nocapture
```

The suite runs the `@validation-e2e` Features in both locales and reports the
actual `end_run` counts. Parser partial-AST and editor rendering contracts stay
in Rust tests because they cannot be proven by making the same target binary its
own assertion oracle.

For the supported GPUI WASM web UI smoke gate:

```bash
bash scripts/run-web-ui-smoke.sh
```

See [web-ui-self-test.md](web-ui-self-test.md) and `scripts/run-web-ui-smoke.sh`.

### HTTP API BDD (`teshi api`)

Loopback sidecar for Jinja2 HTTP envelopes (same helper used by behave):

```bash
teshi api serve                   # start/reuse sidecar; writes .teshi/api-endpoint.json
teshi api doctor                  # ping + template/steps discovery
teshi api exchange <id>           # redacted http_exchange payload
teshi api exchange <id> --plaintext
teshi api stop
```

Layout: `api/*.json.j2` (one file per HTTP call), `features/steps/*.py` importing `teshi_api.call` / `@when`. Gherkin steps use `[API]` after the keyword. Route the scenarios Teshi should walk itself to `builtin = "dispatch"`, and any scenarios your own adapter runs (for example behave) to an external rule:

```toml
[api]
templates = "api"
base_url = "https://api.example.test"
redact_keys = ["x-trace-id"]

[[runners]]
name = "api"
builtin = "dispatch"
[runners.match]
tags = ["@api"]
```

`TESHI_API_*` env vars become scenario vars (`TESHI_API_TOKEN` → `token`). GPUI **Run** lists scenarios and inspects exchanges; Gherkin editing stays in the TUI.

### Browser sidecar (`teshi browser`)

Commands for locator recording, replay, and sidecar health (see [browser-modes.md](browser-modes.md)):

```bash
teshi browser doctor              # TCP + snapshot probe; exit 1 if stale
teshi browser reconnect           # Restart embedded sidecar (refresh cdp-endpoint.json)
teshi browser sessions            # Versioned browser-profile discovery JSON
teshi browser tabs --session <id> # Windows/tabs scoped to one profile
teshi browser lookup [--session <id>] [--label <name>] [--browser-name Chromium] [--tab <id>]
teshi browser profile-label set --session <id> --label <unique-name>
teshi browser profile-label clear --session <id>
teshi browser lease acquire --session <id> --owner <label> [--ttl 300]
teshi browser lease renew --session <id> --lease-token <token> [--ttl 300]
teshi browser lease release --session <id> --lease-token <token>
teshi browser snapshot            # Page accessibility tree
teshi browser navigate <url>      # Navigate active tab
teshi browser highlight <selector>
teshi browser execute (--reference @e1 | --candidate-json '<json>' | --selector <css>) \
  --action <action> [--value-arg <text>] [--page-revision <revision>] \
  [--file <project-relative-path>] [--monitor] \
  [--wait-url <part> | --wait-text <text> | --wait-state <state> | --wait-load]
teshi browser tab open <url> --session <id> --window <id> --tab <id> --lease-token <token>
teshi browser tab close --session <id> --window <id> --tab <id> --lease-token <token>
teshi browser tab activate [--focus-window] --session <id> --window <id> --tab <id> --lease-token <token>
teshi browser tab new-window <url> --session <id> --window <id> --tab <id> --lease-token <token>
teshi browser verify --step-line N --selector <css> --action <action> [--value-arg <text>]
teshi browser replay [--until-line N] [--non-interactive] [--yes]
teshi browser serve-embedded [--navigate <url>]
teshi browser locator --session <id> --window <id> --tab <id> --lease-token <token> \
  [--purpose <text>] [--role <role>] [--text <text>] [--element-ref <ref>] \
  [--gherkin-step <text>] [--test-id-attribute <name>]
teshi browser locator-verify --session <id> --window <id> --tab <id> \
  --lease-token <token> --page-revision <revision> --candidate-json '<json>'
teshi browser evidence --session <id> --window <id> --tab <id> \
  --lease-token <token> --page-revision <revision>
teshi browser screenshot --session <id> --window <id> --tab <id> --lease-token <token> [--full-page]
teshi browser pdf --session <id> --window <id> --tab <id> --lease-token <token> [--paper A4]
teshi browser console start --session <id> --window <id> --tab <id> --lease-token <token> \
  [--level info,error] [--max-age-ms N] [--max-entries N] [--max-bytes N]
teshi browser console list|clear|stop --session <id> --window <id> --tab <id> --lease-token <token>
teshi browser network start --session <id> --window <id> --tab <id> --lease-token <token> \
  --host <exact-hostname> [--host <another-hostname>] \
  [--request-body --max-request-body-bytes N] \
  [--max-age-ms N] [--max-entries N] [--max-bytes N] [--max-body-bytes N]
teshi browser network list --session <id> --window <id> --tab <id> --lease-token <token>
teshi browser network detail <request-id> [--include-body] [--max-body-bytes N] \
  --session <id> --window <id> --tab <id> --lease-token <token>
teshi browser network clear|stop --session <id> --window <id> --tab <id> --lease-token <token>
```

Explicit agent operations require the composite session/window/tab target and an exclusive profile lease. Existing commands may omit them only when one eligible target exists. When several profiles are live, omission fails with `ambiguous_browser_target` and performs no mutation. Machine-readable failures contain a stable `code`, actionable `error`, and non-sensitive `recovery` object and exit non-zero.

The lease expires after 300 seconds of inactivity by default. An accepted browser operation using the lease refreshes its idle deadline using the configured `--ttl`. Use `lease renew` when you need to extend the deadline during a pause, and use `lease release` when finished.

Project locator configuration lives in `.teshi/settings.json`; `playwright_test_id_attributes` defaults to `["data-testid"]` and may contain project-specific alternatives.

P1 diagnostic commands appear in session discovery under `capabilities.supported_operations`; upload is advertised in `capabilities.supported_actions`. Console and network buffers are target-scoped, lease-protected, and bounded by age, entry count, and bytes. Network capture requires one or more exact `--host` filters; it never treats suffix-similar or wildcard hosts as matches. `--request-body` retains bounded raw bodies for matching requests, while list output remains metadata-only. Request detail includes the retained request body; response bodies still require `network detail --include-body`. Authorization, Cookie, token, password, secret, and caller-configured metadata fields are redacted by default, but explicitly captured request bodies are not redacted.

Add `--monitor` to `navigate` or a mutating `execute` call to capture one bounded before/after summary and structured diff around the single action dispatch. Upload uses `--action upload` with one or more repeatable `--file` arguments. Files must already exist inside the selected project root and satisfy count and size limits; failed validation returns only the failing argument index and policy reason, never a directory listing or unauthorized full path.

Activating a tab changes the active tab but does not focus its browser window unless `--focus-window` is supplied. Tab grouping is optional organization: an unavailable grouping API returns `organized: false` and a `tab_group_unavailable` warning while leaving the tabs open.

### Everyday testing path (P0/P1, no grants)

Navigation, DOM/pointer actions, assertions, screenshots, PDF, evidence, Console, and Network capture are all P0/P1: with a dedicated browser Profile and its exclusive lease (`lease acquire` / `lease release`), run the commands in the list above. No P2 grant, no popup permission, and no policy file is involved; everyday browser testing never needs them. See [browser-modes.md](browser-modes.md) for the two capability paths and what feature negotiation checks.

### Privileged browser capabilities (P2)

P2 is denied by default and is not enabled at the current broker entry. The commands below exist, and the grant lifecycle (`grant create|list|revoke|expire`) works against the shared broker, but the shipped broker generation advertises no `p2.*` feature: a P2 dispatch fails feature negotiation (`browser_capability_unavailable: required browser feature is unavailable: p2.<feature>`) before any grant check. The same error also fires when the broker declares the feature but the extension in the selected Profile does not; the broker's `recovery.feature_unavailable` / `recovery.unavailable_from` metadata tells the two sides apart, and the CLI's `recovery.guidance` hint follows it (broker-only gap → this entry cannot provide the capability; extension-only gap → check the teshi-bridge in the selected Profile, restarting the broker will not help). P2 becomes usable only when a broker build explicitly registers the matching feature and the selected Profile's extension declares it.

When a broker advertises P2 features, start with a dedicated browser Profile, acquire its lease, and approve only the exact optional permission in the `teshi-bridge` popup. Then create a short-lived grant; interactive creation requires `--yes`. Non-interactive grants additionally require `.teshi/browser-policy.json` and an exact `--acknowledge-capability`. JavaScript and raw CDP carry no Chrome optional permission; a popup permission can never substitute for a grant.

```powershell
teshi browser grant create --capability cookies --yes --session <id> --window <id> --tab <id> --lease-token <lease>
teshi browser cookies --grant-token <cookies-grant> --session <id> --window <id> --tab <id> --lease-token <lease>

# Values require both metadata and value grants.
teshi browser grant create --capability cookie-values --yes --session <id> --window <id> --tab <id> --lease-token <lease>
teshi browser cookies --include-values --grant-token <cookies-grant> --value-grant-token <value-grant> --session <id> --window <id> --tab <id> --lease-token <lease>

teshi browser content-setting notifications --grant-token <settings-grant> --session <id> --window <id> --tab <id> --lease-token <lease>
teshi browser content-setting notifications --value block --grant-token <settings-grant> --session <id> --window <id> --tab <id> --lease-token <lease>
teshi browser extensions --grant-token <management-grant> --session <id> --window <id> --tab <id> --lease-token <lease>
```

Cookie queries are bound to the selected tab URL, return metadata with values omitted by default, preserve partition metadata, and enforce entry/byte limits. Content settings are limited to `notifications`, `popups`, `geolocation`, `camera`, `microphone`, and `automatic_downloads`, always scoped to the selected origin. Extension management returns only bounded metadata; mutations remain disabled.

Use `teshi browser grant list`, `grant revoke <grant-id>`, `grant expire`, and `audit --limit N` for lifecycle and metadata-only audit inspection. Grant tokens, lease tokens, JavaScript source, CDP bodies, and Cookie values are excluded from discovery/audit. P2 MCP tools are absent by default even when the CLI supports them.

Grants and audit records live only in the current broker process; they are not written to the project. A broker restart invalidates all grants and clears the bounded audit ring. Browser artifacts are separate files under `.teshi/artifacts/browser` and remain until an explicit `artifact-cleanup` request or manual project cleanup.

### Local MCP browser-agent server

```bash
teshi mcp serve --stdio [--project PATH] [--allow-browser-mutations]
```

The newline-delimited JSON-RPC server exposes the same typed contracts as the CLI. Safe mutation tools are omitted unless `--allow-browser-mutations` is present. It supports current `server/discover` negotiation and legacy `initialize`, writes protocol messages only to stdout, and operates only against the same-host Teshi broker.

**Actions** for `execute`, `verify`, and `steps propose --action`:

| Action | Description |
|--------|-------------|
| `click` | Click element |
| `fill` | Fill input (no Enter) |
| `type` | Type sequentially without clearing or pressing Enter |
| `pointer_click` | Verified CDP pointer click; add `--focus` only when focus is intended |
| `assert_visible` | Element must be visible |
| `assert_not_exists` | No element may match the selector, including hidden elements |
| `assert_text` | Element text must match `--value-arg` |
| `select` | Select option |
| `press_key` | Press key (e.g. `Enter`) |
| `navigate` | Open URL (`--value-arg` or selector as URL) |
| `open_project` | POST `/api/v1/projects/open` with `--value-arg` absolute path |

Environment:

| Variable | Default | Effect |
|----------|---------|--------|
| `TESHI_BROWSER_AUTO_RECONNECT` | on | Auto reconnect embedded sidecar before browser commands when doctor fails |
| `TESHI_LOCATOR_STRICT` | off | Require prior `browser verify` log before `steps propose` |

---

### LLM profiles (`teshi auth`)

TUI, CLI, Desktop, and the daemon share one model-profile store under the Teshi app data directory:

| Platform | Default path |
|----------|----------------|
| Windows | `%APPDATA%\teshi\model-profiles\` |
| Linux / macOS | `$XDG_DATA_HOME/teshi/model-profiles` (often `~/.local/share/teshi/model-profiles`) |

Override the root with `TESHI_APP_DATA_DIR`. Legacy `%APPDATA%\teshi-desktop` data and older TUI `config.toml` / `auth.json` / `models/*.toml` are imported once automatically.

```bash
teshi auth login                    # interactive: provider + key → profile (activated)
teshi auth login --provider openai  # specify built-in provider id
teshi auth list                     # list profiles (keys masked)
teshi auth remove openai            # clear API key on matching provider profile(s)
teshi auth status                   # show app-data paths and profile status
teshi auth migrate                  # import keys from TESHI_* / OPENAI_* env vars into profiles
```

Built-in provider ids: `openai`, `anthropic`, `deepseek-openai`. For Ollama or other OpenAI-compatible servers, use `openai` with a custom base URL (the login flow offers an Ollama shortcut).

In the TUI, press `m` to open the model panel (same store). `/auth` shows a read-only overview.

---

## Configuration files

### Location

| Scope | Path |
|-------|------|
| LLM profiles (shared) | `<app_data>/teshi/model-profiles/*.json` + `active` pointer |
| Global (legacy / non-LLM) | `<config_dir>/teshi/config.toml` |
| Project | `./.teshi/config.toml` |
| Runner routing | `<project root>/teshi.toml` |

### Runner format (`teshi.toml`)

```toml
[[runners]]
name = "terminal"
builtin = "tui"
[runners.match]
tags = ["@tui"]

[[runners]]
name = "backend"
cmd = "teshi-runner"
args = ["--bin", "runner"]
cwd = "."
[runners.match]
paths = ["features/backend/**/*.feature"]

[api]
templates = "api"
base_url = "https://api.example.test"
redact_keys = ["x-trace-id"]
```

Older `[providers.*]` blocks and `${auth:…}` placeholders in `config.toml` are no longer the runtime LLM source of truth; they are only imported once into model profiles when the shared store is empty.

---

## Environment variables

| Variable | Default | Effect |
|----------|---------|--------|
| `TESHI_APP_DATA_DIR` | OS data dir + `teshi` | Override shared app-data root (profiles, settings, recent, default requirements store) |
| `TESHI_REQUIREMENTS_DIR` | `<app_data>/requirements` | Override the user-level requirement library path |
| `TESHI_WORKSPACES_DIR` | `<app_data>/workspaces` | Override the workspace registry and state directory |
| `TESHI_LLM_API_KEY` | — | Fallback LLM API key when no active profile has a key |
| `TESHI_LLM_BASE_URL` | `https://api.openai.com/v1` | Fallback LLM API base URL |
| `TESHI_LLM_MODEL` | `gpt-4o-mini` | Fallback LLM model name |
| `TESHI_LLM_MAX_TOKENS` | `1024` | Max tokens per completion (env fallback) |
| `TESHI_LLM_TEMPERATURE` | `0.7` | Sampling temperature (env fallback) |
| `TESHI_TUI_RUNNER` | sibling `teshi-tui-runner` | Path of the `builtin = "tui"` runner |
| `TESHI_API_SERVICE` | bundled `api_service.py` | Override API sidecar script path |
| `TESHI_API_NDJSON` | — | When set (not `0`), API helper prints `http_exchange` NDJSON to stdout |
| `TESHI_API_*` | — | Seeded into scenario `vars` (`TESHI_API_TOKEN` → `token`) |
| `TESHI_CLI` | — | Absolute path to `teshi` binary (Desktop embedded terminal sets this to the dev build) |
| `TESHI_DIAG_PATH` | — | Write diagnostic log to this file path |
| `TESHI_NO_RAW` | — | Disable raw terminal mode |
| `TESHI_NO_ALT` | — | Disable alternate screen |
| `TESHI_NO_TITLE` | — | Leave the terminal title untouched (also implied by `TESHI_TUI_RUNNER`) |
| `TESHI_OPENAI_API_KEY` | — | Legacy (migrated by `teshi auth migrate`) |

Precedence for runner settings: `teshi.toml` → environment variables → CLI flags.

---

## Step bindings (`teshi steps`) — 0.4.0+

Manage Gherkin step locators under `.teshi/step-bindings/` and `.teshi/active-step.json`.

```bash
teshi steps list --feature test/feature/login.feature
teshi steps unbound --feature test/feature/login.feature
teshi steps select --feature test/feature/login.feature --line 12
teshi steps next-unbound --feature test/feature/login.feature   # JSON output
teshi steps propose --strategy uia --value 'uia:automation_id=Btn' --action click \
  --confidence 0.9 --rationale '...' [--line 12] [--highlight-applied]
teshi steps wait --until confirmed --timeout 60 --auto-confirm
teshi steps confirm | teshi steps reject
teshi steps unbind --feature test/feature/login.feature --line 12
teshi steps set-target --feature test/feature/login.feature --kind winapp \
  --profile teshi-desktop --title 'My App'
teshi steps set-target --feature test/feature/login.feature --clear
teshi steps resolve --feature test/feature/login.feature [--until-line N]
```

- `set-target` writes a Feature-level `target` (format version 3) that replay
  prepares before the first case. `--profile` names a `[targets.<name>]` entry
  in `teshi.toml`; `--clear` removes the target.
- `--line` on `propose` must match `.teshi/active-step.json` or the command exits 1.
- `--auto-confirm` on `wait`: after timeout, confirms pending locator (default timeout 60s). On step mismatch, auto-rejects and exits 2.
- Project setting `.teshi/settings.json`: `{ "locator_auto_confirm_sec": 60 }` (`0` = manual only).

CLI `select` / `next-unbound` updates `active-step.json`; Desktop watches the file and syncs Gherkin highlight.

---

## WinUI automation (`teshi winapp`) — 0.4.0+

Requires a live native WinApp sidecar and `.teshi/cdp-endpoint.json` with
`"mode": "winapp"`. Start WinApp mode through the supported control available
in the installed Desktop/web build; the UI control name is version-dependent.

```bash
teshi winapp list-windows
teshi winapp status
teshi winapp attach --hwnd 12345
teshi winapp attach --title 'My App'
teshi winapp attach --process-name MyApp.exe
teshi winapp snapshot
teshi winapp highlight 'uia:automation_id=LoginButton'
teshi winapp execute --selector 'uia:automation_id=LoginButton' --action click
teshi winapp execute --selector 'uia:control_type=ButtonControl;name=Close' --action pointer_click --mode foreground --allow-interactive-input
teshi winapp launch --elevated 'C:\path\to\Enhook.exe'
teshi winapp replay --feature test/feature/login.feature [--scenario NAME] [--until-line N] [--yes] [--dry-run] \
  [--launch 'C:\path\to\App.exe']
```

WinApp `click` prefers UIA activation and does not guarantee real pointer
hover or pressed state. `pointer_click` moves the system pointer and sends a
foreground left-click for controls that depend on real mouse input.

`status` reports the executor and attached target Integrity Level. `launch
--elevated` starts only the WinApp executor and target through the Windows UAC
`runas` boundary; the Teshi CLI, daemon, Agent, and Web UI remain at their
existing integrity level. UAC cancellation is reported as an elevation
cancellation/denial, and the elevated executor is stopped with its WinApp
session.

`replay` checks that a window is attached before running bindings. Use `attach` or `--launch` when detached.

---

## Export (`teshi export`) — 0.4.0+

Generate standalone test projects from confirmed bindings:

```bash
teshi export --target behave --feature test/feature/login.feature --out ./tests-e2e
```

Writes `behave.ini`, `features/`, `features/environment.py`, `features/steps/`, and `pages/`. Run `behave` from the output directory.

`pointer_click` is currently supported by native `teshi winapp replay` only.
`teshi export --target behave` rejects bindings using that action with
`unsupported export action: pointer_click`; use native replay or provide a
custom behave step definition.

---

## Desktop embedded terminal

When using teshi Desktop, the embedded terminal sets `TESHI_CLI` to the bundled or dev `teshi` binary so agents do not pick up an older MSI on `PATH`. External shells must set `TESHI_CLI` explicitly or ensure `teshi --version` is >= 0.4.0.

See [desktop/README.md](../desktop/README.md) for development setup.

---

## LLM profile storage

Each profile is a JSON file under `<app_data>/teshi/model-profiles/{id}.json`. The active profile id is stored in `model-profiles/active`.

Typical fields: `id`, `name`, `provider`, `api_style`, `model_id`, `base_url`, `api_key`, `max_output_tokens`, `stream`, `http_headers`, `chat_options`.

- Desktop Settings, TUI model panel (`m`), `teshi auth`, and daemon `/api/v1/llm/profiles` all read/write this store.
- Public listings mask API keys; empty key on save preserves the previously stored key.
- When no active profile has a key, runtime falls back to `TESHI_LLM_*`.

WinApp physical pointer and shell tray actions require both `--mode foreground`
and `--allow-interactive-input`. Foreground mutations require the same permission.
Auto/background never grant physical input, including when `--yes` is used.
Inspect `requires_interactive_input` and `action_result_uncertain` JSON codes;
see [WinApp input and result contracts](winapp-modes.md#supported-actions).


## Direct requirement creation

```text
teshi requirements create --title "Sign in" --file sign-in.md --priority P1 --project . --json
teshi requirements create --title "Sign in" --stdin --json
```

`--file` and `--stdin` supply the complete Markdown document; its first H1 must
match `--title`. With neither, a heading-only document is created. `--iteration`
is optional. Omitting `--project` creates no association, including no implicit
association with the current working directory. JSON contains `ok`, `id`, `path`,
`revision`, `priority`, `iteration`, and `projects`. Store errors return a nonzero
exit code and a JSON diagnostic when requested. Use `--requirements-root` for
isolated fixtures. New default filenames use UTC microseconds; historical IDs,
paths and links are preserved. See [the implementation record](requirements-delivery-2026-10-27.md).

## WinApp owned instances and visual exploration

See [the WinApp extension contract](winapp-exploration.md) for `instance`,
`visual-plan`, and `external-check`. Check the installed executable's version
and help first: source implementation does not establish installed capability.
These extensions were authored without executing tests or window acceptance.
