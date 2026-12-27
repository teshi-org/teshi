# Explore Run Details demo

A self-contained project for exercising the Explore tab's fourth pane:
**Features | Scenarios / Steps | Run Details**.

The demo runner speaks runner protocol v1 and writes synthetic evidence into the
run directory Teshi creates. It never calls the network and needs no services.

## Prerequisites

- A Teshi build from this branch/worktree. The globally installed `teshi` may
  predate Run Details.
- Python 3.10+ on `PATH` (the runner script is plain standard library).
- Optional: Pillow for labelled screenshots. Without it the runner writes a
  stdlib-generated PNG with the same evidence semantics.

## Run it

From this directory (`demo/explore-run-details`):

```powershell
# Windows PowerShell
cd demo/explore-run-details
..\..\target\debug\teshi.exe .
```

```bash
# Linux / macOS
cd demo/explore-run-details
../../target/debug/teshi .
```

If the binary is missing, build it once from the repository root:

```powershell
cargo build -p teshi-cli
```

The helper scripts `run-demo.ps1` / `run-demo.sh` build when needed and launch
from the correct working directory.

## Try the demo scenarios

The `Login` Feature has four scenarios with different outcomes:

| Scenario | What it demonstrates |
|---|---|
| **Successful login** | `Screenshots` + `API` + `Logs` + `Files`: inline/preview-fallback screenshots, HTTP 200, recording, unknown artifact. Every step also sees the case-level overview screenshot. Select the last step to see the recording. |
| **Rejected password** | Failed step defaults to the `API` tab; `401`, red assertion row, collapsed bodies, screenshot. |
| **Locked account** | `Logs` + `Files` with a recording and an unknown `raw_events` artifact. |
| **Unavailable target** | `BLOCKED` warning chip and category text, with no fabricated evidence. |

`Checkout` has a passed case and a second blocked case so the pane keeps the
same structure when switching Features/runners.

### Steps

1. Launch the demo and press `4` for Explore.
2. Select `features/login.feature` in **Features**.
3. Press `r` to run every scenario in that Feature. The demo run takes a few
   seconds and writes real protocol events, screenshots and a tiny MP4.
4. Press `l` for **Scenarios** and use `j/k` to select **Rejected password**.
   On the first visit, **Then status is 200** is selected. Press `Enter` to
   inspect the failed comparison and `Esc` to return. Press `l` for **Steps**.
5. Press `Tab` until **Run Details** is focused (its border turns purple), or
   press `l` from Steps.
6. Inside Run Details:
   - Click an inner tab to switch family, or use `Tab` / `Shift+Tab`.
   - Click a screenshot, HTTP exchange, log line, recording or unknown artifact
     block to select it; the pane focuses itself.
   - The mouse wheel scrolls the content under the pointer.
   - `j/k` select a row; `PageUp`/`PageDown` scroll expanded content.
   - `Space` toggles HTTP previews. `Alt+1` through `Alt+7` toggle individual sections.
   - `Enter` opens a screenshot or recording, or inspects HTTP and logs fullscreen.
     Use `Tab` to switch sections, `/` to search, `y` to copy a section and `Esc` to return.
   - On **Rejected password**, select **Then status is 200** to revisit the failed
     assertion with expected 200 and actual 401. The demo has no plaintext sidecar.
   - `o` hands the selected artifact/URL to the system opener.
   - `y` copies the selected path or URL.
   - `h` returns to Steps.
7. Re-run with `r` at any time; each run gets a fresh evidence directory under
   `.teshi/runs/<run>/`.

## Graphics and fallback

The runner always writes PNG files. Whether the pane draws pixels is decided by
the terminal:

```powershell
# Force the no-graphics fallback: same layout, path instead of pixels
$env:TESHI_IMAGE_PROTOCOL='none'
..\..\target\debug\teshi.exe .
```

```powershell
# Sixel terminal (for example Windows Terminal 1.22+)
$env:TESHI_IMAGE_PROTOCOL='sixel'
..\..\target\debug\teshi.exe .
```

Remove the variable to use automatic detection. `halfblocks` is treated as
"off" for UI screenshots by design.

## Narrow terminal

At 70–101 columns, move right from Files to give the tree's space to
evidence. Click Files or press `h` from Scenarios to return. Below 70
columns or 12 content rows, only the focused pane is drawn. In Run Details,
`Tab` cycles evidence families and `Esc` returns to Scenarios.

## What the runner emits

`runner/demo_runner.py` emits:

- `start_run` with `steps`, `artifacts`, `blocked`, `http_exchange`
- `start_case` / `start_step` / `end_step`
- `artifact` rows with and without `step_id` (case-level evidence stays
  visible on every step)
- `http_exchange` rows with request/response bodies and assertions
- `log` lines
- `case_passed`, `case_failed`, `case_blocked`, `end_run`

The runner writes evidence to the host-provided `.teshi/runs/<run>/`
directory. Run Details also reads existing runs from the legacy screenshot
store. For a non-HTTP example with custom evidence kinds and a file-backed
section, see [the command runner](../runner-evidence/README.md).
