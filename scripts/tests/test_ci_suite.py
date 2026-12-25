"""Fail-closed coverage tests: missing, duplicated, skipped and mismatched evidence."""

from copy import deepcopy
import json
import hashlib
import io
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import ci_suite as suite


class PartitionTests(unittest.TestCase):
    def test_only_terminal_shards_pin_the_acceptance_locale(self):
        with patch.dict(os.environ, {}, clear=False):
            os.environ.pop("TESHI_LOCALE", None)
            suite.pin_acceptance_locale("backend")
            self.assertNotIn("TESHI_LOCALE", os.environ, "backend unit tests keep their own locale")
            suite.pin_acceptance_locale("directory")
            self.assertNotIn("TESHI_LOCALE", os.environ)
            suite.pin_acceptance_locale("terminal-self")
            self.assertEqual(os.environ["TESHI_LOCALE"], "en")
            os.environ.pop("TESHI_LOCALE", None)
            suite.pin_acceptance_locale("terminal-c")
            self.assertEqual(os.environ["TESHI_LOCALE"], "en")

    def test_failed_binary_does_not_hide_results_from_independent_later_binaries(self):
        identity = dict(source_sha="local", platform=sys.platform, partition_sha256="partition")
        targets = [dict(id=f"test:{name}", owner="terminal-b", executable=f"{name}.exe",
                        sha256="binary", tests=[dict(name=name, ignored=True)])
                   for name in ("first", "second")]
        inventory = dict(**identity, targets=targets, doc_tests=[])
        labels = []

        def run(command, artifacts, label, timeout, serial_libtest=False):
            labels.append(label)
            failed = label == "test:first"
            suite.write(artifacts / "timings.json", dict(tests=[dict(name=label.split(":")[1], result="FAILED" if failed else "ok")]))
            return 101 if failed else 0

        with tempfile.TemporaryDirectory() as name, \
                patch.object(suite, "assert_identity"), \
                patch.object(suite, "configure_environment"), \
                patch.object(suite, "identity", return_value=identity), \
                patch.object(suite, "digest", return_value="binary"), \
                patch.object(suite.command_runner, "run", side_effect=run):
            with self.assertRaises(RuntimeError):
                suite.execute(inventory, "terminal-b", Path(name))
            result = suite.read(Path(name) / "execution.json")
            self.assertEqual(labels, ["test:first", "test:second"])
            self.assertEqual(len(result["targets"]), 2)
            self.assertEqual(result["targets"][1]["command_status"], 0)
            self.assertEqual(result["status"], "failed")
            self.assertTrue(result["errors"])

    def test_terminal_shard_retries_only_failed_tests_and_records_flaky_attempts(self):
        identity = dict(source_sha="local", platform=sys.platform, partition_sha256="partition")
        targets = [dict(id="test:fixture", owner="terminal-b", executable="fixture.exe",
                        sha256="binary", tests=[dict(name="stable", ignored=True), dict(name="flaky", ignored=True)])]
        inventory = dict(**identity, targets=targets, doc_tests=[])
        calls = []

        def run(command, artifacts, label, timeout, serial_libtest=False):
            calls.append((command, label))
            if "--exact" not in command:
                suite.write(artifacts / "timings.json", dict(tests=[
                    dict(name="stable", result="ok", elapsed_seconds=0.5),
                    dict(name="flaky", result="FAILED", elapsed_seconds=1.0),
                ]))
                return 101
            # Fail retry 1, pass retry 2.
            passed = label.endswith("#retry-2")
            suite.write(artifacts / "timings.json", dict(tests=[
                dict(name="flaky", result="ok" if passed else "FAILED", elapsed_seconds=0.4),
            ]))
            return 0 if passed else 101

        with tempfile.TemporaryDirectory() as name, \
                patch.object(suite, "assert_identity"), \
                patch.object(suite, "configure_environment"), \
                patch.object(suite, "identity", return_value=identity), \
                patch.object(suite, "digest", return_value="binary"), \
                patch.object(suite.command_runner, "run", side_effect=run):
            result = suite.execute(inventory, "terminal-b", Path(name), retries=2)
            self.assertEqual(result["status"], "passed")
            self.assertEqual(len(calls), 3)
            self.assertIn("--exact", calls[1][0])
            self.assertIn("flaky", calls[1][0])
            self.assertEqual(len(result["flaky_retries"]), 2)
            self.assertEqual([r["result"] for r in result["flaky_retries"]], ["FAILED", "ok"])
            self.assertEqual(result["targets"][0]["command_status"], 0)
            flaky_entry = next(t for t in result["targets"][0]["tests"] if t["name"] == "flaky")
            self.assertEqual(flaky_entry["result"], "ok")
            self.assertEqual(flaky_entry["attempts"], 3)

    def test_persistent_failure_still_fails_after_exhausting_retries(self):
        identity = dict(source_sha="local", platform=sys.platform, partition_sha256="partition")
        targets = [dict(id="test:fixture", owner="terminal-b", executable="fixture.exe",
                        sha256="binary", tests=[dict(name="broken", ignored=True)])]
        inventory = dict(**identity, targets=targets, doc_tests=[])

        def run(command, artifacts, label, timeout, serial_libtest=False):
            suite.write(artifacts / "timings.json", dict(tests=[dict(name="broken", result="FAILED", elapsed_seconds=0.2)]))
            return 101

        with tempfile.TemporaryDirectory() as name, \
                patch.object(suite, "assert_identity"), \
                patch.object(suite, "configure_environment"), \
                patch.object(suite, "identity", return_value=identity), \
                patch.object(suite, "digest", return_value="binary"), \
                patch.object(suite.command_runner, "run", side_effect=run):
            with self.assertRaises(RuntimeError):
                suite.execute(inventory, "terminal-b", Path(name), retries=2)
            result = suite.read(Path(name) / "execution.json")
            self.assertEqual(result["status"], "failed")
            self.assertEqual(len(result["flaky_retries"]), 2)
            self.assertEqual(result["targets"][0]["command_status"], 101)

    def test_abnormal_binary_exit_is_not_masked_by_retry_pass(self):
        identity = dict(source_sha="local", platform=sys.platform, partition_sha256="partition")
        targets = [dict(id="test:fixture", owner="terminal-b", executable="fixture.exe",
                        sha256="binary", tests=[dict(name="flaky", ignored=True)])]
        inventory = dict(**identity, targets=targets, doc_tests=[])

        def run(command, artifacts, label, timeout, serial_libtest=False):
            if label == "test:fixture":
                suite.write(artifacts / "timings.json", dict(tests=[dict(name="flaky", result="FAILED", elapsed_seconds=0.2)]))
                return -6
            suite.write(artifacts / "timings.json", dict(tests=[dict(name="flaky", result="ok", elapsed_seconds=0.2)]))
            return 0

        with tempfile.TemporaryDirectory() as name, \
                patch.object(suite, "assert_identity"), \
                patch.object(suite, "configure_environment"), \
                patch.object(suite, "identity", return_value=identity), \
                patch.object(suite, "digest", return_value="binary"), \
                patch.object(suite.command_runner, "run", side_effect=run):
            with self.assertRaises(RuntimeError):
                suite.execute(inventory, "terminal-b", Path(name), retries=1)
            result = suite.read(Path(name) / "execution.json")
            self.assertEqual(result["status"], "failed")
            self.assertEqual(result["targets"][0]["command_status"], -6)

    def test_backend_shard_never_retries_even_when_retries_configured(self):
        identity = dict(source_sha="local", platform=sys.platform, partition_sha256="partition")
        targets = [dict(id="test:unit", owner=None, executable="unit.exe",
                        sha256="binary", tests=[dict(name="unit_case", ignored=False)])]
        inventory = dict(**identity, targets=targets, doc_tests=[])
        calls = []

        def run(command, artifacts, label, timeout, serial_libtest=False):
            calls.append(label)
            suite.write(artifacts / "timings.json", dict(tests=[dict(name="unit_case", result="FAILED")]))
            return 101

        with tempfile.TemporaryDirectory() as name, \
                patch.object(suite, "assert_identity"), \
                patch.object(suite, "configure_environment"), \
                patch.object(suite, "identity", return_value=identity), \
                patch.object(suite, "digest", return_value="binary"), \
                patch.object(suite.command_runner, "run", side_effect=run):
            with self.assertRaises(RuntimeError):
                suite.execute(inventory, "backend", Path(name), retries=2)
            self.assertEqual(calls, ["test:unit"])

    def test_backend_verifies_prepared_doctests_without_running_cargo(self):
        identity = dict(source_sha="local", platform=sys.platform, partition_sha256="partition")
        inventory = dict(
            **identity,
            targets=[],
            doc_tests=["renders"],
            doc_observations=[dict(name="renders", result="ok")],
        )
        commands = []

        def run(command, artifacts, label, timeout, serial_libtest=False):
            commands.append(command)
            return 0

        with tempfile.TemporaryDirectory() as name, \
                patch.object(suite, "assert_identity"), \
                patch.object(suite, "configure_environment"), \
                patch.object(suite, "identity", return_value=identity), \
                patch.object(suite.command_runner, "run", side_effect=run):
            result = suite.execute(inventory, "backend", Path(name))
            self.assertEqual(commands, [])
            self.assertEqual(result["doctests"], [dict(name="renders", result="ok")])

        missing = dict(**identity, targets=[], doc_tests=["renders"])
        with tempfile.TemporaryDirectory() as name, \
                patch.object(suite, "assert_identity"), \
                patch.object(suite, "configure_environment"), \
                patch.object(suite, "identity", return_value=identity), \
                patch.object(suite.command_runner, "run", side_effect=run):
            with self.assertRaises(RuntimeError):
                suite.execute(missing, "backend", Path(name))

    def test_prepare_inventories_doctests_with_list_and_runs_non_empty_doctests(self):
        identity = dict(source_sha="local", platform=sys.platform, partition_sha256="partition")
        for doc_output, expect_doctest_run in (("Doc-tests teshi_tui_runner\n0 tests, 0 benchmarks\n", False),
                                               ("src/lib.rs - renders (line 10): test\n1 test, 0 benchmarks\n", True)):
            with self.subTest(expect_doctest_run=expect_doctest_run), tempfile.TemporaryDirectory() as name:
                root = Path(name)
                (root / "crates/teshi-tui-runner/src").mkdir(parents=True)
                (root / "crates/teshi-tui-runner/tests/fixtures").mkdir(parents=True)
                (root / "crates/teshi-tui/src").mkdir(parents=True)
                (root / "features/zh-CN/项目/加载").mkdir(parents=True)
                for path in (
                    "features/zh-CN/项目/加载/项目目录加载.feature",
                    "crates/teshi-tui-runner/Cargo.toml",
                    "crates/teshi-tui-runner/Cargo.lock",
                    "crates/teshi-tui/src/lib.rs",
                    "crates/teshi-tui/src/test_frame.rs",
                ):
                    (root / path).write_text("", encoding="utf-8")
                (root / "scripts").mkdir(parents=True)
                for script in ("ci_suite.py", "ci_process.py", "run-ci-command.py", "run-ci-suite.py"):
                    (root / "scripts" / script).write_text("", encoding="utf-8")
                suffix = ".exe" if os.name == "nt" else ""
                for rel in (
                    f"target/debug/teshi{suffix}",
                    f"crates/teshi-tui-runner/target/debug/teshi-tui-runner{suffix}",
                    f"crates/teshi-tui-runner/target/debug/teshi-directory-feature-runner{suffix}",
                    f"crates/teshi-tui-runner/target/debug/deps/one{suffix}",
                ):
                    target = root / rel
                    target.parent.mkdir(parents=True, exist_ok=True)
                    target.write_bytes(b"bin")
                commands = []

                def run(command, artifacts, label, timeout, serial_libtest=False):
                    commands.append((label, command))
                    artifacts.mkdir(parents=True, exist_ok=True)
                    if label == "runner-build":
                        record = dict(
                            reason="compiler-artifact",
                            profile=dict(test=True),
                            target=dict(name="one", kind=["test"]),
                            executable=str(root / f"crates/teshi-tui-runner/target/debug/deps/one{suffix}"),
                        )
                        (artifacts / "output.log").write_text(json.dumps(record) + "\n", encoding="utf-8")
                    elif label == "vt-build" and os.name == "nt":
                        # prepare reads the Windows VT fixture artifact from
                        # vt-build/output.log and hashes its executable.
                        vt_binary = root / f"target/debug/teshi_tui_fixture{suffix}"
                        vt_binary.parent.mkdir(parents=True, exist_ok=True)
                        vt_binary.write_bytes(b"bin")
                        record = dict(
                            reason="compiler-artifact",
                            profile=dict(test=True),
                            target=dict(name="teshi_tui", kind=["lib"]),
                            executable=str(vt_binary),
                        )
                        (artifacts / "output.log").write_text(json.dumps(record) + "\n", encoding="utf-8")
                    elif label == "doc-inventory":
                        (artifacts / "output.log").write_text(doc_output, encoding="utf-8")
                    elif label == "doctests":
                        suite.write(artifacts / "timings.json", dict(tests=[dict(name="src/lib.rs - renders (line 10)", result="ok")]))
                    return 0

                with patch.object(suite, "ROOT", root), \
                        patch.object(suite, "ownership", return_value=dict(one="terminal-a")), \
                        patch.object(suite, "identity", return_value=identity), \
                        patch.object(suite, "manual_tests", return_value={}), \
                        patch.object(suite, "listed_tests", side_effect=[["one_test"], []]), \
                        patch.object(suite.subprocess, "check_output", return_value=b"[]"), \
                        patch.object(suite.command_runner, "run", side_effect=run):
                    inventory = suite.prepare(root / "artifacts")
                doc_list_cmd = next(cmd for lbl, cmd in commands if lbl == "doc-inventory")
                self.assertNotIn("--no-run", doc_list_cmd)
                self.assertIn("--list", doc_list_cmd)
                doctest_cmds = [cmd for lbl, cmd in commands if lbl == "doctests"]
                if expect_doctest_run:
                    self.assertEqual(len(doctest_cmds), 1)
                    self.assertEqual(inventory["doc_tests"], ["src/lib.rs - renders (line 10)"])
                    self.assertEqual(inventory["doc_observations"], [dict(name="src/lib.rs - renders (line 10)", result="ok")])
                else:
                    self.assertEqual(doctest_cmds, [])
                    self.assertEqual(inventory["doc_tests"], [])
                    self.assertEqual(inventory["doc_observations"], [])

    def test_current_modules_have_exactly_one_owner(self):
        self.assertEqual(len(suite.ownership()), len(list((suite.ROOT / "crates/teshi-tui-runner/tests").glob("*.rs"))))

    def test_new_missing_duplicate_and_unknown_modules_are_rejected(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            modules = root / "crates/teshi-tui-runner/tests"
            modules.mkdir(parents=True)
            for module in ("one", "two"):
                (modules / f"{module}.rs").touch()
            spec = dict(shards={"terminal-self": ["one"], "terminal-a": ["two"]})
            self.assertEqual(suite.ownership(root, spec)["one"], "terminal-self")
            for a, b in (([], ["two"]), (["one"], ["one", "two"]), (["one", "extra"], ["two"])):
                with self.subTest(a=a, b=b), self.assertRaises(ValueError):
                    suite.ownership(root, dict(shards={"terminal-a": a, "terminal-b": b}))
            with self.assertRaises(ValueError):
                suite.ownership(root, dict(shards={"backend": ["one"], "terminal-a": ["two"]}))
            with self.assertRaises(ValueError):
                suite.ownership(root, dict(shards={"ci": ["one"], "terminal-a": ["two"]}))
            with self.assertRaises(ValueError):
                suite.ownership(root, dict(shards={}))

    def test_configured_shards_are_read_from_the_partition_spec(self):
        names = suite.terminal_shard_names()
        self.assertEqual(names, ["terminal-self", "terminal-a", "terminal-b", "terminal-c"])
        self.assertEqual(suite.required_shards(), ("backend", "directory", *names))

    def test_ignored_tests_must_actually_run_in_their_shard(self):
        target = dict(id="test:fixture", tests=[dict(name="normal", ignored=False), dict(name="acceptance", ignored=True)])
        suite.assert_observed(target, [dict(name="normal", result="ok"), dict(name="acceptance", result="ignored, requires TUI")], "backend")
        suite.assert_observed(target, [dict(name="acceptance", result="ok")], "terminal-a")
        for observations in ([], [dict(name="acceptance", result="ignored")],
                             [dict(name="acceptance", result="ok")] * 2,
                             [dict(name="normal", result="ok")]):
            with self.subTest(observations=observations), self.assertRaises(ValueError):
                suite.assert_observed(target, observations, "terminal-a")

    def test_manual_external_acceptance_is_explicitly_deferred_and_never_counted_as_a_pass(self):
        target = dict(id="test:fixture", owner="terminal-a", tests=[dict(name="required", ignored=True), dict(name="external", ignored=True)])
        policy = {"test:fixture::external": "authenticated external provider"}
        with patch.object(suite, "manual_tests", return_value=policy):
            suite.assert_observed(target, [dict(name="required", result="ok")], "terminal-a")
            with self.assertRaises(ValueError):
                suite.assert_observed(target, [dict(name="required", result="ok"), dict(name="external", result="ok")], "terminal-a")
            deferred = suite.deferred_tests(dict(targets=[target]), "terminal-a")
            self.assertEqual(deferred, [dict(binary="test:fixture", name="external", status="not-run", reason="authenticated external provider")])


class EvidenceFixture(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.plan = [dict(scenario="outline", line_number=3, variants=[
            dict(attempt=i, example={"value": text}, steps=[dict(line=2, text="background"), dict(line=4, text=f"check {text}")])
            for i, text in ((1, "first"), (2, "second"))])]
        self.directory = self.root / "directory/directory"
        self.directory.mkdir(parents=True)
        suite.write(self.directory / "request.json", dict(cases=[dict(id="f0:s0", scenario="outline", line_number=3)]))
        captures = self.directory / "captures"
        captures.mkdir()
        self.events = []
        for variant in self.plan[0]["variants"]:
            for step in variant["steps"]:
                common = dict(case_id="f0:s0", step_id=str(step["line"]), attempt=variant["attempt"])
                self.events.append(dict(common, type="start_step", text=step["text"], example=variant["example"]))
                self.events.append(dict(common, type="end_step", status="passed"))
                stem = f"{variant['attempt']}-{step['line']}"
                files = dict(screenshot_file=f"{stem}.png", svg_file=f"{stem}.svg", text_file=f"{stem}.txt")
                (captures / files["screenshot_file"]).write_bytes((suite.ROOT / "crates/teshi-ui/tests/fixtures/replay-first.png").read_bytes())
                (captures / files["svg_file"]).write_text('<svg xmlns="http://www.w3.org/2000/svg"></svg>')
                (captures / files["text_file"]).write_text("viewport")
                self.events.append(dict(common, type="step_screenshot", step_line=step["line"], status="passed", capture_status="available", **files))
        self.events.append(dict(type="end_run", examples_passed=2, examples_failed=0, passed=1, failed=0))
        self.save_events()
        self.rows = [dict(case_id="f0:s0", attempt=v["attempt"], example=v["example"], status="passed") for v in self.plan[0]["variants"]]
        suite.write(self.directory / "timing-summary.json", self.rows)
        suite.write(self.directory / "report.json", dict(status="passed", summary=dict(passed=1, total=1)))
        self.identity = dict(source_sha="a" * 40, platform=sys.platform, partition_sha256="partition")
        self.target = dict(id="test:fixture", owner="terminal-a", tests=[dict(name="normal", ignored=False), dict(name="acceptance", ignored=True)])
        self.inventory = dict(**self.identity, targets=[self.target], directory_plan=self.plan, doc_tests=[])
        for shard in suite.required_shards():
            targets = []
            if shard in ("backend", "terminal-a"):
                tests = [dict(name="acceptance", result="ignored" if shard == "backend" else "ok")]
                if shard == "backend":
                    tests.append(dict(name="normal", result="ok"))
                targets.append(dict(id="test:fixture", tests=tests, command_status=0))
            suite.write(self.root / shard / "execution.json", dict(**self.identity, shard=shard, status="passed", targets=targets, doctests=[], inventory_sha256=suite.inventory_digest(self.inventory)))

    def save_events(self):
        (self.directory / "binding-events.ndjson").write_text("\n".join(json.dumps(event) for event in self.events), encoding="utf-8")

    def test_gate_accepts_complete_platform_evidence(self):
        with patch.object(suite, "identity", return_value=self.identity):
            suite.gate(self.inventory, self.root)

    def test_gate_rejects_missing_skipped_failed_or_wrong_sha_shards(self):
        path = self.root / "terminal-b/execution.json"
        original = suite.read(path)
        for change in (dict(status="skipped"), dict(status="failed"), dict(source_sha="b" * 40), dict(platform="other"), dict(inventory_sha256="stale inventory")):
            suite.write(path, dict(original, **change))
            with self.subTest(change=change), patch.object(suite, "identity", return_value=self.identity), self.assertRaises(ValueError):
                suite.gate(self.inventory, self.root)
        path.unlink()
        with patch.object(suite, "identity", return_value=self.identity), self.assertRaises(FileNotFoundError):
            suite.gate(self.inventory, self.root)

    def test_gate_rejects_a_missing_runtime_test_even_when_command_succeeded(self):
        path = self.root / "terminal-a/execution.json"
        result = suite.read(path)
        result["targets"][0]["tests"].clear()
        suite.write(path, result)
        with patch.object(suite, "identity", return_value=self.identity), self.assertRaises(ValueError):
            suite.gate(self.inventory, self.root)

    def test_directory_missing_duplicate_and_failed_steps_cannot_pass(self):
        original = deepcopy(self.events)
        for change in ("missing", "duplicate", "failed", "substitution"):
            self.events = deepcopy(original)
            if change == "missing":
                self.events.pop(1)
            elif change == "duplicate":
                self.events.insert(0, self.events[0])
            elif change == "failed":
                self.events[1]["status"] = "failed"
            else:
                self.events[0]["text"] = "cached result"
            self.save_events()
            with self.subTest(change=change), self.assertRaises(ValueError):
                suite.verify_directory(self.plan, self.directory)

    def test_missing_example_result_and_fake_capture_files_cannot_pass(self):
        suite.write(self.directory / "timing-summary.json", self.rows[:1])
        with self.assertRaises(ValueError):
            suite.verify_directory(self.plan, self.directory)
        suite.write(self.directory / "timing-summary.json", self.rows)
        image = next((self.directory / "captures").glob("*.png"))
        image.write_text("not an image")
        with self.assertRaises(ValueError):
            suite.verify_directory(self.plan, self.directory)


class PreparationCacheTests(unittest.TestCase):
    def test_archive_cannot_escape_the_checkout_or_restore_links(self):
        for unsafe in ("path", "link"):
            with self.subTest(unsafe=unsafe), tempfile.TemporaryDirectory() as name:
                base = Path(name)
                root = base / "checkout"
                root.mkdir()
                archive_path = base / "bundle.tar.gz"
                member_name = "../outside" if unsafe == "path" else "target/debug/link"
                with tarfile.open(archive_path, "w:gz") as archive:
                    member = tarfile.TarInfo(member_name)
                    if unsafe == "link":
                        member.type = tarfile.SYMTYPE
                        member.linkname = "../../outside"
                    archive.addfile(member, io.BytesIO(b""))
                identity = dict(source_sha="a", platform=sys.platform, partition_sha256="b")
                inventory = dict(**identity, build_root=str(root), files={member_name: hashlib.sha256(b"").hexdigest()})
                with patch.object(suite, "ROOT", root), patch.object(suite, "identity", return_value=identity), self.assertRaises(ValueError):
                    suite.unpack(inventory, archive_path)
                self.assertFalse((base / "outside").exists())

    def test_archive_is_verified_before_overwriting_a_compiled_artifact(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            binary = root / "target/debug/fixture"
            binary.parent.mkdir(parents=True)
            binary.write_bytes(b"original")
            archive_path = root / "binaries.tar.gz"
            data = b"corrupted artifact"
            with tarfile.open(archive_path, "w:gz") as archive:
                member = tarfile.TarInfo("target/debug/fixture")
                member.size = len(data)
                archive.addfile(member, io.BytesIO(data))
            identity = dict(source_sha="a", platform=sys.platform, partition_sha256="b")
            inventory = dict(**identity, build_root=str(root), files={"target/debug/fixture": hashlib.sha256(b"expected").hexdigest()})
            with patch.object(suite, "ROOT", root), patch.object(suite, "identity", return_value=identity), self.assertRaises(ValueError):
                suite.unpack(inventory, archive_path)
            self.assertEqual(binary.read_bytes(), b"original")

    def test_binary_hash_cache_invalidates_changed_input_and_uses_bounded_entries(self):
        from test_ci_process import bindings
        with tempfile.TemporaryDirectory() as name:
            path = Path(name) / "executable"
            path.write_bytes(b"first")
            first = bindings.binary_identity(path)
            with patch.object(bindings.hashlib, "sha256", side_effect=AssertionError("rehashed unchanged executable")):
                self.assertEqual(bindings.binary_identity(path), first)
            path.write_bytes(b"different input")
            self.assertNotEqual(bindings.binary_identity(path), first)
            self.assertEqual(len(bindings._BINARY_IDENTITIES), 1)


class WorkflowContractTests(unittest.TestCase):
    def workflow(self):
        return (suite.ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")

    def job(self, name):
        text = self.workflow()
        start = text.index(f"\n  {name}:")
        following = []
        for job in ("quality", "tui-build", "tui-shards", "tui-tests", "desktop"):
            index = text.find(f"\n  {job}:", start + 1)
            if index != -1:
                following.append(index)
        end = min(following) if following else len(text)
        return text[start:end]

    def test_workflow_terminal_matrix_matches_partition_spec(self):
        match = re.search(r"shard:\s*\[([^\]]+)\]", self.job("tui-shards"))
        self.assertIsNotNone(match)
        listed = [item.strip() for item in match.group(1).split(",")]
        self.assertEqual(listed, ["directory", "backend", *suite.terminal_shard_names()])

    def test_required_check_name_stays_stable(self):
        self.assertIn("name: Terminal interface tests (${{ matrix.os }})", self.job("tui-tests"))

    def test_required_queue_checks_still_run_when_pr_ci_is_reused(self):
        for name in ("quality", "tui-tests", "desktop"):
            with self.subTest(job=name):
                job = self.job(name)
                self.assertIn("github.event_name != 'push' || needs.reuse.outputs.reused != 'true'", job)
                steps = re.split(r"(?m)^      - ", job.split("    steps:\n", 1)[1])[1:]
                self.assertIn("if: env.REUSED == 'true'", steps[0])
                for step in steps[1:]:
                    self.assertIn("if: env.REUSED != 'true'", step)

    def test_queue_reuse_requires_uploaded_evidence_for_nightly(self):
        job = self.job("reuse")
        self.assertIn("if: github.event_name == 'push' || github.event_name == 'merge_group'", job)
        self.assertIn("name: tested-tree-${{ steps.gate.outputs.tree }}", job)
        self.assertIn("github.event_name == 'push' || steps.queue-marker.outcome == 'success'", job)
        self.assertIn("reused: ${{ steps.verdict.outputs.reused }}", job)

    def test_tui_build_is_compile_and_pack_only(self):
        job = self.job("tui-build")
        self.assertNotIn("run-ci-suite.py backend", job)
        self.assertNotIn("cargo clippy --manifest-path crates/teshi-tui-runner", job)
        self.assertIn("run-ci-suite.py prepare", job)
        self.assertIn("run-ci-suite.py pack", job)

    def test_quality_lints_the_isolated_terminal_runner(self):
        job = self.job("quality")
        self.assertIn("cargo fmt --manifest-path crates/teshi-tui-runner/Cargo.toml --check", job)
        self.assertIn("cargo clippy --manifest-path crates/teshi-tui-runner/Cargo.toml --locked --all-targets -- -D warnings", job)

    def test_platform_gate_downloads_every_required_shard(self):
        job = self.job("tui-tests")
        for shard in suite.required_shards():
            self.assertIn(f"name: terminal-{shard}-${{{{ matrix.os }}}}", job)
            self.assertIn(f"path: ${{{{ runner.temp }}}}/teshi-ci/{shard}", job)

    def test_ci_debuginfo_is_reduced_without_changing_workspace_profiles(self):
        self.assertIn("CARGO_PROFILE_DEV_DEBUG: line-tables-only", self.job("quality"))
        self.assertIn("CARGO_PROFILE_DEV_DEBUG: line-tables-only", self.job("tui-build"))
        self.assertIn('CARGO_PROFILE_DEV_DEBUG: "0"', self.job("desktop"))
        cargo_toml = (suite.ROOT / "Cargo.toml").read_text(encoding="utf-8")
        self.assertNotRegex(cargo_toml, r"(?m)^\[profile\.dev\]$")
        self.assertNotIn("CARGO_PROFILE_DEV_DEBUG", cargo_toml)

    def test_linux_display_is_only_installed_for_terminal_shards(self):
        job = self.job("tui-shards")
        self.assertIn("startsWith(matrix.shard, 'terminal-')", job)
        self.assertNotIn("matrix.shard != 'directory'", job)
        self.assertIn("needs.tui-build.result == 'success'", job)
        self.assertIn('CI_EXPECT_TIMEOUT: "15000"', job)
        self.assertIn('TESHI_CI_TEST_RETRIES: "2"', job)

    def test_run_ci_suite_exposes_configured_terminal_shards(self):
        result = subprocess.run(
            [sys.executable, str(suite.ROOT / "scripts/run-ci-suite.py"), "-h"],
            check=True,
            capture_output=True,
            text=True,
        )
        for name in suite.required_shards():
            self.assertIn(name, result.stdout)


if __name__ == "__main__":
    unittest.main()
