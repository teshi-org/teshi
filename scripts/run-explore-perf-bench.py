#!/usr/bin/env python3
"""Automated Explore performance benchmark runner & baseline gate."""

import argparse
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_BASELINE = REPO_ROOT / "scripts" / "explore-perf-baseline.json"
GENERATOR_SCRIPT = REPO_ROOT / "scripts" / "generate-explore-perf-project.py"

DURATION_RE = r"([0-9]+(?:\.[0-9]+)?)(ns|µs|us|ms|s)"


def to_unit(value_str: str, unit: str, target_unit: str) -> float:
    val = float(value_str)
    to_us = {
        "ns": 1e-3,
        "µs": 1.0,
        "us": 1.0,
        "ms": 1e3,
        "s": 1e6,
    }
    us_val = val * to_us[unit]
    if target_unit == "us":
        return us_val
    if target_unit == "ms":
        return us_val / 1e3
    raise ValueError(f"Unsupported target unit: {target_unit}")


def parse_perf_output(output: str) -> dict[str, float]:
    metrics: dict[str, float] = {}
    patterns: list[tuple[str, str, str]] = [
        ("changed_steps_avg_us", rf"changed-steps perf:\s*avg\s*{DURATION_RE}", "us"),
        ("tag_filter_borrow_avg_us", rf"tag-filter borrow-based:\s*avg\s*{DURATION_RE}", "us"),
        ("catalog_scan_ms", rf"catalog-perf:\s*\d+\s*entries,\s*discover_bounded took\s*{DURATION_RE}", "ms"),
        ("realistic_load_ms", rf"realistic-project:.*?load took\s*{DURATION_RE}", "ms"),
        ("realistic_rows_ms", rf"realistic-rows:\s*filtered feature_browser_rows\s*{DURATION_RE}", "ms"),
        ("realistic_cold_ms", rf"realistic-frames:.*?\bcold\s*{DURATION_RE}", "ms"),
        ("realistic_warm_ms", rf"realistic-frames:.*?\bwarm\s*{DURATION_RE}", "ms"),
        ("realistic_filter_ms", rf"realistic-frames:.*?\bfilter\s*{DURATION_RE}", "ms"),
        ("realistic_nav_ms", rf"realistic-frames:.*?\bnav\s*{DURATION_RE}", "ms"),
        ("large_feature_cold_ms", rf"explore-perf cold:\s*\d+\s*scenarios,\s*avg\s*{DURATION_RE}", "ms"),
        ("large_feature_warm_ms", rf"explore-perf warm:\s*\d+\s*scenarios,\s*avg\s*{DURATION_RE}", "ms"),
        # --- Extended Explore stress metrics (2026-12 batch) ---
        ("catalog_scan_deep_ms", rf"catalog-deep-perf:\s*\d+\s*entries,\s*depth\s*\d+,\s*discover_bounded took\s*{DURATION_RE}", "ms"),
        ("tag_index_all_files_ms", rf"tag-index-perf:.*?build took\s*{DURATION_RE}", "ms"),
        ("tag_multi_filter_avg_us", rf"tag-index-perf:.*?multi-filter avg\s*{DURATION_RE}", "us"),
        ("realistic_search_ms", rf"realistic-interactions:.*?\bsearch\s*{DURATION_RE}", "ms"),
        ("realistic_column_nav_ms", rf"realistic-interactions:.*?\bcolumn-nav\s*{DURATION_RE}", "ms"),
        ("history_load_ms", rf"history-perf:.*?\bload\s*{DURATION_RE}", "ms"),
        ("history_switch_render_ms", rf"history-perf:.*?switch-render avg\s*{DURATION_RE}", "ms"),
        ("git_dirty_tree_render_ms", rf"git-dirty-perf:.*?dirty-tree avg\s*{DURATION_RE}", "ms"),
        ("git_diff_deleted_render_ms", rf"git-dirty-perf:.*?diff-deleted avg\s*{DURATION_RE}", "ms"),
        ("heavy_steps_render_ms", rf"heavy-steps-perf:.*?steps-render avg\s*{DURATION_RE}", "ms"),
        ("hscroll_unicode_width_ms", rf"heavy-steps-perf:.*?hscroll-unicode avg\s*{DURATION_RE}", "ms"),
        ("large_tree_culling_ms", rf"large-tree-culling-perf:\s*\d+\s*rows,\s*avg\s*{DURATION_RE}", "ms"),
        ("edit_mode_toggle_ms", rf"edit-mode-perf:\s*avg\s*{DURATION_RE}", "ms"),
    ]
    for key, regex, target_unit in patterns:
        match = re.search(regex, output)
        if match:
            metrics[key] = to_unit(match.group(1), match.group(2), target_unit)
    return metrics


def evaluate_metrics(
    current: dict[str, float], baseline_data: dict
) -> tuple[list[dict], bool]:
    spec = baseline_data["metrics"]
    rows: list[dict] = []
    all_ok = True
    for name, cfg in spec.items():
        unit = cfg["unit"]
        base = float(cfg["baseline"])
        budget = float(cfg["max"])
        val = current.get(name)
        if val is None:
            all_ok = False
            rows.append(
                {
                    "metric": name,
                    "unit": unit,
                    "baseline": base,
                    "current": None,
                    "max": budget,
                    "delta_pct": None,
                    "status": "MISSING",
                }
            )
            continue
        delta_pct = ((val - base) / base) * 100.0 if base > 0 else 0.0
        ok = val <= budget
        if not ok:
            all_ok = False
        rows.append(
            {
                "metric": name,
                "unit": unit,
                "baseline": base,
                "current": round(val, 3),
                "max": budget,
                "delta_pct": round(delta_pct, 1),
                "status": "PASS" if ok else "FAIL",
            }
        )
    return rows, all_ok


def print_report(rows: list[dict]) -> None:
    print("\nExplore Performance Benchmark Report")
    print("=" * 84)
    print(f"{'Metric':<28} {'Baseline':>10} {'Current':>10} {'Budget':>10} {'Delta':>9} {'Status':>8}")
    print("-" * 84)
    for row in rows:
        unit = row["unit"]
        base_str = f"{row['baseline']:.2f}{unit}"
        budget_str = f"{row['max']:.2f}{unit}"
        if row["current"] is None:
            cur_str = "-"
            delta_str = "-"
        else:
            cur_str = f"{row['current']:.2f}{unit}"
            delta_str = f"{row['delta_pct']:+.1f}%"
        print(f"{row['metric']:<28} {base_str:>10} {cur_str:>10} {budget_str:>10} {delta_str:>9} {row['status']:>8}")
    print("=" * 84)


def run_generator_smoke(preset: str) -> None:
    with tempfile.TemporaryDirectory(prefix="teshi-perf-smoke-") as tmp:
        cmd = [
            sys.executable,
            str(GENERATOR_SCRIPT),
            "--preset",
            preset,
            "--no-git",
            tmp,
        ]
        res = subprocess.run(cmd, cwd=REPO_ROOT, capture_output=True, text=True, check=True)
        print(res.stdout.strip())


def main() -> int:
    parser = argparse.ArgumentParser(description="Run teshi Explore perf benchmarks against baseline.")
    parser.add_argument("--baseline", type=Path, default=DEFAULT_BASELINE, help="Path to baseline JSON")
    parser.add_argument("--update-baseline", action="store_true", help="Write measured values back to baseline JSON")
    parser.add_argument("--json-out", type=Path, help="Optional path to write JSON benchmark report")
    parser.add_argument(
        "--with-generator-preset",
        choices=["medium", "large", "xlarge", "extreme"],
        help="Also verify the complex fixture generator script in a temp directory",
    )
    args = parser.parse_args()

    if args.with_generator_preset:
        run_generator_smoke(args.with_generator_preset)

    cmd = [
        "cargo",
        "test",
        "-p",
        "teshi-tui",
        "--locked",
        "--lib",
        "perf",
        "--",
        "--test-threads=1",
        "--nocapture",
    ]
    proc = subprocess.run(cmd, cwd=REPO_ROOT, capture_output=True, text=True)
    combined = proc.stdout + "\n" + proc.stderr
    if proc.returncode != 0:
        print(combined, file=sys.stderr)
        return proc.returncode

    baseline_data = json.loads(args.baseline.read_text(encoding="utf-8"))
    current = parse_perf_output(combined)
    rows, all_ok = evaluate_metrics(current, baseline_data)
    print_report(rows)

    if args.update_baseline:
        for name, cfg in baseline_data["metrics"].items():
            if name in current:
                cfg["baseline"] = round(current[name], 2)
        args.baseline.write_text(json.dumps(baseline_data, indent=2) + "\n", encoding="utf-8")
        print(f"Updated baseline file: {args.baseline}")

    if args.json_out:
        args.json_out.write_text(
            json.dumps({"ok": all_ok, "rows": rows}, indent=2) + "\n",
            encoding="utf-8",
        )

    return 0 if all_ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
