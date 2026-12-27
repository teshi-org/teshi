# Explore failure review

## Task and scope

Run the visible cases in a Feature, explain a failed Gherkin check, compare
its evidence and optionally prepare a question for AI. This pass changes
Explore and the handoff to the AI composer. The requirements filter,
test-point badges, Gherkin source editor, runner protocol, attachment
redaction and global key map keep their existing roles.

## Reference study

Reviewed the [iCode screens](https://github.com/openJiuwen-ai/iCode/tree/254782e2129c96f43015616fbeeaed96ce390c94/screenshots)
for Home, Workflow, Diff and Trajectory alongside the Textual implementation.
The reference observations come from upstream screenshots and source.
The terminal trials below ran Teshi locally.

| Reference behavior | Already present in Teshi | Decision and benefit |
|---|---|---|
| [Workflow](https://github.com/openJiuwen-ai/iCode/blob/254782e2129c96f43015616fbeeaed96ce390c94/src/chrys/app/tui/widgets/workflow/panel.py#L514-L521) separates run selection from the active view and gates controls by execution state | Run history, evidence tabs, queued and live case events | Name the run scope and remove the duplicate run target while busy. Users can tell whether they will execute one scenario or the visible Feature. |
| [Status bar](https://github.com/openJiuwen-ai/iCode/blob/254782e2129c96f43015616fbeeaed96ce390c94/src/chrys/app/tui/widgets/chrome/status_bar.py#L563-L602) trades labels for content as space shrinks | Responsive top bar, sidebar and mobile switcher | Compact the tree, tab counts and timestamp first. The failure reason and HTTP code remain readable. |
| [Footer](https://github.com/openJiuwen-ai/iCode/blob/254782e2129c96f43015616fbeeaed96ce390c94/src/chrys/app/tui/widgets/chrome/footer.py#L111-L146) derives visible actions from current bindings | Themed key hints and overflow menus | Put Inspect and Expand first. Fullscreen offers section navigation, next match, pan and scroll only when applicable. Clicks and keys share the modal handler. |
| [Trajectory](https://github.com/openJiuwen-ai/iCode/blob/254782e2129c96f43015616fbeeaed96ce390c94/src/chrys/app/tui/widgets/trajectory/panel.py#L389-L418) coordinates active tabs and focus, then [reflows the active view](https://github.com/openJiuwen-ai/iCode/blob/254782e2129c96f43015616fbeeaed96ce390c94/src/chrys/app/tui/widgets/trajectory/panel.py#L676-L720) | Per-scenario step memory, evidence filters and independent scroll | Use the same selection path for clicks and keys. Remember manual choices and remove invisible hit regions after a resize. |
| [Diff view](https://github.com/openJiuwen-ai/iCode/blob/254782e2129c96f43015616fbeeaed96ce390c94/screenshots/diff.png) keeps the resource list subordinate to the change | Shared dialog cards, muted borders, selection fills and scrollbars | Reuse the palette and component styles. Use one-cell run markers so the failed case stays recognizable on a highlighted row. |

## Observed problems and fixes

| Priority | Trigger and effect | Change and user benefit |
|---|---|---|
| P0 | First visit to Rejected password showed PASSED for Given and Enter opened an overview screenshot. The case had failed. | Match failed steps by source line, then normalized text. Open the first failed comparison in the selected exchange. The user can immediately read expected and actual values. A previously selected step still wins on return. |
| P0 | At 80 columns, a 42-column file tree left 17 interior cells each for Steps and evidence. The English summary collided with the title. | Show the file name beside a clickable pane strip, reclaim the tree width and budget both titles. The user retains location and sees the selected Then clause. |
| P1 | At 120 columns, long URLs displaced the HTTP code. A prefix or scrollbar consumed the last digit of the error. | Reserve the code and scrollbar cell, elide the URL middle, omit optional metadata when cramped and wrap the reason. The inspector retains the recorded data. |
| P1 | An unreported step in a blocked scenario could say IDLE. Identical dots also required color perception. | Label the scenario outcome, keep the runner reason, add recovery hints and distinguish the explicit routed cancellation reason from other skips. The operator can choose between checking a target, configuring a runner and retrying. |
| P1 | The Detail button advertised Enter but only moved focus. The history action displaced inspection, even without a run. | Label the focus control separately and put Enter on the actual evidence action. The history button opens the selector when available. Users can explore the same paths by pointer and keyboard. |
| P1 | The documented a command returned an unimplemented message. A narrow first visit to AI opened Chats. | Prepare a removable scenario attachment and an editable question, keeping existing draft text and refreshing matching attachments. The focused composer opens directly. Nothing is sent automatically. |
| P2 | Very long Gherkin and metadata still exceed the width of a split view. | Keep horizontal scrolling, allow manual detail collapse, and widen Steps on large screens. Full step text remains accessible. |

## Text prototypes

Before, with the failed case selected in Scenarios

```text
Files (42)     │ Scenarios                     ● Rejected password
               │ Steps (19)      │ Run Det   Hide [d]
               │ Then status is  │ the API…  PASSED
               │                 │ Screenshots 1
               │                 │ Runs           ⋯
```

After, at the same point in the task

```text
Files   Cases   Steps   Details                           login.feature
✗ Rejected password
Run case [r]   Detail   Edit [e]   AI draft [a]
Steps (38)                         │ Run Details (42)
Then status is 200                 │ status is 200   FAILED
                                   │ expected 200, got 401
                                   │ Inspect [Enter]   Expand [Space]
```

## Reproduction and measurements

The baseline used the uncommitted checkout before this pass. Both builds
ran in tmux with separate copies of [the offline demo](../demo/explore-run-details),
image protocol disabled and `TESHI_LOCALE` set to `en` or `zh-CN`.
Use `cargo build --locked -p teshi-cli`, then start `../../target/debug/teshi .`
inside the demo. Press `4`, select login with `j`, press `r` and wait for
two passes, one failure and one blocked case. From the last case, press
`l k k` to select Rejected password in Scenarios.

Counting from that selection to the full comparison, the measured forward
route took **8 keys** before (`l j j Enter Tab Tab Tab Tab`) and **1 key**
after (`Enter`). The old route could also go backwards through the sections.
This count applies to the demo's third step and fifth HTTP section.
Press `Esc` to return. Press `a` to prepare the AI draft.

| Terminal | Tree / Steps / Details before | After in Scenarios | Visible result |
|---|---|---|---|
| 80×24 | 42 / 19 / 19 | hidden / 38 / 42 | Four evidence families, complete error and both key hints |
| 96×24 | 42 / 30 / 24 | hidden / 43 / 53 | Counts fit beside the evidence families |
| 120×32 | 42 / 38 / 40 | 42 / 38 / 40 | Full HTTP status survives at the original pane width |
| 160×40 | 48 / 38 / 74 | 48 / 50 / 62 | Full demo When clause, HTTP URL and media type fit |

Widths include borders. The file tree can shrink to 24 columns before
sharing a 38-column step pane and 40-column evidence pane. Below the
combined 102 cells, Files and evidence alternate. Below 70 columns or 12
content rows, use the single-pane switcher. A resize never saves a new
collapse preference.

### Actual 80×24 terminal excerpts

The following rows come from `tmux capture-pane -p`. Color and focus fills
are absent from this text export.

Before, first visit

```text
╭Features (2) [/] File search────────────╮╭Scenarios (4)ed, 1 failed, 1 blocked╮
│   checkout                             ││  ● Successful login                │
│   login                                ││  ● Rejected password               │
│                                        ││  ● Locked account                  │
│                                        ││  ● Unavailable target              │
│                                        ││ Run   Detail   Edit                │
│                                        │╰────────────────────────────────────╯
│                                        │╭Steps────────────╮╭Run Det Hide [d] ╮
│                                        ││ Given the API is││the API…  PASSED │
│                                        ││  When I POST /ap││ Screenshots 1   │
│                                        ││  Then status is ││  expected 200,  │
│                                        ││   And a session ││got 401          │
│                                        ││                 ││▣ overview.png  6│
│                                        ││                 ││ .teshi/ru…ew.png│
│                                        ││                 ││  preview unavail│
```

After, first visit

```text
  Files   Cases   Steps   Details                                 login.feature
╭Scenarios (4)──────────────────────────────────2/4 passed, 1 failed, 1 blocked╮
│  ✓ Successful login                                                          │
│  ✗ Rejected password                                                         │
│  ✓ Locked account                                                            │
│  ◆ Unavailable target                                                        │
│ Run case [r]   Detail   Edit [e]   AI draft [a]                              │
╰──────────────────────────────────────────────────────────────────────────────╯
╭Steps───────────────────────────────╮╭Run Details─────────────────── Hide [d] ╮
│ Given the API is running           ││status is 200  FAILED                   │
│  When I POST /api/login with a wron││ Screenshots   API   Logs   All         │
│  Then status is 200                ││ expected 200, got 401                  │
│   And a session cookie is set      ││                                        │
│                                    ││POST https://demo.t….test/api/login 401 │
│                                    ││ 128 ms · req 36 B · res 27 B           │
│                                    ││ ✗ status_ok                            │
│                                    ││▸ 1 Request headers                   2 │
│                                    ││▸ 2 Request body                   36 B │
│                                    ││▸ 3 Response headers                  1 │
│                                    ││▸ 4 Response body                  27 B │
│▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄││ Inspect [Enter]   Expand [Space]     ⋯ │
╰────────────────────────────────────╯╰────────────────────────────────────────╯
```

After Enter

```text
 Inspect | POST https://demo.teshi.test/api/login · 401 · 128 ms
 5 / 7  Assertions   line 1 / 1
✗ status_ok · expected 200 · actual 401
```

### Validation coverage

- Repeated the same run in both locales. Resized through the four sizes
  and back to 80×24 in the same session. Expanded HTTP previews, paged,
  returned to Scenarios, checked the blocked target, clicked Inspect and
  clicked Back using SGR mouse input. Opened an unsent AI draft.
- In a separate demo copy, added long mixed-language steps with CJK,
  fullwidth Latin letters, a combining accent and a lock emoji. Shift-wheel
  moved the Steps viewport independently of evidence during resize.
- Run `cargo test -p teshi-tui --locked --lib failure_review` for TestBackend
  coverage of the layout, status vocabulary, pointer vs. keyboard selection,
  search dismissal, wheel, remembered step and unsent AI draft.

## Other tasks observed at 80×24

These remain separate follow-up tasks. They were observed in a project
without requirements or test points.

| Priority | Condition and impact | Proposed user benefit |
|---|---|---|
| P1 | Requirements shows an incomplete scope hint and edit actions next to an empty preview. | Give creation and opening a document precedence so a new user can begin without finding a hidden command. |
| P1 | Test Points offers many node operations before any node exists. The inspector clips the scenario count. | Show creation and extraction first, then reveal node-specific actions once there is a test point. |
| P2 | MindMap retains a preview and composer alongside an almost empty tree. The input hint is truncated. | Defer the secondary pane until a step is selected so the first action and available map width are clear. |
