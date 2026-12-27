# From a requirement to the first linked test point

## Task

Find a saved requirement in the tree, review its Markdown, add a test
point, then verify the link in Test Points. This iteration covers the
Requirements workspace and the handoff to the existing Test Points map.
The [previous iteration](tui-failure-review.md) covers execution and evidence.

## Decisions

The [iCode footer](https://github.com/openJiuwen-ai/iCode/blob/254782e2129c96f43015616fbeeaed96ce390c94/src/chrys/app/tui/widgets/chrome/footer.py#L111-L146)
derives actions from the active bindings. Its
[status bar](https://github.com/openJiuwen-ai/iCode/blob/254782e2129c96f43015616fbeeaed96ce390c94/src/chrys/app/tui/widgets/chrome/status_bar.py#L563-L602)
drops secondary detail as available width changes. Teshi already has
action chips, a mode badge, a focus breadcrumb and an overflow menu.
Using these components preserves the existing colors and mouse behavior.
The [iCode Diff screen](https://github.com/openJiuwen-ai/iCode/blob/254782e2129c96f43015616fbeeaed96ce390c94/screenshots/diff.png)
also shows why a resource list can give space to a document under review.

| Priority | Observed condition and impact | Change and user benefit |
|---|---|---|
| P0 | An empty linked map showed an English instruction for `e` and a button for `i`. In linked preview, `i` opens a filter. | Offer one Add action for a saved document. Press `a` from either preview or click the button from the tree. The user starts typing without entering map edit mode first. |
| P0 | Long titles lost both the suffix and caret at the node edge. The status bar still said NORMAL. | A single themed field follows the cursor in terminal cells, leaving the map visible below. INSERT identifies the keyboard target. Users can inspect either end with Home and End. |
| P0 | A draft could supply a link before its revision existed on disk. Saving a blank point could report success. | Ask for Ctrl+S before creating a link, keep unsaved text, and report missing files or missing content separately. Blank input removes the temporary node. Only a persisted change reports success. |
| P1 | At 80 columns, the 42-column tree split HTTP from 401. The English heading cut through the delivery state and the Chinese layout counted priority bytes. | Reserve 48 columns for the document when the tree can keep 30. The tree wraps labels and can use a second action row. Keep scope, a specific iteration and search visible first. Measure the priority label and its click target in cells, shorten it before dropping the dirty marker or mode. |
| P1 | Folding the last branch hid every leaf, replacing the entire map with an empty message. | Count hidden descendants when detecting an empty map. The branch stays selectable for expansion. |
| P2 | With no library, one line of guidance was clipped and the editor offered Edit without a document. | Wrap the tree guidance, offer New in the empty preview and explain when points become available. A filtered tree retains its separate search and scope messages. |

## Live terminal comparison

Excerpts from the same document in an 80 × 24 tmux window, with border
padding and blank lines omitted.

Before

```text
Current project · Folders · Iteration: A │ Requirement [planne Priority: Unset
                                         │ • Invalid password returns HTTP
                                         │ 401.
                                         │ Linked test points
                                         │ (no linked test points · [e] edit)
                                         │ Edit [i]   Center [0]
```

After

```text
Current project · [/] Search │ Requirement [PREVIEW]    Priority: Unset
                             │ • Invalid password returns HTTP 401.
                             │ Linked test points
                             │ No test points yet. New points link to this
                             │ requirement.
                             │ Add test point [a]
```

While entering the same title in the Chinese UI

```text
Before   普通  需求 › 关联测试点     ○ Login 密码错…
After    插入  需求 › 关联测试点     标题  gin 密码错误后应保留用户名 🔐 HTTP 401▏
                                    保存 [Enter]
```

| Starting location | Previous input | Current input | Benefit before typing |
|---|---|---|---|
| Selected document row with preview | `l l e a` | `l a` | Two fewer keys |
| Document preview | `l e a` | `a` | Two fewer keys |
| Linked preview | `e a` | `a` | One fewer key |
| Visible map with no points | Click Edit, then Add child | Click Add test point | One fewer click |

The original map edit sequence still works. In Markdown source mode,
`a` retains Vim append and visual selection retains `n`. In the linked
title field, Enter, Ctrl+S and Esc keep nonempty text. Blank input cancels.
A further Esc returns from map editing to preview. This distinction matters
when leaving the field with a partially typed title.

## Verification

Build with `cargo build --locked -p teshi-cli`. Use an isolated copy of
[the offline project](../demo/explore-run-details) with a saved login
requirement and no test points. Start the local binary in the project with
`--requirements-root` set to that store. Select Requirements with `1`,
find the login document with `/`, then focus its preview with `l`.
The measurements start after document selection.

| Terminal | Tree / document columns | Verified in English and Chinese |
|---|---|---|
| 80 × 24 | 32 / 48 | Search, preview, add, visible title suffix and caret, save or cancel |
| 96 × 24 | 42 / 54 | Preview and active input during resize |
| 120 × 32 | 42 / 78 | Same selection and input while expanding |
| 160 × 40 | 48 / 112 | Full title and caret, then return to 80 × 24 |

Both binaries were run with the same fixture and image detection disabled.
The local comparison in `target/teshi-w2-review.html` contains 32 tmux
captures across two builds, two locales, four sizes and two task steps.
The page renders recorded terminal cells in a browser font.

In both locales the trial first cleared the title and pressed Esc. A mouse
click then started a new point. Enter in Chinese and a button click in
English each saved exactly one point with the complete title
`Login 密码错误后应保留用户名 🔐 HTTP 401`. The saved link targeted
`doc-1` with resolution `resolved`. Esc restored the linked preview.
A wheel event moved the canvas, `0` centered it and `2` displayed the
point in the main map. The empty-library trial also verified Ctrl+N and the
save-first message in Chinese.

Ratatui TestBackend covers the four sizes, 64 × 24 single-pane mode,
Unicode title scrolling, mouse targets, focus, collapsed branches and a
disk reload. Separate tests cover draft, missing file, missing document,
blank input, the existing edit path and key routing. The main Test Points
inspector still has limited space at 80 columns. Its scenario handoff is a
separate task.
