import importlib.util
import json
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
BENCH_SCRIPT = REPO_ROOT / "scripts" / "run-explore-perf-bench.py"
GEN_SCRIPT = REPO_ROOT / "scripts" / "generate-explore-perf-project.py"
BASELINE_FILE = REPO_ROOT / "scripts" / "explore-perf-baseline.json"

spec = importlib.util.spec_from_file_location("run_explore_perf_bench", BENCH_SCRIPT)
bench = importlib.util.module_from_spec(spec)
assert spec.loader is not None
spec.loader.exec_module(bench)


SAMPLE_CARGO_OUTPUT = """
changed-steps perf: avg 24.395µs per call (400 total changed steps)
tag-filter borrow-based: avg 186.855µs per call (30000 total matches)
catalog-perf: 2051 entries, discover_bounded took 4.578756ms
realistic-project: 304 files, 3648 scenarios, load took 256.6ms
realistic-rows: filtered feature_browser_rows 12.92ms
realistic-frames: cold 11.1ms, warm 9.76ms, filter 47.8ms, nav 10.39ms
realistic-interactions: search 8.72ms, column-nav 12.26ms
explore-perf cold: 500 scenarios, avg 9.8ms per panel frame
explore-perf warm: 500 scenarios, avg 4.42ms per panel frame
catalog-deep-perf: 268 entries, depth 20, discover_bounded took 4.612ms
tag-index-perf: 300 files, 200 tags, build took 42.1ms, multi-filter avg 2.55µs
history-perf: 30 runs, load 53.0ms, switch-render avg 8.1ms
git-dirty-perf: dirty-tree avg 8.51ms, diff-deleted avg 7.88ms
heavy-steps-perf: steps-render avg 8.61ms, hscroll-unicode avg 9.95ms
large-tree-culling-perf: 3075 rows, avg 48.51ms
edit-mode-perf: avg 38.8ms per toggle+frame (toggles 54.042µs, edit frames 68.7ms, explore frames 9.0ms each)
"""


def run_generator(args: list[str], target: Path) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, str(GEN_SCRIPT), *args, str(target)],
        check=True,
        capture_output=True,
        text=True,
    )


class ExplorePerfBenchTests(unittest.TestCase):
    def test_parse_perf_output_extracts_all_metrics(self) -> None:
        parsed = bench.parse_perf_output(SAMPLE_CARGO_OUTPUT)
        baseline = json.loads(BASELINE_FILE.read_text(encoding="utf-8"))
        self.assertEqual(set(parsed.keys()), set(baseline["metrics"].keys()))
        self.assertEqual(len(parsed), 24)
        self.assertAlmostEqual(parsed["changed_steps_avg_us"], 24.395, places=3)
        self.assertAlmostEqual(parsed["realistic_load_ms"], 256.6, places=3)
        # Spot-check the extended batch: units convert correctly and the
        # catalog-deep line is not confused with the flat catalog-perf line.
        self.assertAlmostEqual(parsed["catalog_scan_deep_ms"], 4.612, places=3)
        self.assertAlmostEqual(parsed["catalog_scan_ms"], 4.578756, places=4)
        self.assertAlmostEqual(parsed["tag_index_all_files_ms"], 42.1, places=3)
        self.assertAlmostEqual(parsed["tag_multi_filter_avg_us"], 2.55, places=3)
        self.assertAlmostEqual(parsed["realistic_search_ms"], 8.72, places=3)
        self.assertAlmostEqual(parsed["realistic_column_nav_ms"], 12.26, places=3)
        self.assertAlmostEqual(parsed["history_load_ms"], 53.0, places=3)
        self.assertAlmostEqual(parsed["history_switch_render_ms"], 8.1, places=3)
        self.assertAlmostEqual(parsed["git_dirty_tree_render_ms"], 8.51, places=3)
        self.assertAlmostEqual(parsed["git_diff_deleted_render_ms"], 7.88, places=3)
        self.assertAlmostEqual(parsed["heavy_steps_render_ms"], 8.61, places=3)
        self.assertAlmostEqual(parsed["hscroll_unicode_width_ms"], 9.95, places=3)
        self.assertAlmostEqual(parsed["large_tree_culling_ms"], 48.51, places=3)
        self.assertAlmostEqual(parsed["edit_mode_toggle_ms"], 38.8, places=3)

    def test_evaluate_metrics_flags_budget_breach_and_missing(self) -> None:
        baseline = json.loads(BASELINE_FILE.read_text(encoding="utf-8"))
        parsed = bench.parse_perf_output(SAMPLE_CARGO_OUTPUT)
        _, ok = bench.evaluate_metrics(parsed, baseline)
        self.assertTrue(ok)

        over_budget = dict(parsed)
        over_budget["realistic_warm_ms"] = 999.0
        rows, ok = bench.evaluate_metrics(over_budget, baseline)
        self.assertFalse(ok)
        statuses = {r["metric"]: r["status"] for r in rows}
        self.assertEqual(statuses["realistic_warm_ms"], "FAIL")

        missing = dict(parsed)
        missing.pop("catalog_scan_ms")
        rows, ok = bench.evaluate_metrics(missing, baseline)
        self.assertFalse(ok)
        statuses = {r["metric"]: r["status"] for r in rows}
        self.assertEqual(statuses["catalog_scan_ms"], "MISSING")

        # Extended-batch metrics gate too: a breach and a missing entry both
        # fail the run.
        over_new = dict(parsed)
        over_new["large_tree_culling_ms"] = 9999.0
        rows, ok = bench.evaluate_metrics(over_new, baseline)
        self.assertFalse(ok)
        statuses = {r["metric"]: r["status"] for r in rows}
        self.assertEqual(statuses["large_tree_culling_ms"], "FAIL")

        missing_new = dict(parsed)
        missing_new.pop("edit_mode_toggle_ms")
        rows, ok = bench.evaluate_metrics(missing_new, baseline)
        self.assertFalse(ok)
        statuses = {r["metric"]: r["status"] for r in rows}
        self.assertEqual(statuses["edit_mode_toggle_ms"], "MISSING")

    def test_generator_script_creates_complex_structure(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "proj"
            run_generator(
                [
                    "--modules",
                    "2",
                    "--files-per-module",
                    "2",
                    "--flat-files",
                    "5",
                    "--flat-noise-files",
                    "2",
                    "--large-scenarios",
                    "12",
                    "--heavy-table-rows",
                    "5",
                    "--history-runs",
                    "3",
                    "--no-git",
                ],
                target,
            )
            self.assertTrue((target / "mega-flat-dir" / "flat-feature-00000.feature").is_file())
            self.assertTrue((target / "stress-suites" / "large-12-scenarios.feature").is_file())
            self.assertTrue((target / "stress-suites" / "heavy-tables-and-docstrings.feature").is_file())
            self.assertTrue((target / ".teshi" / "logs" / "replay-screenshots" / "run-0002" / "run.json").is_file())

            # Structural contracts for the Explore stress surface.
            module_dirs = sorted((target / "modules").glob("org-*/domain-*/svc-*/module-*"))
            self.assertGreaterEqual(len(module_dirs), 2, "nested org/domain/svc/module path missing")
            self.assertTrue((target / "deep" / "layer-01-enterprise-domain").is_dir())
            for stress in (
                "unicode-wide-stress.feature",
                "multi-rule-examples-stress.feature",
                "tag-only-no-feature.feature",
                "empty-only-comments.feature",
                "incomplete-syntax.feature",
            ):
                self.assertTrue((target / "stress-suites" / stress).is_file(), stress)

            # Every valid feature file carries a leading tag block; the
            # comment-only fixture is the sole exception (bare tags are not
            # valid Gherkin without a Feature).
            offenders = []
            for feature in target.rglob("*.feature"):
                if feature.name == "empty-only-comments.feature":
                    continue
                lines = feature.read_text(encoding="utf-8").splitlines()
                first = next(
                    (line for line in lines if line.strip() and not line.strip().startswith("#")),
                    "",
                )
                if not first.startswith("@"):
                    offenders.append(str(feature.relative_to(target)))
            self.assertEqual(offenders, [], f"feature files without leading tags: {offenders[:5]}")

            # Module files carry the full default tag budget (8+ tags).
            sample_module_file = sorted(module_dirs[0].glob("*.feature"))[0]
            tag_tokens = 0
            for line in sample_module_file.read_text(encoding="utf-8").splitlines():
                stripped = line.strip()
                if stripped.startswith("@"):
                    tag_tokens += len(stripped.split())
                elif stripped and not stripped.startswith("#"):
                    break
            self.assertGreaterEqual(tag_tokens, 8)

            # run.json manifests use the "type" event schema the TUI parser
            # expects (schema_version >= 2).
            run_json = json.loads(
                (target / ".teshi" / "logs" / "replay-screenshots" / "run-0000" / "run.json").read_text(
                    encoding="utf-8"
                )
            )
            self.assertGreaterEqual(run_json.get("schema_version", 0), 2)
            events = run_json.get("events", [])
            self.assertTrue(events, "run.json has no events")
            self.assertTrue(
                all("type" in event for event in events),
                "run.json events must carry a 'type' field",
            )

    def test_generator_medium_preset_smoke(self) -> None:
        started = time.monotonic()
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "proj"
            run_generator(["--preset", "medium", "--no-git"], target)
            feature_count = len(list(target.rglob("*.feature")))
        elapsed = time.monotonic() - started
        self.assertGreater(feature_count, 1000, "medium preset should exceed 1k feature files")
        self.assertLess(elapsed, 5.0, f"medium preset too slow: {elapsed:.2f}s")

    def test_generator_git_dirty_state(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "proj"
            run_generator(
                [
                    "--modules",
                    "3",
                    "--files-per-module",
                    "1",
                    "--flat-files",
                    "3",
                    "--flat-noise-files",
                    "0",
                    "--large-scenarios",
                    "3",
                    "--heavy-table-rows",
                    "2",
                    "--history-runs",
                    "1",
                    "--dirty-modified",
                    "3",
                    "--dirty-deleted",
                    "2",
                    "--dirty-untracked",
                    "2",
                ],
                target,
            )
            porcelain = subprocess.run(
                ["git", "status", "--porcelain"],
                cwd=target,
                capture_output=True,
                text=True,
                check=True,
            ).stdout.splitlines()
            modified = [line for line in porcelain if line[:2].strip() == "M"]
            untracked = [line for line in porcelain if line.startswith("??")]
            deleted = [line for line in porcelain if line[:2].strip() == "D"]
            self.assertGreaterEqual(len(modified), 3, f"expected 3 modified, got: {porcelain[:10]}")
            self.assertGreaterEqual(len(untracked), 2, f"expected 2 untracked, got: {porcelain[:10]}")
            self.assertGreaterEqual(len(deleted), 2, f"expected 2 deleted, got: {porcelain[:10]}")
            self.assertTrue(
                any("deep/" in line for line in modified),
                f"expected modified file under deep/, got: {modified}",
            )
            self.assertTrue(
                any("deep/" in line for line in deleted),
                f"expected deleted file under deep/, got: {deleted}",
            )


if __name__ == "__main__":
    unittest.main()
