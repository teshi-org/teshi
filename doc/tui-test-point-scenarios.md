# From a test point to a Gherkin scenario

## Task

Review an authored test point on the Test Points MindMap, edit long
titles safely, scaffold or reverse-extract Gherkin scenarios across the
project, verify the linked steps and live execution outcome in the
Inspector, and open the target scenario in Explore. This iteration
covers the standalone Test Points workspace and its handoff to Explore.
The [first iteration](tui-failure-review.md) covers Explore execution
and evidence, and the [second iteration](tui-first-test-point.md) covers
Requirements to the first linked test point.

## Reference study and decisions

Like the [iCode footer](https://github.com/openJiuwen-ai/iCode/blob/254782e2129c96f43015616fbeeaed96ce390c94/src/chrys/app/tui/widgets/chrome/footer.py#L111-L146)
and [Workflow controls](https://github.com/openJiuwen-ai/iCode/blob/254782e2129c96f43015616fbeeaed96ce390c94/src/chrys/app/tui/widgets/workflow/panel.py#L514-L521),
controls on both the Canvas and the Linked Inspector are derived from
the active node and coverage state rather than showing all ten node
operations unconditionally. Following the [iCode Diff screen](https://github.com/openJiuwen-ai/iCode/blob/254782e2129c96f43015616fbeeaed96ce390c94/screenshots/diff.png)
and Teshi's existing style guide, the detail pane claims enough minimum
readable width at 80 columns so titles, Gherkin steps, and errors stay
legible without sacrificing the MindMap canvas. All components reuse
`theme.rs`, `render_chip_action_bar`, `input_with_cursor`, and the
documented Gherkin syntax palette without adding dependencies.

| Priority | Observed condition and impact | Change and user benefit |
|---|---|---|
| P0 | In CLI lazy-feature mode, startup ran `sync_test_point_scenario_refs()` before `lazy_features` was installed (while `project.features` was empty), clearing persisted `scenario_refs`. Scaffolding `g` then saw only `checkout.feature` (`len == 1`) and appended a `Login` scenario into `checkout.feature`. | Install `lazy_features` before startup restoration and cache a lightweight full-project feature snapshot for Test Points (`loaded` features first, followed by unloaded catalog files). Existing links survive startup, `g` writes into the matching `login.feature`, `S` extracts across all `.feature` files, and `r` loads and runs unloaded linked features. |
| P0 | Pressing `o` on an uncovered test point (or on a linked scenario inside an unloaded lazy `.feature` file) returned `Err` out of `handle_action` and terminated the TUI. `Enter` on empty requirement links had the same crash. | Handle missing/unloaded scenarios and empty requirement links gracefully with localized status guidance, and lazily load the target feature via `ensure_tool_feature` before jumping to Explore. |
| P0 | At 80×24, the rigid 72%/28% split left only 20 interior columns for the Inspector, clipping status, titles, scenario names, and `[g]`/`[o]` hints. Initial open and `i` inline edit also left deep leaves off-screen so users typed blindly. | Reserve at least 38 columns for the Inspector at 80 columns (`42/38`), scaling smoothly up to `48` columns (`56/40` at 96, `72/48` at 120, `112/48` at 160). Auto-reveal the selected node on initial layout and resize, and render a dedicated 1-row themed inline title bar above the canvas so long Unicode titles and the caret stay visible. |
| P1 | Empty canvases showed 10 node buttons across 2 rows; linked leaves hid `Open [o]` behind a clipped label while offering redundant `Gen [g]`; uncovered leaves offered dead `Run [r]`; Inspector had no clickable workflow buttons. | Gate Canvas and Inspector action chips by state: empty shows only `+Test point [a]` and `Extract [S]`; uncovered leaf leads with `Scaffold [g]`; linked leaf leads with `Open [o]` and `Run [r]` (hiding `Run` while busy); root hides `+Sib`/`Edit`/`Del`. Folding the root no longer misreports the map as empty. |
| P1 | Branch/Root Inspector summaries and status messages for `g`/`S`/`r`/`d`/`u` were hardcoded in English inside the Chinese UI (`Node:`, `Direct children:`, `[a] +Child`, `… +N steps`). Failed scenarios showed no error reason, and Gherkin steps did not follow `tui-style-guide.md` colors (and sliced UTF-8 by raw prefix byte length). | Localize every Test Points Inspector label, branch coverage tally, and action status message in `zh-CN` and `en`. Wrap long titles, notes, and hints cleanly; show recorded failure/blocked reasons directly beneath failed scenarios; color `Given`/`When`/`Then`/`And` with `PRIMARY`/`WARNING`/`SUCCESS`/`TAB_INACTIVE` using cell-width truncation. |

## Live terminal comparison

Excerpts from `tmux capture-pane -p` on the same lazy-loaded login
project (`features/checkout.feature` + `features/login.feature`, with
`tp-login-keep-user` uncovered and `tp-login-fail` tagged
`@teshi-tp:tp-login-fail` in `login.feature`) at 80 × 24.

### Uncovered test point (80×24, zh-CN)

Before

```text
╭测试点思维导图（全部）──────────────────────────────────╮╭检查器 [普通]───────╮
│  ╭─────────────────╮     ┌────────────┐     ┌──────────││ ○ 未生成场景   id: │
│  │ ◆ fix-pop  [1]  │─────│ ▾ Login    │─────│ ▾ Authent││标题: Login 密码错  │
│  ╰─────────────────╯     └────────────┘     └──────────││层级路径: Login / A │
│                                                        ││已关联场景 [o]：    │
│ +子节点   +同级   编辑   删除   生成   运行   提取     ││尚未生成场景 — 按 [ │
│ 筛选   全屏   居中                                     ││                    │
╰────────────────────────────────────────────────────────╯╰────────────────────╯
```

After

```text
╭测试点思维导图（全部）──────────────────╮╭检查器──────────────────────────────╮
│─────────────────────────────────────╮  ││ ○ 未生成场景   tp-login-keep-user  │
│gin 密码错误后应保留用户名 🔐 HTTP … │  ││标题: Login 密码错误后应保留用户名  │
│─────────────────────────────────────╯  ││  🔐 HTTP 401                       │
│                                        ││层级路径: Login / Authentication    │
│                                        ││已关联场景 [o]：                    │
│ 生成   +同级   +子节点   编辑   删除   ││尚未生成场景。按 [g] 一键生成       │
│ 提取   筛选   全屏   居中              ││Gherkin 场景框架。                  │
│                                        ││ 生成场景 [g]                       │
╰────────────────────────────────────────╯╰────────────────────────────────────╯
```

### Linked test point & live failure feedback (80×24, zh-CN)

Before (`login.feature` was unloaded in lazy mode and startup wiped `scenario_refs`)

```text
╭检查器 [普通]───────╮
│ ○ 未生成场景   id: │
│标题: Rejected pass │
│已关联场景 [o]：    │
│尚未生成场景 — 按 [ │
╰────────────────────╯
```

After (immediately shows `login.feature` steps, and after `r` displays live failure reason)

```text
╭检查器──────────────────────────────╮
│ ✖ 运行失败   tp-login-fail         │
│标题: Rejected password returns 401 │
│已关联场景 [o]：                    │
│ ✖ Rejected password                │
│   features/login.feature           │
│   expected 200, got 401            │
│   Given the API is running         │
│   When I POST /api/login with a wr │
│   Then status is 200               │
│   And a session cookie is set      │
│ 打开场景 [o]   运行 [r]            │
╰────────────────────────────────────╯
```

### Inline title editing (80×24, zh-CN)

```text
Before   (selected leaf off-screen to the right; user typed blindly)
After    │ 标题  码错误后应保留用户名 🔐 HTTP 401▏│   保存 [Enter]
```

### Workflow efficiency & reliability

| Task step | Before | After | User benefit |
|---|---|---|---|
| Inspect linked scenario in unloaded `.feature` | Appeared `Uncovered`; required switching to Explore (`4`), finding file, returning | Visible immediately on opening Test Points (`2`) | Zero manual detour; preserves existing links |
| Scaffold `Login` test point (`g`) | Wrote into wrong file (`checkout.feature`) in lazy mode | Writes directly into matching `features/login.feature` | Eliminates manual cut-and-paste cleanup |
| Open linked scenario in Explore via mouse | Double-click hidden scenario row (or crash on unloaded lazy file) | Single click on Inspector **Open [o]** / **打开场景 [o]** | One click; safely loads lazy feature |
| Press `o` on uncovered point or `Enter` on empty links | Exited/crashed the TUI with `Err` | Stays in Test Points with localized recovery hint | Eliminates unexpected TUI exits |
| Empty project start | 10 buttons across 2 rows + raw English Inspector | 2 actions (`+Test point [a]`, `Extract [S]`) + localized guidance | Removes 8 invalid controls |

### Adaptive layout measurements

| Terminal | Canvas / Inspector before | Canvas / Inspector after | Verified in `zh-CN` and `en` |
|---|---:|---:|---|
| 80×24 | 58 / 22 | 42 / 38 | Wrapped Unicode title, Gherkin steps, inline caret, `g`/`o`/`r`, mouse click |
| 96×24 | 69 / 27 | 56 / 40 | Smooth resize without losing selection or clipping Inspector |
| 120×32 | 86 / 34 | 72 / 48 | Full branch context alongside wrapped Inspector details |
| 160×40 | 115 / 45 | 112 / 48 | Wide canvas with balanced Inspector, then resize back to 80×24 |

## Verification

- Local interactive comparison: `target/teshi-w3-review.html` (32 before/after tmux pairs across 2 locales, 4 sizes, 4 states) and `target/teshi-w3-review.png`.
- End-to-end live `tmux` verification in both `zh-CN` and `en` on isolated copies of `demo/explore-run-details`:
  - Confirmed `o` on an uncovered test point stays alive with localized guidance.
  - Confirmed live terminal resize across `80×24 → 96×24 → 120×32 → 160×40 → 80×24`.
  - Confirmed `g` scaffolds `@teshi-tp:tp-login-keep-user` into `features/login.feature` while leaving `features/checkout.feature` untouched.
  - Confirmed SGR mouse click on the Inspector's **Open [o]** / **打开场景 [o]** chip jumps straight to Explore on `login.feature` with the new scenario selected.
  - Confirmed `r` executes `Rejected password` via the demo runner and updates the MindMap node and Inspector with `✖` and `expected 200, got 401`.
- Automated Ratatui `TestBackend` regression tests: `cargo test -p teshi-tui --locked --lib test_points_scenario_handoff` (4 new tests covering empty/filtered contextual actions, folded root, 4 sizes + 64×24 single-pane mode, Unicode wrapping & inline caret, lazy-feature ref preservation / scaffolding / safe `o` & `Enter` / cross-file `S`, and failure reason + Gherkin palette).
- Full quality gates: `cargo fmt -p teshi-tui -- --check`, `cargo clippy -p teshi-tui --locked --all-targets --all-features -- -D warnings`, `cargo check --workspace --exclude teshi-web --locked`, and `cargo test -p teshi-tui --locked --lib` (**1,361 passed, 0 failed, 3 ignored**).

## Suggested next iteration

- **MindMap (`5`)**: Defer the AI panel on narrow/empty trees so the step trie claims readable width, localize remaining tree hints, and align step-to-Explore/AI handoffs with Waves 1–3.
