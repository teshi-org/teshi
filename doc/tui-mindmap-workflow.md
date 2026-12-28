# From the MindMap step trie to Explore and AI draft

## Task

Inspect shared Gherkin steps in the MindMap trie, switch between
scenarios that share a step, jump straight to the active scenario and
step in Explore, or prepare an editable AI review draft without
accidental auto-sending. This iteration covers the MindMap tab (`5`)
and its handoffs to Explore (`4`) and AI (`3`). Earlier iterations
covered [Explore failure review](tui-failure-review.md),
[Requirements to first test point](tui-first-test-point.md), and
[Test Points to Gherkin scenarios](tui-test-point-scenarios.md).

## Reference study and decisions

Consistent with the [iCode footer](https://github.com/openJiuwen-ai/iCode/blob/254782e2129c96f43015616fbeeaed96ce390c94/src/chrys/app/tui/widgets/chrome/footer.py#L111-L146),
[Workflow controls](https://github.com/openJiuwen-ai/iCode/blob/254782e2129c96f43015616fbeeaed96ce390c94/src/chrys/app/tui/widgets/workflow/panel.py#L514-L521),
and [Diff split](https://github.com/openJiuwen-ai/iCode/blob/254782e2129c96f43015616fbeeaed96ce390c94/screenshots/diff.png),
secondary surfaces yield space when the terminal is narrow or the tree
is empty, and controls reflect what is actually actionable on the
selected node. All additions reuse `theme.rs`, `render_chip_action_bar`,
and `ai_context::ContextCapsule` with zero new dependencies.

| Priority | Observed condition and impact | Change and user benefit |
|---|---|---|
| P0 | Switching to MindMap (`5`) opened with the root collapsed (`▶ fix-mindmap`), leaving a 1-line tree, a blank `Preview` box, and a 36-col cramped AI input (`› 输入消…`). Users needed `l l` just to see the first step. | Auto-expand the root and select the first step on entering MindMap (keeping `init_tree_state` behavior intact for existing unit contracts). Pressing `5` reveals both the step hierarchy and live Scenario Preview in **0 extra keys**. |
| P0 | Pressing `a` (`Ask AI`) in MindMap auto-submitted a raw English message without user review, triggered `resolve active native LLM configuration` errors when unconfigured, and landed in the narrow full-width Chats drawer at 80×24. | Align MindMap `a` with Wave 1's Explore AI draft: mount a removable `[MindMap]` `ContextCapsule` (step, path, occurrences, active scenario preview), prefill an editable localized prompt only when empty, focus the composer directly even at 80×24, and never auto-send. |
| P0 | At 80×24 and 96×24, a rigid 55/45 split with a 50/50 vertical right pane gave Scenario Preview only 10 rows and crushed the AI composer into 36–43 cols. Empty projects also rendered blank Preview + cramped AI panes. | Empty trees stay full width with localized guidance (`前往探索 [4]` / `AI 对话 [Enter]`). At 70–101 cols, browsing the tree gives full height to Scenario Preview (`42/38` at 80×24, `50/46` at 96×24) and defers embedded AI until focused (`Enter` or **AI Chat** widens the right pane to 50–52 cols). At 102+ cols, all three surfaces display cleanly together. |
| P1 | MindMap had no direct way to open the previewed scenario in Explore; `Locations [o]` appeared on single-location steps as a silent no-op; `Preview`, `Open Scenario`, `Scenario:`, and `Background` were hardcoded English in Chinese UI. | Add `e` / **Open in Explore [e]** right in Scenario Preview to jump directly to the exact Feature, Scenario, and Step in Explore. Show `Switch (N) [o]` only when `N > 1` (and give clear localized feedback if `o` is pressed on a single-location step). Localize every MindMap heading, dropdown, empty state, and status message in `zh-CN` and `en`. |

## Live terminal comparison

Excerpts from `tmux capture-pane -p` on `features/login.feature`
(containing shared CJK + emoji step `Given API 服务已启动 🔐` across
`Successful login` and `Rejected password 密码错误`) at 80 × 24.

### Opening MindMap with `5` (80×24, zh-CN)

Before

```text
╭思维导图 [当前功能]───────────────────────╮╭Preview───────────────────────────╮
│▶ fix-mindmap                             ││                                  │
│                                          │╰──────────────────────────────────╯
│                                          │╭AI ────────────────────── Manual ─╮
│                                          ││ 提示：运行 'teshi auth login'    │
│                                          ││╭────────────────────────────────╮│
│                                          │││› 输入消…   #   $   /   发送 ↵  ││
│                                          ││╰────────────────────────────────╯│
│ 展开   AI 面板   问 AI   位置            ││  Agent ▾ · 模型      /home/…dmap │
╰──────────────────────────────────────────╯╰──────────────────────────────────╯
```

After

```text
╭思维导图 [当前功能]─────────────────────╮╭Scenario (1/2): Successful login────╮
│▼ fix-mindmap                           ││  Scenario: Successful login        │
│  ▶ API 服务已启动 🔐                   ││     Given API 服务已启动 🔐        │
│                                        ││      When I POST /api/login with va│
│                                        ││      Then status is 200            │
│                                        ││       And a session cookie is set  │
│ 展开   AI 草稿   侧栏   切换(2)        ││ 打开场景   切换(2)   AI 对话       │
╰────────────────────────────────────────╯╰────────────────────────────────────╯
```

### Switching scenario locations (`o`) & safe AI draft (`a`) at 80×24 (zh-CN)

```text
╭切换场景位置──────────────────────╮
│▸ login: 场景: Successful login   │
│  login: 场景: Rejected password …│
╰──────────────────────────────────╯
打开 [Enter] 关闭 [Esc]
```

After pressing `a`

```text
  [MindMap] API 服务已启动 🔐  ×
╭────────────────────────────────────────────────────────────────────────────╮
│› 请结合这个 Gherkin 步骤与场景上下文，分析潜在边界条件或优化建议           │
│  。                                                                发送 ↵  │
╰────────────────────────────────────────────────────────────────────────────╯
 输入  灵犀 › 对话 │  设置 [F10] 帮助 [?]                         退出 [Ctrl+Q]
```

### Workflow efficiency & reliability

| Task step | Before | After | User benefit |
|---|---|---|---|
| Enter MindMap (`5`) and view first scenario | `5 l l` (3 keys) | `5` (1 key) | 2 fewer keys; immediate step & preview context |
| Open previewed scenario & step in Explore | Switch to `4`, locate Feature/Scenario/Step manually | `e` or click **Open in Explore [e]** | 1 key / 1 click straight to the exact step |
| Ask AI about a MindMap step at 80×24 | Auto-sent raw English prompt, threw config error, landed in Chats sidebar | Editable draft + removable `[MindMap]` capsule in focused composer | Zero accidental sends; existing draft preserved |
| Empty project on MindMap (`5`) | 55/45 split with blank `Preview`, 36-col AI box, 4 dead buttons | Full-width localized empty guidance with **Explore [4]** & **AI Chat [Enter]** | Zero blank chrome or dead controls |

### Adaptive layout measurements

| Terminal | Tree / Right before | Tree / Right after (browsing Tree) | Verified in `zh-CN` and `en` |
|---|---:|---:|---|
| 80×24 | 44 / 36 (10-row Preview + 10-row AI) | **42 / 38** (22-row full Preview; `Enter` → **30 / 50** with AI) | Entry, `o` dropdown, mouse click `Explore`, `a` AI draft, `Enter` AI focus |
| 96×24 | 53 / 43 (10-row Preview + 10-row AI) | **50 / 46** (22-row full Preview; `Enter` → **44 / 52** with AI) | Smooth resize across all 4 tiers without losing selection |
| 120×32 | 66 / 54 (50/50 Preview/AI) | **62 / 58** (42/58 Preview/AI) | All 3 surfaces comfortable with full step text & composer |
| 160×40 | 88 / 72 (50/50 Preview/AI) | **83 / 77** (42/58 Preview/AI) | Balanced wide workspace, then resize back to 80×24 |

## Verification

- Local interactive comparison: `target/teshi-w4-review.html` (32 before/after tmux pairs across 2 locales, 4 sizes, 4 states) and `target/teshi-w4-review.png`.
- End-to-end live `tmux` verification in both `zh-CN` and `en`:
  - Confirmed `5` auto-expands root and displays `Given API 服务已启动 🔐` and `Scenario (1/2): Successful login` immediately.
  - Confirmed `o → Down → Enter` switches to `Rejected password 密码错误`, and real SGR mouse click on **打开场景** / **Explore** jumps straight into Explore on `login.feature` and that scenario/step.
  - Confirmed `a` opens the focused AI composer directly at 80×24 with `[MindMap] API 服务已启动 🔐  ×` attached and editable prompt prefilled (zero auto-send errors).
  - Confirmed `Enter` at 80×24 expands the embedded AI panel on demand and `Esc` returns cleanly to the tree.
- Automated Ratatui `TestBackend` regression tests: `cargo test -p teshi-tui --locked --lib mindmap_ux` (3 new tests covering empty-tree deferral & zero dead actions, entry auto-expand + 4 sizes + 64×24 single-pane + localized dropdown, and `e` Explore handoff + safe `a` AI draft + draft preservation).
- Full quality gates: `cargo fmt -p teshi-tui -- --check`, `cargo clippy -p teshi-tui --locked --all-targets --all-features -- -D warnings`, `cargo check --workspace --exclude teshi-web --locked`, and `cargo test -p teshi-tui --locked --lib` (**1,364 passed, 0 failed, 3 ignored**).
