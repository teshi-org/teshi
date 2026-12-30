# TUI keybindings

Bindings are resolved from the active modal, pane, and input mode. Uppercase
letters mean Shift+letter; navigation `H`/`J`/`K`/`L` without an independent
binding in the current context falls back to its lowercase command, so Caps
Lock or a stray Shift never turns navigation into a silent no-op. `dd`, `gg`,
and `Ctrl+W h` are sequential keys.

## Modes and common navigation

Normal/Browse mode owns commands. Insert/Input mode owns printable characters,
including `hjkl`, `q`, `s`, and digits. `Esc` returns to Normal or closes the
current modal layer. With no active selection, `Ctrl+C` matches that Escape
binding; with a selection it still copies. Requirements calls its Normal mode
**Browse**.

| Key | Action |
|-----|--------|
| `1` / `2` / `3` / `4` / `5` | Requirements / Test Points / AI / Explore / MindMap, in Normal mode |
| `Ctrl+W`, then `h/j/k/l` or Left/Down/Up/Right | Focus the adjacent visible pane; stop at edges. The AI composer keeps `Ctrl+W` for deleting the previous word |
| `Esc` after `Ctrl+W` | Cancel the prefix |
| `j/k` or Down/Up | Navigate lists and trees |
| `hjkl` or arrows | Move the cursor in a Normal-mode text editor |
| `gg` / `G` | First / last item or document position, except the Requirements tree reserves `g` for grouping |
| `Home/End` | First/last list item; line boundaries inside text editors |
| `Ctrl+B/Ctrl+F` or PageUp/PageDown | Page up/down in Normal mode and choice lists |
| `s` / `Ctrl+S` | Save the active editable buffer in Normal mode |
| `m` | Open model settings in Normal mode |
| `F2` or `Alt+P` or `:palette` | Open the global fuzzy Command Palette to jump to tabs, run actions, or cycle themes |
| `Alt+L` | Toggle the top-bar workspace directory lock (`🔒`/`🔓`) |
| `F10` or `Ctrl+Shift+P` or `/preferences` | Open Teshi app Settings (including Color Theme & `NO_COLOR`); the footer **Settings [F10]** control is the clickable equivalent |
| `Alt+W` | Open workspace details with the current directory highlighted, or show the workspace list if it has no workspace. Works from any tab or while typing. Active modals keep ownership of input |
| `Ctrl+G` | Toggle the requirement tree in Requirements, toggle the Chats sidebar in AI, or open/close the requirement-link picker modal in Test Points, Explore, and MindMap. The Gherkin source editor keeps `Ctrl+G` as Set Given |
| `Ctrl+Q` or `:q` | Exit the TUI and detach from the persistent background agent daemon (running ACP/AI sessions stay alive; reopen `teshi` anytime to resume, or run `teshi daemon stop` to stop the daemon); the footer **Exit [Ctrl+Q]** control is the clickable equivalent. `:q` is the host-safe route when a parent terminal also binds `Ctrl+Q`. `q` never exits. `Ctrl+C` copies an active selection; with nothing selected it matches `Esc` (cancel, close, or blur) so tablets without a reliable Escape key can still dismiss overlays and leave insert modes. Immediate exit remains `Ctrl+Q` / `:q` only |

Pane chords do not steal text input or Requirements visual selections. Existing
Tab/Shift+Tab and non-text column-navigation keys remain available. In
Requirements, `Ctrl+W j/k` moves between the editor and the linked test points
below it; layouts with no vertical neighbor ignore `Ctrl+W j/k` and
`Ctrl+W Up/Down`.

All five tab labels and the top-right Workspaces chip are clickable; in AI Chat,
the right side of the composer toolbar (below the input) shows the active
directory and opens the directory picker (`/dir` / `:dir`). Narrow terminals use
compact (`Req [1]`..`Map [5]`) and mobile (`Req`, `Pts`, `AI`, `Exp`, `Map`)
labels with progressive Workspaces compaction (`Workspace: <name>` → `⊞ <name>` →
`Workspaces` → `WS` → `⊞`) so all five tabs and Workspaces stay clickable even on
phone screens. Wheels target the pane beneath the pointer; Shift+wheel scrolls
horizontally where supported.

### Automatic input method switching on Linux

In a local graphical terminal with Fcitx5 and `fcitx5-remote`, Teshi uses
the inactive keyboard layout for Normal, Browse, Visual, and `:` commands.
Text editors, AI input, searches, and text forms share one input preference
for the session. For example, switch to Pinyin while typing, press `Esc` to
navigate with `hjkl`, then press `i` to resume Pinyin. Switching to English
while typing updates the preference the next time you leave text entry.

| Launch command | First text entry |
|---|---|
| `teshi .` or `TESHI_IME=auto teshi .` | Use the state Fcitx5 had at launch |
| `TESHI_IME=active teshi .` | Activate the configured input method, even when starting in English |
| `TESHI_IME=off teshi .` | Leave all switching to the user |

Teshi skips switching over ordinary SSH and when Fcitx5 is unavailable. On terminals
that report focus, switching pauses while the window is unfocused. Exiting
while focused restores the launch state. If the input method consumes
`Esc` to cancel an unfinished composition, press `Esc` again to leave Insert.

#### SSH with a Linux Fcitx5 client

The computer running the SSH client owns the input method. Install
`scripts/teshi-ssh` on that computer and the matching Teshi CLI on the server.
The client needs Python 3, OpenSSH, and a working `fcitx5-remote --check`.
For a checkout in `~/Projects/teshi` on a trusted server named `myhost`,
run these commands in the **local** terminal.

```sh
mkdir -p ~/.local/bin
scp myhost:Projects/teshi/scripts/teshi-ssh ~/.local/bin/
chmod +x ~/.local/bin/teshi-ssh
TESHI_IME=active ~/.local/bin/teshi-ssh myhost Projects/teshi
```

Omit the project to open a login shell and run `teshi` there. Omit
`TESHI_IME=active` to start with the client's current input state. The helper
consumes session-specific mode and focus markers from SSH output and calls
Fcitx5 locally. It needs no port forwarding or server desktop access. Mode
switches take a network round trip after a keypress. Start a new connection
with the helper, since an existing SSH session has no local listener.

Run Teshi directly in that session. A multiplexer on the server can filter
the markers. Local tmux is supported with automatic graphics probing skipped
to avoid losing input on a terminal query timeout.

### Global footer

Every tab shares one application action bar with **Settings [F10]** and **Help [?]**.
**Exit [Ctrl+Q]** stays pinned at the bottom-right (`:q` remains the host-safe
route). Sessions, Agents, Models, and Save stay reachable through their existing
slash commands, Normal-mode keys, and pane strips rather than the footer.
Tab-specific workflow controls live in pane action strips (Explore Scenarios
bottom row; Requirements / Test Points tree bottom rows; AI title-bar **Chats**
chip). On narrow phone screens the footer steps down to compact labels (`Settings`,
`Help`, `Exit`, or icons on tiny widths) rather than hiding controls.

### Command line

`:` in any Normal/Browse mode opens a single-line prompt in the footer strip.
Insert, Input, and form modes keep `:` as a literal character.

| Key | Action |
|-----|--------|
| `:` | Open the prompt in Normal/Browse mode |
| `Enter` | Run the command and close the prompt |
| `Esc` | Close the prompt without running it |
| `Backspace` | Delete the character before the cursor; on an empty prompt it closes the prompt |

| Command | Action |
|---------|--------|
| `Up` / `Down` | Recall previous/next executed `:` command from history |
| `:palette`, `:p` | Open the global fuzzy Command Palette |
| `:theme` | Cycle TUI color theme (`Auto` → `Dark` → `Light` → `High Contrast` → `ANSI` → `No Color`) |
| `:q`, `:quit` | Quit through the same unsaved-changes guard as `Ctrl+Q` |
| `:w`, `:write` | Save the active editable buffer, like `Ctrl+S` |
| `:wq`, `:x` | Save, then quit; a failed save keeps Teshi open |
| anything else | Report the unknown command in the footer and stay open |

The prompt is the reliable exit inside a host terminal that swallows `Ctrl+Q`,
because it needs no control chord. `Ctrl+Q` and the footer exit control still
work while the prompt is open, and a left click closes it.

## Explore

### Browse

| Key | Action |
|-----|--------|
| `/` | Search Feature names, Scenario names, Step texts, and relative paths in the Features column; the title shows `/query` with a block caret (Left/Right/Home/End move it, Delete removes forward); Enter keeps the filter, Esc clears it |
| `f` | Cycle Explore status filter (`All` → `Failed` → `Unrun`); Esc clears it |
| `C` | Copy a complete Markdown run/failure report for the selected scenario |
| Enter | Toggle the selected Feature directory |
| `j/k`, Down/Up | Select next/previous row |
| `h/Left` | In the Features column: collapse an open directory, otherwise select the parent directory. In Run Details: return to Steps. Elsewhere: move focus to the previous visible column |
| `l/Right` | In the Features column: expand a closed directory, step into the first child of an open one, or open a Feature's scenarios. Elsewhere: move focus to the next visible column (Scenarios, Steps, then Run Details); at Run Details the stop is final. Use `e` to edit |
| Shift+Tab | Previous column; in Run Details, previous inner tab |
| Tab | Next column; in Run Details, next inner tab |
| Home/End, `gg/G` | First/last row (or first/last Run Details item) |
| PageUp/PageDown, Ctrl+B/Ctrl+F | Navigate approximately ten rows; in Run Details, scroll the content without moving the selected step |
| `[` / `]` | Run Details: previous (older) / next (newer) run for the selected scenario |
| `H` | Run Details: open/close the run-history selector |
| Enter | Inspect an HTTP exchange, log or metric in fullscreen, view a screenshot or open a file |
| Space | Expand or collapse the selected evidence card or section, or toggle all previews for the selected HTTP exchange |
| Alt+1…7 | Toggle a numbered HTTP section independently |
| `Y` | Copy a redacted HTTP request as a POSIX shell cURL example |
| `o` | Open the selected Run Details artifact or HTTP URL in the system opener |
| `y` | Copy the selected Run Details path or HTTP URL |
| `i` | Retired; it no longer opens a screenshot viewer |
| `r` | Run matching scenarios in the selected file or directory (including collapsed descendants), or the selected scenario in other panes |
| `R` | Rerun only failed scenarios in the same scope |
| `x` | Stop the active run and keep completed results |
| `d` | Collapse or expand the Run Details pane (persisted per project) |
| `p` | Toggle plaintext for redacted HTTP inspector fields |
| `a` | Attach the selected scenario and its run context to the AI composer. An empty composer gets an editable question. Existing text stays intact. Nothing is submitted |
| `e` | Open the selected file editor |
| Ctrl+G | Open or close the requirement-link picker modal |
| Esc | Clear the current interaction state |

In Explore, the **Run** button names the keyboard execution scope and hides
while the runner is busy. **Detail** focuses the evidence pane. **Edit** opens
the source. Failed, blocked and unstarted cases also offer **AI draft**.
Review the attachment before sending. Click its × to detach it.

At 102 columns and above, Scenarios sit above Steps and Run Details next
to the file tree. At 70–101 columns, focusing Files shows the tree and
a Gherkin preview. Move right or click Cases to give that width to evidence.
The strip above the panes keeps the file name and all four destinations
available. Below 70 columns or 12 content rows, only the focused pane is
visible. Resizing preserves manual collapse preferences. In edit mode (`e`), the editor and Run Details split 50%/50% when
expanded, and the header chip collapses/expands Run Details to give the editor
full width.

### Run Details

On first visiting a failed scenario, Teshi selects the first matching failed
step. Returning restores the remembered step. The header identifies the step
or a scenario-only result. Recorded runs have a selector that drops the
timestamp for the latest run when space is tight. Click it or press `H` to open the run list;
`[`/`]` switch runs without opening it. In the open list, `j/k` (or Up/Down)
moves, `Enter` opens the highlighted run, `L` jumps to the newest, and `Esc`
closes it. Inner tabs appear only for content families that exist:
**Screenshots**, **API**, **Metrics**, **Logs**, **Files** and one tab per
independent runner evidence kind. On a failed step the pane prefers a kind with
a failed check unless you have selected a tab manually. **All** interleaves
operations in arrival order. A single external family needs no tab strip.

External evidence cards show the command and its linked checks together.
Failed comparisons expand above folded output. Select a header with `j/k`
and press `Space`, or click the header to toggle it. Output previews show up
to 12 lines. Press `Enter` for the fullscreen inspector and `Tab` to switch
sections. Press `y` to copy the selected command, section content or row title. Select a file-backed text
section to load up to 8 MiB locally. Press `o` on an image section to view it.
`j/k` selects a row inside the active family. Changing the Steps selection
updates the pane immediately without moving focus.

Every family comes from the same run. The default is the newest run that
recorded the scenario, including a run still in progress; an older run can be
selected for comparison. The selector list marks the run currently shown with
`●`; the first row is always the newest, so it does not repeat `LATEST`.
Screenshots no longer fall back to an older run that happened to capture the
step, and a newest run with no captures leaves the Screenshots tab empty. A run
with only case-level results explains that no step-level screenshots, API or
logs were recorded. Runs written before the current evidence schema are not
listed.

HTTP cards initially show counts and compact JSON sizes. Press `Space` for
previews of up to five lines per section, or `Alt+1` through `Alt+7` for a
single numbered section. `Enter` opens all recorded sections in a fullscreen
inspector. When an assertion failed, it opens on the first failed comparison.
Click a footer hint or use `Tab` and `Shift+Tab` to switch sections, `j/k` or the wheel to
scroll, and the arrow keys to pan. Search the current section with `/`, type a
query and press `Enter`. Press `n` for the next matching line, `y` to copy the
section or `Esc` to return. In search, `Esc` first leaves the query. In Run Details, `Esc` returns to Scenarios and `h` to Steps. `Y` on the HTTP card copies a POSIX shell example
only for an absolute HTTP(S) URL explicitly marked redacted. It preserves
masked values and may omit the original URL path or query.

For a live exchange, `p` asks the local API sidecar for a temporary plaintext
view of just that request. It closes after 30 seconds, when selection changes,
or on `p` or `Esc`. Clipboard actions are disabled during the reveal. Historical
runs use only the recorded events.

Screenshots draw
inline when the terminal has a graphics protocol and otherwise keep the same
rows with `preview unavailable` plus the project-relative path. Recordings and
unknown artifact kinds keep their path and `Enter` hands them to the system
opener. Evidence paths must resolve under
`.teshi/runs/<run>/` or the legacy screenshot store. Anything outside is shown
but cannot be opened.

### Mouse

- Click a **Run Details** inner tab to switch family; the click also focuses the
  pane and pins that tab for the selected step.
- Click the **run selector** to open the history list; click a row to show that
  run, or click anywhere else to close the list.
- Click a screenshot in Run Details to open the fit/zoom viewer; click an HTTP
  exchange, log line, recording, or unknown artifact
  block to select it and focus Run Details. The selected block stays highlighted.
- Click empty pane chrome to focus Run Details without changing the selected row.
- The wheel scrolls Run Details content under the pointer without moving the
  Steps selection or taking keyboard focus.
- The pane action strip (`Enter fullscreen`, `Space expand`, `o open`,
  `y copy path`, `p plaintext`) is clickable.
- Clicking a Scenario or Step still updates Run Details immediately; Run Details
  does not need keyboard focus for the content to follow.

### Feature editor: Normal

| Key | Action |
|-----|--------|
| `hjkl`, arrows | Move the selected line or keyword/body focus |
| F4 | Toggle free-form Gherkin source editing. Arrows move through every line, Enter inserts a newline, Tab inserts four spaces and Ctrl+S saves |
| Home/End | First/last navigable position |
| `gg/G` | First/last navigable position |
| PageUp/PageDown, Ctrl+B/Ctrl+F | Page through navigable lines |
| `i` / Enter | Edit the selected step or title; a keyword focus opens its picker |
| Space | Fold/unfold the current scenario |
| Ctrl+Space | Fold/unfold all scenarios |
| `o/O` | Insert a step below/above |
| `dd` | Delete the current step or scenario |
| `yy` / `p` | Copy/paste a step |
| Ctrl+Up/Down, Ctrl+K/J | Move the step block up/down |
| Shift+Up/Down, `K/J` | Previous/next sibling step |
| Ctrl+N | New scenario |
| Ctrl+G / Ctrl+T / Ctrl+A | Set Given / Then / And |
| F5 | Run in the background |
| `u` / Ctrl+R | Undo/redo |
| Ctrl+/ / Ctrl+Y | Compatibility undo/redo |
| `s` / Ctrl+S | Save |
| Esc | Leave the current editor state |

`Ctrl+W` is a pane prefix outside the AI composer; inside the composer it
deletes the previous word. The old When shortcut is removed. Use
the keyword picker to select When. The default editor branch retains the legacy
Ctrl+backslash control-character binding for the MindMap AI panel.

### Feature editor: Insert

Printable characters insert text. Arrows and Home/End move the cursor.
Enter commits the line; Tab splits or inserts a step line. Backspace/Delete
remove characters or merge lines at a boundary. Ctrl+S saves; Esc leaves input.
Ctrl+/ undoes and Ctrl+Y redoes. Undo also accepts legacy terminal encodings
Ctrl+7, Ctrl+underscore, and Ctrl+Shift+minus.

## MindMap

| Key | Action |
|-----|--------|
| `j/k`, Down/Up | Next/previous node |
| `h/l`, Left/Right | Collapse/expand |
| Space | Toggle expansion |
| `J/K`, Shift+Down/Up | Next/previous sibling |
| `gg/G`, Home/End | First/last node |
| PageUp/PageDown, Ctrl+B/Ctrl+F | Page through nodes |
| `[` / `]` | Previous/next associated location |
| `e` | Open the previewed scenario and step directly in Explore |
| `a` | Attach the selected step and scenario preview to the AI composer as an editable draft (never auto-sent) |
| `/` | Live-filter MindMap nodes by name; `Enter` keeps the filter, `Esc` clears it |
| `p` | Show/hide the right AI chat panel (keeps Scenario Preview visible at full height on desktop widths) |
| Ctrl+G | Open or close the requirement-link picker modal |
| Enter | Focus the right AI chat panel (expands on demand at 70–101 columns) |
| `o` | Open the scenario-location switcher when a step appears in multiple scenarios |

Opening MindMap automatically expands the root and selects the first step so
the step tree and scenario preview are visible immediately. On an empty tree
with no active chat, MindMap stays full width with clear guidance. At 70–101
columns, browsing the tree gives full height to Scenario Preview and defers
the embedded AI composer until focused (`Enter` or clicking **AI Chat**). At
102 columns and above, Tree, Scenario Preview, and embedded AI Chat display
together. See [the MindMap review](tui-mindmap-workflow.md).

The viewer also opens from Explore, which is the main entry point: the
Scenarios and Steps panes mark captures with `●N`, and Run Details `Enter`
opens the capture of the selected step. In Explore the viewer covers the
Scenarios and Steps panes, leaving the Features column as context; narrow
terminals fall back to the whole tab. Closing the viewer moves the Steps
selection to the capture that was last shown. `i` is retired everywhere and no
longer opens the viewer.

The viewer shows the captures of the run selected in Explore; the Scenarios
and Steps markers follow each scenario's newest run. `j/k` switch between
steps. `+`/`=` and
`-` zoom, `1` selects 100 percent, and `0`/`f` resets to fit. In a zoomed view,
arrow keys pan through original pixels; `h/l` also pan horizontally. In fit
view, Up/Down retain step navigation. `o` opens the original in the system
viewer, and Esc closes it, including while an image is loading.
Loading and encoding run in the background; the title distinguishes loading
from incremental pixel output. See [screenshot viewing](tui-image-viewer.md)
for limits and validation.
Terminals without an image protocol (kitty, sixel or iTerm2) show the capture
path instead of the picture; `o` still works there. `w` (or the `Web [w]`
control on the viewer's top border) instead opens the hosted Web UI in the host
browser on its Run page, with the shown capture's run and step already
selected. The run id and file name travel in the launch fragment next to the
token and are removed from the address bar on load. A file name outside
`[A-Za-z0-9._-]` opens its run without selecting a step, and a standalone chat
or requirement image opens the default page. The first activation checks the
project daemon and starts one on loopback when none is listening; a later
activation reuses that process. Each activation mints a fresh hosted session
and opens the resulting Pages URL. The full URL is also copied to the clipboard
and shown in the status bar, so a browser that cannot be started still leaves a
usable address. Each activation supersedes the previous hosted session.

Windows Terminal 1.22+ supports Sixel. On Windows, Teshi queries device
attributes through the console before starting its input reader. Sixel does
not require a font-size reply; Windows Terminal uses a 10 by 20 virtual pixel
grid per cell. The attribute alone does not establish graphics support, because
an older ConPTY answers that query itself: pixels are drawn only in a Windows
Terminal session (`WT_SESSION` set and no `TERM_PROGRAM`). `NO_COLOR`,
`TERM=dumb`, `TESHI_NO_IMAGE`, the BDD harness, and a multiplexer (`TMUX`,
`STY`, `ZELLIJ`) disable automatic graphics detection, and the viewer displays
the reason. For troubleshooting on a terminal with known support, set
`TESHI_IMAGE_PROTOCOL=sixel` (or `kitty` or `iterm2`) before launching; `none`
disables images explicitly. Forcing a protocol does not bypass a multiplexer or
console backend that filters images.

Tree nodes whose scenario has captures end with `●N`, where N is the number of
step images in the newest run. The Explore Scenarios and Steps panes use the
same marker, counted per step there. Markers are refreshed when the tab is
opened, when a Feature is loaded, when a run ends, and whenever the viewer
opens. Selecting a scenario without captures lists the other scenarios in the
project that have them.

The tree is display-only. Its AI panel uses the chat Normal/Input rules below.
Esc from the panel's Normal mode returns focus to the tree; Esc from its input
first leaves Input. In panel Normal mode, `o` also opens the location dropdown.

## AI chat (AI tab and MindMap AI panel)

### Normal

| Key | Action |
|-----|--------|
| `j/k`, Down/Up | Scroll vertically |
| `h/l`, Left/Right | Scroll horizontally; on the AI tab `h`/Left focus the Chats sidebar when it is on screen |
| Alt+arrows | Scroll in the corresponding direction |
| Ctrl+U / Ctrl+D | Scroll half a viewport up / down (chat Normal mode); the AI composer uses Ctrl+U to delete to the line start |
| `gg/G`, Home/End | History top/bottom |
| PageUp/PageDown, Ctrl+B/Ctrl+F | Scroll history |
| Ctrl+G | Show or hide the AI tab Chats sidebar, also while typing (same left-pane chord as the other tabs) |
| `/` | In-conversation search across chat history (`Enter` jumps, `n`/`N` step matches, `Esc` clears) |
| `{` / `}` or `Alt+[` / `Alt+]` | Jump to previous/next user turn in the conversation |
| `n` / Alt+N | When chat search is active, step to the next search match; otherwise visit new completions in order of recency, then cycle through unread completions (✓), approvals, unsent drafts, and running conversations. Drafts follow the full sidebar order, including collapsed groups and cards beyond the visible cap. `Alt+N` works from any tab or while typing. |
| Alt+W | Open workspace details at the current directory, just like clicking the top-bar Workspace label |
| `i` / Enter | Focus input |
| `Tab` / `Shift+Tab` | Cycle focus across chat transcript, composer input, and the Send/Queue/Stop button (`Enter` or `Space` activates the focused button; popups still use `Tab` to accept completions) |
| Ctrl+Shift+C | Copy the chat selection |
| Esc (AI tab, request running, sidebar focused or hidden) | Withdraw the newest queued follow-up, or ask before interrupting the turn |
| Esc (AI tab, transcript focused, sidebar visible) | Focus the left Chats sidebar |
| Esc (AI tab, agent idle, sidebar focused or hidden) | Open the quit confirmation |

Only on the AI tab: `[`/`]` select the previous/next Agent conversation,
`a` creates one, and `x` asks to close the current one (the Close button asks
the same way; the closed conversation stays in the session list). `j/k` no
longer switch Agents.
**Ctrl+W h** (or plain `h`/Left while the chat is in Normal mode) moves focus from
the chat to the Chats sidebar and **Ctrl+W l** moves back (the chord stops at
the edges like other pane rows). A focused sidebar shows a highlighted border
and behaves as a hierarchical workspace tree (each workspace shows 3 chats by
default, switchable to 5, with a `+N more` toggle for the rest): `j/k` (Up/Down) move only among
same-level siblings — sessions (including expanded Settled), workspace headers (across
Working/Settled shelves), or the Working/Settled shelf headers — and wrap at the
ends; `Space` expands or collapses the focused shelf or workspace; on a group's
`+N more` row it reveals 3 more conversations, and the `Collapse` row resets
that group to 3 visible conversations in one step (fewer only when it holds
fewer); `h`/Left climbs to the parent level without collapsing (`Active` group
headers climb symmetrically to the first shelf header); `l`/Right enters the first
child of an expanded shelf or workspace, glides to the next visible lower-level
entry when the current shelf or workspace is collapsed (without auto-expanding it),
or returns focus to the chat from a leaf card. Expanding or collapsing a workspace
keeps focus on its header. `Enter` toggles
headers/`+N more` or opens the composer from a card; `i` jumps straight to the
composer and `Esc` asks to quit Teshi.
Clicking a conversation, workspace header, or shelf header focuses the sidebar
and aligns navigation to that row's level. Headers and overflow rows keep the active conversation visible.

### Input

| Key | Action |
|-----|--------|
| Printable characters | Insert text |
| Enter | Send (or queue if a turn is already running); empty input returns to Normal |
| Alt+Enter / Ctrl+Enter / Ctrl+Shift+Enter | Send immediately: interrupt any active turn (keeping the ACP session alive and partial output preserved) and send the current draft ahead of queued messages; when the input is empty and messages are queued, immediately interrupt and send the front queued message |
| Ctrl+J / Shift+Enter | Insert a newline |
| Left/Right, Up/Down | Move input cursor; Up/Down move by wrapped display row, then recall earlier/later prompts on the first/last row (Down past the newest restores the draft) |
| Home/End | Move to the start/end of the current input line |
| Backspace/Delete | Delete text; an `[Image #N]` placeholder is deleted as a whole |
| Ctrl+A | Select the whole draft |
| Shift+arrows, Shift+Home/End | Extend the draft selection |
| Ctrl+Z / Ctrl+Y or Ctrl+Shift+Z | Undo / redo the draft |
| Ctrl+X | Cut the draft selection |
| Ctrl+Left/Right | Move the caret by word |
| Ctrl+Backspace / Ctrl+W | Delete the previous word |
| Ctrl+Delete | Delete the next word |
| Ctrl+U | Delete to the line start |
| Ctrl+Insert / Shift+Insert / Ctrl+Shift+V | Fallback copy / paste where a terminal intercepts Ctrl+C or Ctrl+V |
| Up/Down | Move by wrapped display row; history recall starts at the first/last row |
| Ctrl+V / Alt+V | Paste clipboard text; with no text on the clipboard, attach its image or image files. In Windows Terminal, Ctrl+V reaches Teshi as the terminal's empty paste for an image-only clipboard; Alt+V reads the clipboard directly in any terminal |
| Alt+arrows | Scroll history |
| PageUp/PageDown, Ctrl+K | Scroll history vertically |
| Ctrl+Home/End | History top/bottom |
| Ctrl+Shift+C | Copy chat selection |
| Esc | Return to Normal |
| Ctrl+R | Search persisted prompt history for this project; Enter inserts, Esc restores the draft |
| Ctrl+O | Open a fullscreen draft editor; Ctrl+S / Ctrl+Enter apply, Esc discards |
| Right-click | Copy the composer selection when text is selected; otherwise paste clipboard text or image into the composer |

In the AI tab, Esc from Input returns to Normal. From the transcript, Esc
moves focus to the left Chats sidebar when visible. While a turn is running,
Esc in the sidebar (or in the transcript when the sidebar is hidden) withdraws
the newest queued follow-up into the composer or opens the "Interrupt the
current run?" confirmation. Enter or `y` interrupts and keeps the ACP process
and session. Press `n` or Esc to keep the turn running. Once the turn ends,
Esc in the sidebar (or in the transcript when the sidebar is hidden) opens the
quit confirmation with Cancel (`[No]`) selected by
default: `y` or Left/h + Enter exits, while Enter (on Cancel), `n`, or Esc
stays. Ctrl+Q exits from any mode, and `:` then `q` reaches
the same exit without a control chord; Ctrl+C copies the draft selection first,
then the chat selection, and follows the Esc binding when neither is selected.
Ctrl+K stays chat-history scrolling;
delete-to-line-end is intentionally not bound.
Terminal support is needed to distinguish
Shift+Enter from Enter; Ctrl+J also works in terminals without that support.
Full-width `／` `＃` `！` become `/` `#` `!` at the start of an empty draft,
except `#` (or `＃`) on an otherwise empty draft, which opens the Installed ACP
agents panel — the same picker as `/acp`; `#` anywhere else stays literal text.
`＠` becomes `@` at mention boundaries. An empty composer shows a muted
placeholder (`Type a message (Ctrl+O open editor)`), `# ACP` / `/ Command`
trigger chips, and a `Ctrl+J newline` hint on the same row as `Send ↵`; focus
is still marked by the PRIMARY border and block caret. Typing replaces that
discovery row with the draft. Sent prompts are stored per project under the
app data directory and drive both Up/Down recall and Ctrl+R search.
Requirements search and other single-line fields reuse the same Composer edit
model for select-all, undo, and word delete.

A pasted screenshot or a pasted or dropped image file appears in the input as
an `[Image #N]` placeholder; typing `@path` to a PNG, JPEG, GIF, WebP, or BMP
file also attaches it. Pasted screenshots are saved in the user cache, not the
project. Backspace removes a placeholder as a whole. The agent receives the images as image blocks and the message text
without their placeholders or paths. Images are sent only to ACP agents that
accept them; otherwise the send is blocked and the draft stays. Sent images
appear in the transcript under the message, as wide as the message and up to 16
rows tall. Assistant replies render the same pixel rows for local `@path`
mentions and for Markdown `![alt](path)` that resolve to an existing file;
fenced code is left as text. ACP image chunks are saved under the app data
directory and inserted as Markdown so a copied transcript still opens the file.
Click an image, its `▣` row, or a draft's `[Image #N]` placeholder to
open it in the full-screen viewer (see `doc/tui-image-viewer.md`).

Drag over chat text to select it; Ctrl+Shift+C or right-click copies the displayed
plain text without role rails or soft-wrap line breaks. Scrolling/resizing keep
valid selections; changed streamed text or a different session clears them.

## Requirements

### Tree and linked test points

| Key | Action |
|-----|--------|
| `j/k`, Down/Up | Next/previous row, including folder and query rows |
| `h`, Left | Collapse the selected row; press again to walk up to its parent |
| `l`, Right | Expand the selected row; press again to step into its first child; on a document, focus the editor |
| `h/l`, Left/Right in the linked preview | Previous/next pane |
| `a` in the document preview or linked preview | Add a test point linked to the saved requirement and focus its title |
| `e` in the linked preview | Edit the linked map |
| `h/j/k/l`, Space in map edit mode | Navigate nodes, fold or expand a branch |
| `a` / `n`, `i`, `d`, `z`, `0` in map edit mode | Add child / sibling, rename, delete, zoom, center |
| Enter / Ctrl+S while typing a linked title | Save a nonempty title. Esc discards the change |
| Esc in map edit mode | Return to the linked preview |
| Tab/BackTab, or Ctrl+W then `h/l` or Left/Right | Previous/next pane |
| Home/End | First/last item |
| PageUp/PageDown, Ctrl+B/Ctrl+F | Page through items |
| `/` | Search requirement titles, relative paths, and ids; the title shows `/query` with a block caret (Left/Right/Home/End move it, Delete removes forward); Enter keeps the filter, Esc clears it |
| Enter | Expand/collapse a folder or query; open a requirement in the editor |
| Space | Action menu for the selected row (folders, tags, queries, membership, and the keys below) |
| Ctrl+N | New requirement; with a folder selected, it is filed there on first save |
| `d` / Delete | Open global-document deletion confirmation |
| `i` | Iteration filter |
| `o` | Cycle Current project / All projects / No project |
| `g` | Switch view: Folders (Current project) or Path, and Iteration |
| `H` | Show/hide implemented and verified requirements (Current project only) |
| `b` | Link/unlink the saved document to/from the current project |
| `I` | Edit iteration |
| `p` | Edit optional priority (Unset, P0-P3) |
| `s` / Ctrl+S | Save |
| Ctrl+G | Show or hide the requirement tree |

`h`/`l` and Left/Right work like the MindMap tree: one press collapses or expands
the selected row, and repeating the key climbs to the parent or steps into the first
child, so they walk the whole hierarchy. On a document row `l` has nothing to
expand and focuses the editor instead, keeping the open preview where it was. With
the preview showing, plain `h/l` therefore walks tree, preview, and linked test
points in both directions. Ctrl+W then `h/l`/Left/Right changes panes from any
mode. The tree reserves `g` for switching views, so use Home/End for its
boundaries. Priority changes preserve document order, Markdown, and unsaved text;
existing documents remain unset. At compact widths the tree title prioritizes the project scope, a specific
iteration and the search key. The full title also lists the view and delivery filter
when it fits. From a selected document, `l a` starts a linked title. Save pending
Markdown with Ctrl+S first. Source mode keeps its Vim append and visual-selection
commands. See [the terminal comparison](tui-first-test-point.md). See `doc/requirement-organization.md` for
the action menu. `/` filters the tree by a case-insensitive substring over each
document's title, relative path, and id (mirroring the Explore Feature search);
matches are shown as a flat list so a collapsed folder never hides one. The tree
title shows the live query with a block caret while you type — the same caret the
`: ` prompt and dialog fields draw — and advertises `[/] Search` when idle. Left/
Right/Home/End move the caret and Delete removes forward, so a query can be edited
mid-string. Typing debounces the rebuild, Enter keeps the filter for navigation,
and Esc clears it.

### Markdown Preview

Opening a document shows its Markdown rendered read-only, with the same
renderer as AI Chat. `Esc` steps back one level: Insert or Visual returns to
Browse, and Browse returns to Preview. Switching views never prompts; unsaved
edits show in the preview and the usual save/discard prompt appears only when
leaving the document. A new document opens directly in Insert.

| Key | Action |
|-----|--------|
| `j/k`, Down/Up | Scroll one row |
| `h/l`, Left/Right | Previous/next pane |
| Ctrl+W then `j/k` or Down/Up | Linked test points below / editor above |
| `gg/G`, Home/End | Scroll to top/bottom |
| PageUp/PageDown, Ctrl+B/Ctrl+F | Page through rows |
| `Tab` / `Shift+Tab` | Next/previous pane (Tree ↔ Editor ↔ Linked Test Points) |
| `/` | Search within the current requirement document (`Enter` jumps, `n`/`N` step matches, `Esc` clears) |
| `e` | Open the source in Browse without starting an edit |
| `i` | Open the source in Insert at the cursor |
| Ctrl+N | New requirement document |
| `I` / Ctrl+P | Edit iteration / priority |
| `s` / Ctrl+S | Save |

### Markdown Browse

| Key | Action |
|-----|--------|
| `hjkl`, arrows | Move cursor |
| `w/b/e` | Next word / previous word / word end |
| `0` / Home, `^`, `$` / End | Line start / first nonblank / line end |
| `gg/G` | Document top/bottom |
| PageUp/PageDown, Ctrl+B/Ctrl+F | Page through lines |
| `i/a` | Insert at/after cursor |
| `o/O` | Open a line below/above and enter Insert |
| `x`, `dd` | Delete character / line |
| `yy`, `p/P` | Yank line / paste after/before |
| `u`, Ctrl+R | Undo/redo |
| `Tab` / `Shift+Tab` | Next/previous pane (Tree ↔ Editor ↔ Linked Test Points) |
| `/` | Search within the current requirement document (`Enter` jumps, `n`/`N` step matches, `Esc` clears) |
| `v/V` | Character/line selection |
| `n` | Create a Proposed test point from a nonempty selection |
| Ctrl+N | New requirement document |
| `I` | Edit iteration |
| `s` / Ctrl+S | Save |
| Esc | Cancel a pending `d`/`y`/`g`; otherwise return to Preview |

Visual mode supports arrows/hjkl, w/b/e, 0/^/$ and End to extend the selection,
`n` to create a linked test point, `y` to yank, `d` to delete, and Esc to return
to Browse. A line selection includes the entire last line. This is a bounded Vim
subset: no counts, macros, named registers, search/replace, Ex commands, or full
operator-motion grammar.

### Markdown Insert

All printable ASCII and Unicode is text. Arrows and Home/End move the cursor;
Enter inserts a newline, Tab inserts four spaces, Backspace/Delete edit, and
Ctrl+S saves without leaving Insert. Esc returns to Browse. Bracketed paste is
accepted. Long lines soft-wrap; the editor and adjacent panes expose scrollbars.

In Preview, a line with `![alt](path)` is followed by the image. Relative
paths resolve from the document's folder, then from the project root; a missing
file shows a `▣ Image not found` row. Browse, Visual, and Insert show only the
Markdown source.

## Test Points

Test Points combines a 2D left-to-right MindMap canvas with a Linked Inspector,
and shows a top-bar requirement-link badge (click or press `Ctrl+G` / `b` to
open the requirement picker modal; click `×` to unlink). **F10 → Link
requirement views** controls whether selecting a requirement in Requirements
auto-links Test Points, Explore, and MindMap. Every node displays its live
coverage/execution status: `○` Uncovered, `◐` Linked, `⠋` Running, `✔` Passed,
`✖` Failed.

### Normal

| Key | Action |
|-----|--------|
| `h/j/k/l`, Left/Down/Up/Right | Navigate spatially across canvas nodes (parent, child, siblings); in Inspector Details move field selection/cursor |
| Tab/Shift+Tab, Ctrl+W then `h/l` | Switch focus between Canvas, Inspector Fields, and Requirement Links |
| `b` / Ctrl+G | Open or close the requirement-link picker modal (`/` searches, `Enter` links, `o` opens Requirements, `x` unlinks) |
| `Space` | Collapse or expand the selected branch |
| `/` | Find a point by ID, title, objective or hierarchy. Up/Down cycle matches, Enter keeps the selection and Esc clears the query |
| PageUp / PageDown | Scroll the focused Inspector |
| `[` / `]` | Select the previous or next linked scenario in the Inspector |
| `a` | Add child test point under the selected branch/node and edit inline (use `Sub / Title` with `/` to create nested branches) |
| `n` / `O` | Add sibling test point and edit inline |
| `i` / `e` / Enter | Edit selected node title or branch name inline (or edit active field in Inspector; follow link in Requirement Links) |
| `d` / Delete | Delete the selected test point or branch subtree |
| `u` / Ctrl+R | Undo / redo Test Points edits |
| `g` | Scaffold and link a `@teshi-tp:<id>` Scenario in a matching `.feature` file |
| `S` | Reverse-extract unlinked `.feature` Scenarios into the MindMap |
| `r` | Run all Scenarios linked to the selected node or subtree |
| `o` | Jump to the selected realized Gherkin Scenario in Explore |
| `f` | Cycle live coverage/execution filter (All / Uncovered / Linked / Passed / Failed) |
| `z` | Toggle fullscreen MindMap canvas |
| `0` | Center the 2D MindMap canvas in the viewport |
| `s` / Ctrl+S | Save `testpoints/testpoints.json` |
| Drag / Wheel / Shift+Wheel | Pan the 2D MindMap canvas vertically and horizontally; click selects node, double-click folds branch or edits leaf |

### Insert (Inline Canvas & Inspector)

All printable characters insert text. Arrows and Home/End move the cursor;
Backspace/Delete edit. Enter commits the edit. Esc discards it and returns to Normal.
A cancelled new node leaves no placeholder on disk. Inline canvas edits open a dedicated
single-line input strip above the map so long Unicode titles and the caret stay
visible while keeping the MindMap context below. Including `/` when editing a
leaf title splits prefix segments into hierarchy branches automatically.

At 70 columns and above, the Inspector reserves at least 38 columns so wrapped
titles, Gherkin step previews, failure messages, and contextual actions
(**Scaffold [g]**, **Open [o]**, **Run [r]**) remain readable. Empty canvases
show only **+Test point [a]** and **Extract [S]**. Below 70 columns, the top
pane switcher toggles between Canvas and Inspector. See
[the Test Points scenario review](tui-test-point-scenarios.md).

## Dialogs and pickers

Choice lists support `j/k` and Up/Down, `gg/G` and Home/End, and
Ctrl+B/Ctrl+F or PageUp/PageDown unless noted otherwise. Enter selects; Esc
cancels/closes. Text forms preserve printable `j/k`.

| Dialog | Additional keys / behavior |
|--------|----------------------------|
| Project picker | Up/Down or j/k, Enter to open, `o/O` to type a path, `w/W` to open Workspace overlay; Esc cancels |
| Workspace overlay | Browse: Up/Down or j/k (or mouse wheel), Enter opens (or creates when empty), `n` creates, `i` inspects, `r` renames, `d` deletes, Esc closes (all actions also available as clickable buttons); Detail: shows workspace ID/ports/target dir, Enter opens directory (hidden on reference rows), `m` attaches directory (running `workspace.toml` init in background), `a` adds ref, `x` removes selected directory or ref, `r` renames, `d` deletes, Esc returns to Browse; Forms: Tab/Shift+Tab, Up/Down, or clicking a field switches fields, Left/Right/Home/End/Ctrl+A/Ctrl+E/Delete/Ctrl+U/Ctrl+W edit, Enter saves, Esc cancels; Confirmations: Enter/y confirms, Esc/n cancels (openable via `Alt+W`, `/workspace`, `:workspace`, Project picker `w`, or clicking the global top-bar `Workspaces` / `Workspace: <name>` chip) |
| Project path | Printable text, including j/k; Backspace deletes; Enter switches; Esc cancels |
| Dirty project switch | S save-and-switch, D discard-and-switch, Esc cancel |
| Busy project switch | S stop-and-switch, Esc cancel; timeout leaves current project active |
| External file changed | Enter/r reload; Esc/k/K keep local |
| Agent change review | Y accept, N reject, D diff, S change summary; Esc blurs input first, otherwise rejects |
| Change Summary | List navigation; Enter jumps to the MindMap node |
| ACP permission | List navigation; Enter submits the highlighted option (this time only); `w` remembers an allow for this workspace or folder; Esc rejects |
| Quit confirmation | Defaults to Cancel (`[No]`) when opened via Esc; h/l or Left/Right select a button; Enter executes it; y/Y always exits; n/N/Esc cancels |
| Interrupt confirmation | h/l or Left/Right select a button; Enter/y interrupts; n/N/Esc keeps the turn running; the prompt closes by itself when the turn ends |
| Model/session deletion | Requested with dd, Delete, or the button; Enter/y confirms; Esc/n cancels; background input blocked |
| Conversation close | Requested with `x` or the Close button on the AI tab; Enter/y closes; Esc/n cancels; the last conversation reports instead of asking |
| Step keyword picker | List navigation; Enter applies; Esc cancels |
| Scenario location | List navigation; Enter selects; o or Esc closes |
| Slash suggestions | Up/Down selects; Enter/Tab executes; Esc dismisses; other keys continue typing |
| Requirement iteration filter | List navigation; Enter applies |
| Requirement iteration edit | Text and Backspace; Enter saves (empty = Unassigned); Esc cancels |
| Requirement priority | List navigation over Unset/P0-P3; Enter applies |
| Requirement deletion | Enter deletes; Esc cancels |
| Unsaved requirement | S saves and continues, D discards and continues, Esc cancels; save failure keeps the prompt |
| Generation scope | Enter starts, i changes iteration, Esc cancels |
| Model list | List navigation; Enter activates, a adds, e edits, dd/Delete requests deletion |
| Model form | Tab/Shift+Tab or Down/Up switch fields; Left/Right/Home/End move the cursor; Backspace/Delete edit; Enter or Ctrl+S submits; Esc cancels |
| Session history | List navigation; Enter resumes, dd/Delete requests deletion |
| Approval mode | List navigation; Enter applies Manual/Auto/Bypass |
| Agent selection | List navigation; Enter uses Native or the installed ACP agent |
| Installed ACP agents | List navigation; Enter selects; a/i opens the registry |
| ACP registry | List navigation; Enter installs the selected agent |
| Native Agent Profiles | List navigation; Enter selects; no active add/edit/delete form |
| ACP settings | List navigation; h/Left/Backspace returns; l/Right/Enter opens/applies; a opens Agent selection; p opens approvals |
| App Settings | List navigation; Enter/Space toggles switches or cycles UI language; Esc or the bottom-right Close control closes; changes save as you make them |
| Authentication panel | Esc closes |

Ctrl+comma or `/settings` opens ACP settings. Other active modals keep ownership
of their input. Terminals that cannot encode Ctrl+comma can use `/settings`.
Agent mode settings and Teshi approval modes remain separate controls.
F10, Ctrl+Shift+P, or `/preferences` opens Teshi app settings (F10 matches
icode's Settings binding). The first row controls whether AI chats receive
Teshi's extra prompt context (project context, authoring pipeline, generation
status, exploration, ACP task instructions, and the `teshi-authoring` MCP
bridge); it is on by default, and turning it off isolates ACP sessions so they
receive raw user prompts with no Teshi MCP server attached. The second
row cycles the UI language (System → English → 简体中文). The third row toggles
**Link requirement views** (on by default), controlling whether selecting a
requirement in the shared tree locates its test point and filters Explore and
MindMap. All three are persisted in the user settings file and save as you
change them. A UI language change also
retargets `features/<locale>/` in the open session unless the project was opened
with `-R` or Feature buffers are dirty.

## AI slash commands

| Command | Action |
|---------|--------|
| `/new` | New session |
| `/exit` | Exit Teshi |
| `/resume` | Resume the current project's most recent session |
| `/retry` | Continue an interrupted ACP task in the current session |
| `/copy`, `/copy N` | Copy the latest / last N completed nonempty assistant answers |
| `/paste` | Paste clipboard text or image into the composer |
| `/copy-code [N]` | Copy block N (default 1) from the last assistant answer |
| `/details` | Toggle full thinking and tool details |
| `/fold` | Expand or collapse the latest turn’s process, including while the agent runs |
| `/rename <title>`, `/rename --clear` | Set a custom conversation title / drop it and resume automatic titles |
| `/models` | Native model profiles or ACP model settings |
| `/sessions`, `/sessions legacy` | Project conversations / explicitly unassigned legacy history |
| `/project`, `/project <directory>` | Project picker / direct project switch |
| `/workspace`, `/workspace <name|id>` | Workspace overlay / switch to that workspace's primary directory |
| `/approval` | ACP agent approval settings; native backend approval modes |
| `/approval local` | Teshi permission-response policy (Manual/Auto/Bypass) |
| `/agent` | Session agent backend |
| `/acp` | Installed ACP agents and registry; `#` typed on an empty composer opens the same panel |
| `/settings` | ACP model, mode, thinking, and other advertised settings |
| `/preferences` | Teshi app settings: extra AI system-prompt sections, UI language, and requirement linkage |
| `/agent-profile` | Native Agent Profile selection |
| `/generate` | Start requirements → test points → scenarios generation |
| `/continue` | Continue generation after the human test-point review gate |

Conversations checkpoint every second and before normal lifecycle transitions.
Restoring ACP history retains agent selection and supplies saved text to a new
process; it does not restore its prior tool state or transient settings. Compatible
reasoning and tool progress are displayed in chat. `/copy` excludes partial text,
reasoning, and tools. Interrupted ACP tasks also expose a clickable Continue task
button; continuing is explicit and does not bypass generation review.


## Compact panes and external Feature refresh

- **F6** requests a Feature rescan. Automatic directory discovery runs at most
  once a second using the opened project's recursion scope. Running cases and
  pending agent edits defer synchronization. Dirty changes/deletions prompt;
  keep-local retains edits, reload accepts the disk version (including deletion).
- **Shift+Left / Shift+Right** pans the focused Explore pane four columns without
  moving focus. Existing scrollbar pointer controls remain available.
- **j / k** in Step changes selects individual additions/removals. Removed Steps
  are read-only; ambiguous modified text is not used to guess an edit target.
- Requirements, Testpoints, Explore, and MindMap (when its AI panel is open)
  switch to single-pane mode below 70 columns and display a clickable top pane
  switcher strip so every pane remains one tap away without `Ctrl+W` chords.
  Pane action strips automatically wrap to multiple rows when narrow and expose
  a clickable `⋯` overflow action sheet whenever any button still cannot fit.
  Below 92 columns, AI opens the full-width **Chats** drawer on the first visit.
  Select a chat with the pointer or `Enter`, or press `Esc` to open the current
  conversation. Reopen the drawer with the title-bar **Chats** (`≡`) chip or
  **Ctrl+G**. **[ / ]** switches conversations directly in the chat pane.
- The input focus border no longer adds a transient shortcut title. **Enter**
  sends; **Ctrl+J / Shift+Enter** inserts a newline, as before.

These changes have no PTY acceptance evidence yet.


## Chat profile title and ACP status row

The built-in fallback no longer adds a `Default` suffix to AI Chat. Custom profiles,
including a custom profile named Default, display `Agent: <name>`; `/agent-profile`
still opens selection. Agent/model controls and live metrics share a dedicated row
above the input box. Progress stays in the transcript; approval, errors and task
recovery have their own alert row. On narrow screens, Agent names are clipped and option chips may be omitted; the settings chip
(`⋯` when compact) or **Ctrl+,** opens the full settings picker. Errors, approval and
interrupted-task recovery retain priority.

## Chat activity and follow-up messages

Completed turns automatically collapse their execution process, keeping the question
and final answer visible. Click a process header to toggle that turn. Its summary
counts reads, searches, edits and commands; failed and interrupted calls remain in the
summary even at narrow widths. Use `/fold` in the AI composer to toggle the latest
turn's process, including while the agent is streaming. Interrupted turns stay open.
`/details` toggles all process and reasoning details in the current conversation.

Readable reasoning streams in a single line with a moving highlight and a preview of
the latest text. Click the `Thinking` label to open the full reasoning body; clicking
it again collapses it. These controls preserve the input focus. When a running turn
has no text or tool animation to show, a breathing dot appears where its next output
will arrive. Neither the wait indicator nor process controls enter copied messages.

The input remains editable during a response or approval wait. **Enter** queues a
follow-up, and successful completion submits queued messages in order. **Alt+Enter**
(also **Ctrl+Enter** / **Ctrl+Shift+Enter**) sends immediately: it cancels the active
turn without closing the ACP session, preserves partial output, keeps existing queued
items parked, and submits the current draft (or the front queued item when the input
is empty). Failed or cancelled turns pause the queue; sending another message appends
it and resumes the queue in order, and `/unqueue` returns the latest queued message to
the input for editing. Unsent messages survive session checkpoints and are paused on
restore. Queuing never approves tools or test points.

The configuration row shows an approximate live output rate, such as `~42 tok/s`, while
text or readable reasoning arrives. The estimate uses recent text, disappears during
tool execution or after a streaming pause, and remains separate from provider-reported
token usage and billing. Agents that omit tool details retain their original title;
Teshi does not infer tool categories from free-form titles.

## AI chat presentation

The chat frame stays neutral while the focused input uses the purple outline.
User messages have a subtle pink surface; answers retain a green role label, and the
newest finished answer also opens on a green `▌` bar. Thinking, tools and replies
still streaming keep the quiet `│` guide. Thinking, tools and secondary metadata remain muted. Code-block
and text-selection colors retain their own meaning within a user message.

The chat sidebar takes a quarter of the AI tab, clamped between 20 and 30
columns, and a subdued selected-row fill. It disappears below 90 columns so the
conversation keeps its reading width. On wider terminals **Ctrl+G** or the
title-bar **Chats** chip toggles it. Once a conversation is saved, the title also
shows its local session ID; click the ID to copy it. On narrow panels the ID is
kept while the agent name is dropped. Agent selection, model selection and
overflow settings remain available above the composer. The time, context and
optional token totals use complete fields rather than clipped numbers. A compact
context percentage preserves the warning in narrow layouts.

The input border contains no statistics. The visible `Send` or `Queue` button uses
the same action as Enter; while a turn is active with draft text, a companion
`⚡ Now` button sends immediately (same as `Alt+Enter`). Multiple queued follow-ups
display as a numbered list above the composer (up to 4 rows, with a `+N more queued`
summary when deeper), and each visible row exposes clickable `▶ Now` and `Edit`
chips. Very narrow inputs retain keyboard submission. Clicking an empty button
focuses the input without sending an empty message.
