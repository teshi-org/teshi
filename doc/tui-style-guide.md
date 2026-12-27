# TUI style guide

The ratatui TUI follows the default chrys palette. `src/theme.rs` in teshi-tui
is the source of truth. GPUI desktop and web shells are outside this guide.

## Ten design rules

1. Quiet chrome, prominent content: BORDER for unfocused panels, PRIMARY for focus.
2. Use semantic roles through theme helpers rather than constructing page colors.
3. Rounded borders; `▌` for user messages and for the finished answer (green), `│` guides for chat activity and unfinished replies. Keep header/status/footer rows one line high.
4. Fill full selected rows with CURSOR_BG/CURSOR_FG when focused and SELECTION_INACTIVE_BG/FG otherwise. Chat conversation rows use the quieter CHAT_CHIP_BG/FG fill. Hover tints the target with HOVER_BG; never add underline for hover.
5. Modes, states, and tags use solid chips with CHIP_FG text.
6. Footer action labels use PRIMARY bold on a full-width FOOTER_BG strip; status text uses FOOTER_DESC. The global footer advertises chords only on **Settings [F10]** and **Exit [Ctrl+Q]**; other pane action strips keep action names without chords. Pane action strips (bottom row inside a panel) reuse the same PRIMARY bold labels on FOOTER_BG for the reserved row only.
7. Inactive tabs use TAB_INACTIVE. Active tabs use TAB_ACTIVE_BG, bold text, and their semantic tab_accent foreground.
8. Use the documented glyph vocabulary below; document additions before use.
9. Preserve geometry; retain one-cell horizontal panel padding and blank lines between groups where the existing layout allows them. Retain hatched empty states. Vertical scrollbars are a solid bar of filled cells: track SCROLL_TRACK_BG, thumb SCROLL_THUMB, thumb SCROLL_THUMB_HOVER under the pointer, thumb SCROLL_THUMB_ACTIVE while dragged. Horizontal scrollbars use a `▄` half-block foreground on one row with the same track/thumb colours, keeping the bar visually thin while preserving the full-row pointer target. Never draw a bar with `─`, `━`, `│`, or `┃`.
10. Clear popups first, then draw rounded PRIMARY borders, PRIMARY bold titles, and action chips. Confirmation dialogs (`Dialog`) and option pickers (`ListDialog`) instead use `ui/dialog.rs`, modeled on iCode's `ConfirmDialog`: a veiled backdrop, a DIALOG_BG card with a BORDER outline (WARNING for destructive decisions), two-cell horizontal padding, width tiers of 43/64/80/100 columns capped at 90% of the screen, and a centered row of solid buttons. Confirmations center their message; pickers list full-width selectable rows that scroll with the selection, with muted notes below; forms (`FormDialog`) align labeled one-row input bars, scroll long text to keep the caret visible, and put live feedback and help below. Buttons rest at their muted fill and use the full semantic color when Enter or the arrow selection activates them; Primary confirms, Warning cancels, Danger destroys, and Neutral edits without closing. Up to three buttons are tall half-block pills; more share one compact row. Cards that are not dialogs resolve their bounds through `ui/overlay.rs` (see [Overlay sizing](#overlay-sizing)).

Paint the whole screen with SCREEN_BG/FG before drawing, the way iCode paints
`MainScreen { background: $background }`: the terminal profile's own colours must
not show through. Fill selections, chips, active tabs, footers, code/quote
blocks, user chat messages, current lines, and overlays on top of that surface.
`Clear` resets cells to the terminal defaults, so a cleared region must use
`ui::clear_to` (OVERLAY_BG inside overlays, DIALOG_BG for dialog cards) unless it
immediately draws its own fill. Preserve visible text, key bindings, tab padding,
dividers, and click regions.

## Token table

| Token | RGB | Role |
|---|---|---|
| PRIMARY | #AF87FF | Brand, focus, headings, links |
| PRIMARY_MUTED | #875FAF | Quiet rails |
| SECONDARY | #5F5FAF | Rules, metadata syntax, blocked runs |
| ACCENT | #FF87D7 | User/input emphasis, tags |
| SUCCESS | #5FFF87 | Passed, added |
| WARNING | #FFAF5F | Running, modified, status messages |
| ERROR | #FF5F5F | Failed, deleted, diagnostics |
| FG | #EEEEEE | Default foreground |
| MUTED | #949494 | Hints, metadata, pending |
| BORDER | #5F5F5F | Unfocused borders, skipped |
| SCREEN_BG | #1C1C1C | Solid screen surface behind every component |
| BLOCK_BG | #303030 | Code and quote surfaces |
| CHAT_USER_BG | #2B242E | User chat message surface |
| CHAT_CHIP_BG | #332C41 | Chat controls and selected conversation |
| SCROLL_THUMB | #585858 | Scrollbar thumb |
| SCROLL_TRACK | #3A3A3A | Scrollbar track |
| CURSOR_BG | #8787D7 | Focused row fill |
| CURSOR_FG | #303030 | Focused row text |
| CHIP_FG | #1C1C1C | Chip text |
| FOOTER_BG | #262626 | Full-width footer strip |
| FOOTER_DESC | #D0D0D0 | Footer descriptions |
| TAB_ACTIVE_BG | #413755 | Active tab fill |
| TAB_INACTIVE | #B2B2B2 | Inactive tabs, And/But |
| SELECTION_INACTIVE_BG | #444444 | Inactive row fill |
| EDITOR_SELECTION_BG | #5F5F87 | Selected editor text |
| CURRENT_LINE_BG | #303030 | Preview cursor line |
| OVERLAY_BG | #3A3A3A | Overlay surface |
| DIALOG_BG | #1C1C1C | Confirmation dialog surface |
| WARNING_MUTED | #D7875F | Resting warning button |
| ERROR_MUTED | #D75F5F | Resting destructive button |
| SYNTAX_STRING | #D7AF87 | Gherkin strings |

## Component helper catalog

| Helper | Contract |
|---|---|
| `panel_block(title, focused)` | Rounded semantic border and PRIMARY bold title |
| `popup_block(title)` | Focused panel chrome; caller draws Clear first |
| `dialog_block(title, warning)` | Confirmation dialog chrome on DIALOG_BG; caller draws Clear first |
| `button_fill(tone, focused)` | Primary/Warning/Danger/Neutral button fill: muted at rest, full color when focused |
| `button_style(tone, focused)` | Button label style: CHIP_FG bold on semantic fills, FG bold on the Neutral gray |
| `input_style(focused)` | Dialog input bar: BLOCK_BG at rest, CHAT_CHIP_BG while it receives typing |
| `backdrop_color(color, foreground)` | Veil a covered cell; default backgrounds stay on the screen surface |
| `clear_to(frame, area, bg)` | Clear a region and repaint it with bg; use it wherever `Clear` alone would expose the terminal background |
| `overlay::OverlaySpec` | One card rule: preferred size, viewport share and absolute cap per axis; resolve with `rect(area, content)` |
| `popup_rows(lines, width)` | Extend active/inactive selected options across metadata and trailing cells |
| `action_line(text)` | Preserve action text while rendering bracketed keys as chips |
| `selected_row(focused)` | Full-row fill style; apply to row widget |
| `chip(label, bg)` | Solid background, CHIP_FG bold text |
| `key_hint(key, desc)` | PRIMARY bold key, FOOTER_DESC description |
| `footer_line(hints)` | Hint line on FOOTER_BG; render paragraph across footer width |
| `muted()` | Metadata foreground |
| `status_style(status)` | Idle muted, running warning, passed success, failed error, skipped border |
| `diff_style(kind)` | Semantic diff foreground for `+`/`-`/`~` gutter markers; changed rows keep Gherkin syntax colours and paint no background |
| `scrollbar_lines(total, extent, start, axis, state)` | Solid vertical cells and thin `▄` horizontal cells, with clamped position and pointer state |
| `highlight_color(color)` | Map existing named MindMap highlights onto theme roles |

Gherkin: Header FG bold; Tag ACCENT; Given PRIMARY; When WARNING; Then SUCCESS;
And/But TAB_INACTIVE; Comment MUTED; String SYNTAX_STRING; Meta/DocString SECONDARY.
Preserve And/But inheritance. MindMap has a project-root and step-body trie;
it has no Feature/Scenario title nodes or visible keyword labels. Root uses FG
bold, background-derived steps use SECONDARY, and scenario-derived steps use
their source keyword's Gherkin palette (including continuation inheritance).
For merged nodes, background wins; otherwise use the first source location.
Explicit highlight rules and relationship categories override these base roles.
Keep existing node text, shape, IDs, navigation, and grouping unchanged.

## Explore execution and evidence

Keep the outcome readable without color. The Scenarios strip states the scope
of `r`. Run Details keeps the HTTP status and primary action visible before
metadata or secondary controls. Drop tab counts before dropping evidence
families. The fullscreen inspector uses the shared footer and only advertises
actions relevant to its current section. Its click targets match the painted
key hints. See the [review and terminal comparisons](tui-failure-review.md).

## Overlay sizing

Every modal card takes its bounds from `ui/overlay.rs`, which encodes iCode's
two constraints per axis: a preferred size, a viewport share it never exceeds
(default 90%), and an absolute cap so a very large terminal does not stretch a
card that was designed for 120 columns. Heights follow the content where the
card has a natural size; a body that can overflow keeps one row for a
`… +N more lines` hint, and lists scroll with their selection. Cards dim the
frame under them (`dialog::dim_backdrop`) before clearing their own rectangle.
Dialogs keep their own 43/64/80/100 tier ladder.

| Constructor | Shape | Used by |
|---|---|---|
| `OverlaySpec::prompt(width, min_h, max_h)` | fixed width, content height, 90% caps | external-change notice, generation scope, session browser |
| `OverlaySpec::form(width, min_h, max_h)` | fixed width, content height, 85% height cap | auth and model cards |
| `OverlaySpec::content(min_w, max_w, min_h, max_h)` | content width and height | pending-change / ACP permission card |
| `OverlaySpec::viewer(w%, min_w, max_w, h%, min_h, max_h)` | percentage axes with absolute caps | failure detail, change summary, agent configuration |
| `Axis::cells / percent / content` | one axis for one-off cards | settings, project dialogs, prompt history |

Current cards: failure detail 75%/≤120 × 70%/≤45; change summary 65%/≤110 ×
55%/≤40; settings 80×22 within 92%/85%; agent configuration 95%/≤100 ×
85%/≤50; auth 60×(8–20); model 60×(8–22); session 88×(10–40); prompt history
70%/≤100 × 55%/≤24; pending change 60–100 × 8–22.

Not migrated on purpose: the full-screen screenshot viewer and draft editor,
and anchored popups (scenario dropdown, ACP settings picker, slash suggestions)
stay next to their anchor instead of centering.

## Glyph vocabulary

| Purpose | Glyphs |
|---|---|
| Explore status | `○` idle, `◦` queued, `●` running, `✓` passed, `✗` failed, `◆` blocked, `!` not started, `–` skipped, `■` cancelled |
| Spinner | `◐◓◑◒` |
| Rail | User `▌` accent, finished answer `▌` green, activity `│` quiet |
| Composer | Prompt `›`, submit `↵`, stop `■`, continue `▶`, jump to bottom `↓` |
| Scrollbar | Vertical solid cells; horizontal `▄` |
| Bullets | `• ▪ ‣ ⭑ ◦` |
| Current menu item | `◦` |
| Checkboxes | `[*] [ ]` |
| Dialog button edges | Top `▄`, bottom `▀`, in the button fill color; hover lifts the glyph color |
| Image | Attachment, inline image, or missing image `▣` |

Existing literal text and punctuation remain unchanged during migration.

## Do and don't

Do use `theme::panel_block(" Features ", focused)` and apply
`theme::selected_row(focused)` across the full row. Do use
`theme::chip("[INSERT]", theme::ACCENT)` and `theme::key_hint("s", "save")`.
Do not construct raw colors in pages, use foreground-only selection, or paint
whole panels.

## Per-phase migration checklist

- Phase 0: guide, Cursor rule, shared tokens/helpers, helper tests, baseline caps.
- Phase 1: tabs, footers, popups, tab click/render test; lower ui cap.
- Phase 2: Explore panels, status/diffs, scrollbars, editor, shared Gherkin mapping; highlight cap zero; lower ui cap.
- Phase 3: MindMap panels, category mapping, preview; mindmap cap zero; lower ui cap.
- Phase 4: Requirements/Test Points panels, footer and chips; all page caps zero.
- Close-out: unchanged text and runner tests, tab samples, the Feature catalog, and unit/integration gates; archive after merge.

For every phase run formatting, workspace clippy and workspace tests excluding
the wasm-only teshi-web crate. Install with the dev-profile local install script
and inspect the affected surfaces visually. Record failed gates and visual
acceptance separately; text tests alone do not prove visual acceptance.

## Reviewed tab samples

These compact text samples show the preserved structure of real PTY captures.
The screen surface owns the background; footer strips span the full width.
When a local version label would collide with the tab row, clip the right-aligned
meta area to the remaining width after the tabs without shrinking or moving any
tab's click region.

```text
Explore [4]
╭Features────╮╭Scenarios (1)──────────────╮╭Steps────────────────────────╮
│ sample     ││● Show the shared palette││Given a feature is selected  │
╰────────────╯╰─────────────────────────╯╰─────────────────────────────╯
sample  Show the shared palette                                0/1 通过
```

```text
MindMap [5]
╭MindMap────────────────────╮╭Scenario: Show the shared palette╮
│▼ project                  ││Given a feature is selected      │
│  ▸ a feature is selected   │╰─────────────────────────────────╯
│                           │╭ AI Chat ──────────────╮
╰───────────────────────────╯╰─────────────────────────────────╯
 Navigate [↑↓]   Toggle [Space]   Expand [→]   Collapse [←]
```

```text
AI [3]
╭ Chats ──────────╮╭ AI Chat ────────────────────────── Manual ─╮
│○ Agent 1        ││ ▌ You                                     │
│                 ││ ▌ Inspect requirement navigation           │
│                 ││                                            │
│                 ││ │ Teshi                                    │
│                 ││ │ The navigation checks are complete.      │
│                 ││                                            │
│                 ││ Agent Native ▾  Model ▾  0m18s · ctx 12%   │
│                 ││╭──────────────────────────────────────────╮│
│ New [a] Close[x]│││› Type a message…  # ACP / Command  Ctrl+J newline  Send ↵ ││
│                 ││╰──────────────────────────────────────────╯│
╰─────────────────╯╰────────────────────────────────────────────╯
                                      Settings [F10]              Exit [Ctrl+Q]
```

`:` from any Normal/Browse mode replaces the active tab's footer bar with the
command-line prompt until Enter runs it or Esc closes it. The prompt keeps the
**Exit [Ctrl+Q]** control on the right and needs no control chord, so `:q` stays
usable where a host terminal also binds `Ctrl+Q`. The prompt itself is not
advertised in the footer beyond the `:` you type.

```text
Command line prompt
━━━━━━━━━━━━━━━━━━━
:wq▏                                                     Exit [Ctrl+Q]
```

```text
Requirements [1]
╭Requirements · All──────╮╭Shared visual language──╮╭Linked test points╮
│Shared visual language ││# Shared visual language││                  │
│ Filter  New  Actions  ││ Edit  Point  New       ││                  │
╰───────────────────────╯╰───────────────────────╯╰──────────────────╯
                                      Settings [F10]              Exit [Ctrl+Q]
```

```text
Test Points [2]
╭Test Points────────╮╭Details───────────────────╮╭Requirement excerpts╮
│Visual style       ││Focus is visible          ││                    │
│ Approve Reject Filter││Verify panel focus     ││                    │
╰───────────────────╯╰─────────────────────────╯╰────────────────────╯
                                      Settings [F10]              Exit [Ctrl+Q]
```

```text
Explore scenarios pane strip
━━━━━━━━━━━━━━━━━━━━━━━━━━━━
╭Scenarios (3)──────────────╮
│ Login succeeds            │
│ Run  Detail  Edit         │
╰───────────────────────────╯
```
