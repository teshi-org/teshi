# TUI latency measurements

The largest stall was in the HTTP inspector. With one expanded 2 MiB attachment,
a warm draw fell from 20.99 ms to 0.227 ms. Ordinary optimized chat, log,
Gherkin and Markdown scrolling improved by 1.13–1.21×. No general 100×
speedup was observed.

## Reproduction

Run from the repository root on Linux with the baseline commit available locally.

```sh
scripts/bench-tui.sh bench --baseline
scripts/bench-tui.sh bench
scripts/bench-tui.sh dev --baseline
scripts/bench-tui.sh dev
```

The wrapper runs the feature-gated TestBackend harness with isolated XDG and
session directories. The baseline uses an archive of
`0012134f251503b5fd5f251e5667262b4ca0a51a` with the benchmark and its
fixture feature enabled. The shell script adapts the renamed backlog flag and
exchange type. It leaves the checkout in place. The optimized bench profile
disables workspace LTO for both versions. The dev profile corresponds to the
local CLI installation profile.

Measurements used Linux x86-64, Ryzen 9 7940HX, Rust 1.100.1 and Ratatui
0.29 at 120 × 40. The optimized tables below show the median of each statistic
from three runs per binary pinned with `taskset -c 6` in before/after,
after/before, before/after order. Other builds and tests were running on the
machine. Differences of a few percent are within run-to-run variation.
The [per-run measurements](trials.csv) include this series and the repeat
after the workspace build. Group by series, version and measurement and
take the median of each numeric metric. For example, `A1` measures completed
paint, `A1 queue` measures time up to draw entry and `A1 draw` measures the
draw itself. The queue rows share the allocation counter with the complete
operation. Their zero allocation columns are placeholders.

The [initial baseline](before.md) and a [final run](after.md) include maxima,
allocation bytes, queue and draw percentiles for every fixture. B6 and B7
were added as separate probes against the original source after the initial
run. The [dev baseline](before-dev.md) and [dev result](after-dev.md) are
single runs. The initial runner fixture now registers its case ID and checks
the actual retained log count.

## Draw cost

Times are p50 / p95 / p99 in microseconds for `Terminal::draw` alone, after
warmup. Allocations are mean alloc/realloc calls per draw, sampled with a
process-wide counting allocator. Other threads can contribute. The final
column is median draw time outside the UI render callback, including diff,
TestBackend updates and buffer reset.

| Workload | Before (µs) | After (µs) | p50 gain | Allocations before → after | Outside UI after (µs) |
|---|---:|---:|---:|---:|---:|
| A1 • Chat scroll, 9,890 scrollable rows | 321.0 / 336.5 / 349.2 | 284.4 / 300.0 / 323.4 | 1.13× | 387.3 → 387.3 | 142.2 |
| A2 • Gherkin, 10,006 lines | 378.2 / 416.1 / 470.1 | 311.7 / 350.7 / 388.8 | 1.21× | 529.7 → 531.8 | 123.2 |
| A3 • Logs, 10,000 lines | 259.7 / 271.0 / 312.2 | 222.5 / 232.8 / 249.7 | 1.17× | 303.4 → 303.3 | 120.0 |
| A4 • Markdown, 13,601 preview rows | 256.6 / 267.5 / 281.4 | 223.1 / 233.4 / 253.9 | 1.15× | 214.0 → 214.0 | 131.5 |
| A5 • Explore, 1,000 steps | 300.0 / 312.6 / 335.6 | 294.6 / 312.2 / 332.2 | 1.02× | 344.0 → 344.0 | 123.5 |
| A6 • Expanded MindMap | 293.7 / 305.5 / 327.1 | 287.5 / 298.7 / 338.4 | 1.02× | 130.0 → 130.0 | 116.0 |
| A7 • Gherkin insert | 334.1 / 358.7 / 384.0 | 266.7 / 299.8 / 415.6 | 1.25× | 383.2 → 383.2 | 116.8 |
| A8 • Requirements insert | 255.6 / 295.7 / 312.3 | 248.4 / 260.0 / 311.1 | 1.03× | 282.1 → 282.1 | 117.7 |
| A9 • Requirements browse | 267.5 / 281.2 / 298.2 | 261.9 / 275.9 / 298.6 | 1.02× | 290.1 → 290.1 | 128.7 |
| A10 • Explore, 500 scenarios | 303.4 / 317.4 / 343.6 | 285.9 / 300.8 / 340.8 | 1.06× | 324.2 → 313.2 | 120.2 |
| B1 • Stream with scrolling | 345.8 / 377.8 / 408.6 | 307.9 / 340.0 / 359.1 | 1.12× | 566.9 → 566.9 | 122.7 |
| B1-lat • 500 daemon deltas queued | 364.9 / 407.6 / 734.6 | 326.3 / 360.0 / 784.0 | 1.12× | 551.9 → 551.9 | 141.9 |
| B2 • 150 API exchanges | 383.6 / 401.9 / 419.8 | 259.6 / 287.4 / 317.7 | 1.48× | 569.1 → 334.6 | 122.3 |
| B2-exp • 30 expanded exchanges | 419.0 / 477.4 / 500.3 | 277.6 / 300.2 / 339.4 | 1.51× | 815.0 → 364.6 | 122.2 |
| B3 • Streaming code fence | 353.0 / 370.3 / 389.1 | 333.0 / 352.0 / 421.4 | 1.06× | 449.2 → 449.2 | 121.9 |
| B4-lat • 5,000 runner logs queued | 279.6 / 308.2 / 325.2 | 234.8 / 261.3 / 289.3 | 1.19× | 305.2 → 305.2 | 120.8 |
| B5 • 2 MiB attachment | 20993.5 / 27023.2 / 36665.0 | 226.8 / 249.4 / 286.2 | 92.56× | 520.2 → 301.7 | 120.6 |
| B7 • 5,000 standalone chunks | 458.8 / 528.3 / 1337.9 | 368.8 / 438.1 / 1197.6 | 1.24× | 489.1 → 424.5 | 120.4 |
| C6 • Collapsed MindMap | 164.9 / 174.4 / 196.0 | 159.5 / 171.7 / 208.7 | 1.03× | 130.0 → 130.0 | 115.0 |

## Input and scheduling

Queue time starts when the simulated event is ready and ends at draw entry.
Paint time includes that interval and the completed TestBackend draw. A1–A5
use 1,000 consecutive actions each. B1-lat and B4-lat use the real event
drain with a queued key. B1-lat simulates the first bounded batch of 128
daemon notifications. The live daemon can also consume one lookahead event.
B4-lat times the first runner poll, including lookahead. B7 times the first
scroll action and paint, then checks that all 25,000 bytes were consumed
between trials. The flood fixtures measure latency to first paint.
Full backlog drain time is outside the measured interval. They exclude OS input delivery, unrelated loop
polls, transport, PTY output and the terminal emulator.

| Workload | Queue before (µs) | Queue after (µs) | Paint before (µs) | Paint after (µs) |
|---|---:|---:|---:|---:|
| A1 | 1.4 / 1.6 / 1.9 | 1.4 / 1.6 / 3.4 | 322.5 / 337.8 / 352.3 | 285.9 / 301.8 / 329.9 |
| A2 | 11.6 / 20.4 / 24.0 | 11.5 / 20.1 / 24.5 | 387.3 / 433.0 / 479.1 | 320.6 / 367.8 / 410.7 |
| A3 | 3.5 / 3.7 / 5.5 | 3.6 / 3.8 / 7.7 | 263.3 / 275.0 / 316.0 | 226.2 / 236.5 / 253.5 |
| A4 | 0.7 / 0.8 / 1.3 | 0.7 / 0.8 / 1.3 | 257.4 / 268.3 / 283.1 | 223.9 / 234.2 / 255.2 |
| A5 | 1.3 / 1.5 / 2.4 | 1.4 / 1.5 / 4.3 | 301.5 / 314.1 / 337.0 | 296.1 / 314.2 / 337.6 |
| B1-lat | 17.1 / 20.2 / 32.2 | 17.8 / 21.7 / 33.1 | 382.4 / 431.4 / 767.2 | 344.6 / 381.0 / 817.0 |
| B4-lat | 69.5 / 81.3 / 95.6 | 29.1 / 42.3 / 44.1 | 349.3 / 387.2 / 421.0 | 264.2 / 298.7 / 333.7 |
| B5 | 9.4 / 18.1 / 20.9 | 3.4 / 3.6 / 6.4 | 21003.5 / 27039.9 / 36687.2 | 230.4 / 252.8 / 289.6 |
| B7 | 655.1 / 687.5 / 963.6 | 18.5 / 22.7 / 30.8 | 1114.0 / 1445.0 / 2833.8 | 387.7 / 456.8 / 1225.7 |

Runner batching cut median queue time from 69.5 to 29.1 µs. The batch vector
increased total requested bytes per operation from 62,300 to 70,396, while
allocation count fell from 474 to 353. Bounding standalone backend work cut
median queue time from 655.1 to 18.5 µs. The daemon queue stayed near 18 µs.
The daemon key-to-paint p99 increased from 767 to 817 µs. With 50 samples
that percentile is the maximum. Streaming code and Gherkin insert also had
higher p99s despite lower medians.

Three additional paired trials after the workspace build checked these tail
results. The increases did not repeat. Daemon key-to-paint p99 was 732.7 →
724.9 µs, code-fence draw p99 was 380.3 → 365.9 µs and Gherkin insert draw
p99 was 381.3 → 312.2 µs. In this repeat B5 warm draws improved 91.68× and
B7 queue time improved 35.54×. Treat short-run extremes as diagnostics.

| Demand-driven check | Before | After |
|---|---:|---:|
| Clamped wheel bursts redrawn at chat tail | 200/200 | 0/200 |
| Release events redrawn | 0/200 | 0/200 |
| Empty-space hover events redrawn | 0/200 | 0/200 |
| Idle channel timeouts in two seconds | 4 | 4 |
| Identical Explore repaints in 33 seconds, PTY | 1 | 0 |

D1 counts timed waits using the production wait calculation. It does not
measure kernel wakeups. For the PTY check, run the standalone CLI against a
one-scenario feature in a 120 × 40 tmux pane with `TESHI_TEST_FRAME_PATH`
set to a temporary JSON file. Compare the frame count and cells after five
seconds and again 33 seconds later. The previous dev executable went from
frame 1 to 2 with identical cells. The new one stayed at frame 1. Visible
age labels track their next unit transition, and chat still checks the local
date. Animation, image tile, resize and background polling remain enabled.

## Attribution and limits

* Reusing width- and expansion-specific HTTP rows cut B5 draw allocations
  from 12,648,999 to 50,564 bytes. The intermediate row-cache build drew in
  260.6 µs but still took 16.0 ms for its first frame. Clipping long ASCII
  previews brought the final cold median to 5.94 ms from 21.64 ms originally.
  The first visible layout still scans payload bytes. Toggling one exchange
  (B6, command only) now copies only its ID. Median time fell from 27,172 to
  2.1 µs and requested bytes from 36,627,203 to 747.
* Flattening scenario references once per pass cut A10 draw bytes from
  143,270 to 99,270. Printable ASCII runs bypass grapheme segmentation in
  cached viewport lines. Mixed-width, control and combining sequences use
  Ratatui. The A1–A4 time gains above had essentially flat allocation counts.
* Optimizing the cell, string and Unicode dependencies in the dev profile
  reduced a bare styled frame from 1,793 to 137 µs. Dev draw medians went
  from 4,557 to 879 µs for chat, 4,047 to 524 µs for logs, 3,969 to 483 µs
  for Markdown and 312,665 to 570 µs for warm B5. The B5 cold dev frame
  still took 103 ms.
* A Linux SIGPROF run sampled instruction addresses in an optimized binary
  linked with symbols. Before the changes, 528 of 4,622 executable samples
  landed in `json_bytes`, 343 in the JSON preview writer and 118 in the
  old line-count writer. In a final run, 8 of 2,417 landed in `json_bytes`,
  479 in Unicode string width, 294 in `Buffer::diff`, 263 in grapheme
  iteration and 103 in buffer reset. These are whole-suite samples including
  fixture setup. The two extra command and queue probes were only present
  in the final sampling run.
* P0, an unchanged styled 4,800-cell frame, measured 114.1 → 112.0 µs.
  P0-scroll, rewriting all cells, measured 366.4 → 375.3 µs. A 100×
  improvement on A1 would require 3.21 µs total. Its measured work outside
  the UI callback alone took 142.2 µs. Even a free callback would allow only
  about 2.26× over the baseline with this same full-frame path. This bound
  applies to the measured Ratatui path and viewport. It is not a hardware
  limit or a bound on other rendering architectures.

## Validation scope

The regression tests compare the viewport painter to Ratatui cell for cell
through clipping boundaries, compare cached HTTP rows to eager rows, replace
a response without changing its ID, replay 1,024 interleaved character and
resize events, and check ordered delivery through multiple backend polls.
Two real-terminal tests also failed against the previous CLI. Restoring
history could reuse a cached transcript when the new session had the same
agent ID, message count and revision. A keyword row click could count as a
double-click after canceling and reopening the picker. Both transitions now
reset the relevant state and have regression tests. The paired trials
preceded these fixes and do not exercise those transitions. One more
CPU-pinned pair with the fixes measured A1 draw at 321.6 → 288.1 µs,
B5 draw at 19,470.6 → 227.4 µs and B7 queue at 648.6 → 18.8 µs.

Native workspace tests passed (2,577 passed, 11 ignored, excluding the
WebAssembly-only frontend). The separate TUI runner passed 28 default
tests. Across the initial local gate and rerun of the two affected groups,
all five groups passed, including 156 terminal tests. The live CodeBuddy
conversation requires an authenticated agent and was not run.

An isolated Linux PTY probe exercised the unchanged terminal guard under
normal return and panic unwinding. Both restored termios and emitted the
mouse, paste, cursor and alternate-screen cleanup sequences.

These benchmarks do not establish a bound on synchronous filesystem or
sidecar operations. For example, standalone session checkpoints and explicit
plaintext fetches can still block, and the first load of a new capture can
cost more than a warm scroll. The renderer still allocates for visible text
and controls. There is no guarantee that every event with unchanged output
will skip drawing.
