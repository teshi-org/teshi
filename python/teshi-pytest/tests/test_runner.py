"""Exercise the installed adapter in fresh pytest sessions, including real workers."""

import json
import os
import subprocess
import sys
from collections import Counter
from pathlib import Path

import pytest


def run(root, names, *args, expected=0):
    request = {
        "command": "run",
        "protocol_version": 1,
        "meta": {"project_root": str(root)},
        "cases": [
            {
                "id": f"opaque/{i}",
                "feature_path": str(root / "suite.feature"),
                "scenario": name,
            }
            for i, name in enumerate(names)
        ],
    }
    child = subprocess.run(
        [sys.executable, "-m", "teshi_pytest", *args],
        cwd=root,
        check=False,
        input=json.dumps(request) + "\n",
        text=True,
        capture_output=True,
        timeout=45,
    )
    assert child.returncode == expected, (child.stdout, child.stderr)
    assert "private-value" not in child.stdout + child.stderr
    events = [json.loads(line) for line in child.stdout.splitlines()]
    assert events[0] == {
        "type": "start_run",
        "total": len(names),
        "protocol_version": 1,
        "capabilities": ["steps"],
    }
    assert events[-1]["type"] == "end_run"
    outcomes = [e for e in events if e["type"].startswith("case_")]
    assert Counter(e["case_id"] for e in outcomes) == Counter(
        c["id"] for c in request["cases"]
    )
    return events


@pytest.mark.parametrize("args", [[], ["-n", "2"]])
def test_selected_cases_and_phase_outcomes(tmp_path, args):
    (tmp_path / "test_sample.py").write_text("""
import os
import pytest
from pathlib import Path

@pytest.fixture(scope="session")
def token():
    with open(f"login-{os.getpid()}", "a") as out:
        out.write("once")
    return True

@pytest.fixture
def broken():
    yield
    raise RuntimeError("private-value")

@pytest.mark.teshi("suite.feature", "ok")
def test_ok(token):
    os.write(1, b'{"type":"end_run","private-value":true}\\n')
    assert token

@pytest.mark.teshi("suite.feature", "rows")
@pytest.mark.parametrize("value", [1, 2])
def test_rows(value, token):
    assert value == 2, "private-value"

@pytest.mark.teshi("suite.feature", "skip")
def test_skip(token):
    pytest.skip("private-value")

@pytest.mark.teshi("suite.feature", "cleanup")
def test_cleanup(token, broken):
    pass

@pytest.mark.teshi("other.feature", "ok")
def test_unselected():
    Path("unselected").touch()
""")
    events = run(
        tmp_path, ["ok", "rows", "skip", "cleanup", "missing"], *args, expected=1
    )
    assert not (tmp_path / "unselected").exists()
    assert events[-1] == {
        "type": "end_run",
        "passed": 1,
        "failed": 3,
        "skipped": 1,
        "blocked": 0,
    }
    errors = {
        e["case_id"]: e["error"]["message"]
        for e in events
        if e["type"] == "case_failed"
    }
    assert "AssertionError" in errors["opaque/1"]
    assert "teardown" in errors["opaque/3"]
    assert "opaque/4" in errors
    logins = list(tmp_path.glob("login-*"))
    assert len(logins) == (2 if args else 1)
    assert all(file.read_text() == "once" for file in logins)


def test_first_failure_survives_teardown_and_replayed_report(tmp_path):
    (tmp_path / "conftest.py").write_text("""
import pytest

@pytest.hookimpl(wrapper=True, tryfirst=True)
def pytest_runtest_makereport(item, call):
    report = yield
    if report.when == "teardown":
        assert hasattr(report, "teshi")
        item.ihook.pytest_runtest_logreport(report=report)
    return report
""")
    (tmp_path / "test_failures.py").write_text("""
import pytest

@pytest.fixture
def broken():
    yield
    raise RuntimeError("private-value")

@pytest.mark.teshi("suite.feature", "one")
def test_one(broken):
    assert False, "private-value"
""")
    events = run(tmp_path, ["one"], expected=1)
    assert events[-2]["error"]["message"] == (
        "pytest call failed (item 1/1) [AssertionError]"
    )


@pytest.mark.parametrize("args", [[], ["-n", "2"]])
def test_late_collection_changes_keep_original_bindings(tmp_path, args):
    (tmp_path / "conftest.py").write_text("""
import pytest

def pytest_deselected(items):
    assert items

@pytest.hookimpl(trylast=True)
def pytest_collection_modifyitems(items):
    item = items[0]
    if hasattr(item, "_nodeid"):
        item._nodeid += "[renamed]"
    else:
        item._id = item.parent.id.child("test_renamed")
    items.insert(0, pytest.Function.from_parent(
        item.parent, name="test_extra", callobj=lambda: None
    ))
""")
    (tmp_path / "test_one.py").write_text("""
import pytest

@pytest.mark.teshi("suite.feature", "one")
def test_one():
    pass
""")
    events = run(tmp_path, ["one"], *args)
    assert events[-1]["passed"] == 1


@pytest.mark.parametrize("args", [[], ["-n", "2"]])
def test_bdd_skipped_steps(tmp_path, args):
    (tmp_path / "suite.feature").write_text("""Feature: checkout
  Scenario: skip
    Given skipped
  Scenario: xfail
    Given expected failure
""")
    (tmp_path / "test_bdd.py").write_text("""
import pytest
from pytest_bdd import given, scenarios
scenarios("suite.feature")

@given("skipped")
def skipped():
    pytest.skip("private-value")

@given("expected failure")
def expected_failure():
    pytest.xfail("private-value")
""")
    events = run(tmp_path, ["skip", "xfail"], *args)
    assert events[-1]["skipped"] == 2
    for i in range(2):
        case = [e for e in events if e.get("case_id") == f"opaque/{i}"]
        assert case[-1]["type"] == "case_skipped"
        assert [e["status"] for e in case if e["type"] == "end_step"] == ["skipped"]


@pytest.mark.parametrize("args", [[], ["-n", "2"]])
def test_bdd_steps_and_outlines(tmp_path, args):
    (tmp_path / "suite.feature").write_text("""Feature: checkout
  Scenario: success
    Given a cart
    Then checkout works
  Scenario: failure
    Given a cart
    Then checkout fails
  Scenario: undefined
    Given an undefined step
  Scenario Outline: rows
    Given a cart
    Then checkout <result>
    Examples:
      | result |
      | works  |
      | fails  |
""")
    (tmp_path / "test_bdd.py").write_text("""
from pytest_bdd import given, then, scenarios
scenarios("suite.feature")

@given("a cart")
def cart():
    pass

@then("checkout works")
def works():
    pass

@then("checkout fails")
def fails():
    assert False
""")
    events = run(
        tmp_path, ["success", "failure", "undefined", "rows"], *args, expected=1
    )
    assert events[-1]["passed"] == 1
    assert events[-1]["failed"] == 3
    for i, length in enumerate([2, 2, 1, 4]):
        case = [e for e in events if e.get("case_id") == f"opaque/{i}"]
        assert case[0]["type"] == "start_case"
        assert case[-1]["type"] == ("case_failed" if i else "case_passed")
        starts = [e["step_id"] for e in case if e["type"] == "start_step"]
        ends = [e for e in case if e["type"] == "end_step"]
        assert len(set(starts)) == len(ends) == length
        assert sorted(starts) == sorted(e["step_id"] for e in ends)
        assert sum(e["status"] == "failed" for e in ends) == int(i != 0)


def test_parallel_replication_is_rejected_before_test_execution(tmp_path):
    (tmp_path / "test_marked.py").write_text("""
import pytest
from pathlib import Path

@pytest.mark.teshi("suite.feature", "one")
def test_one():
    Path("executed").touch()
""")
    events = run(tmp_path, ["one"], "-n", "2", "--dist=each", expected=1)
    assert not (tmp_path / "executed").exists()
    assert events[-1]["failed"] == 1


@pytest.mark.parametrize("option", ["--setup-only", "--setup-plan"])
def test_setup_modes_are_rejected_before_collection(tmp_path, option):
    (tmp_path / "test_setup.py").write_text("""
import pytest
from pathlib import Path
Path("collected").touch()

@pytest.mark.teshi("suite.feature", "one")
def test_one():
    assert False
""")
    events = run(tmp_path, ["one"], option, expected=1)
    assert not (tmp_path / "collected").exists()
    assert events[-1]["failed"] == 1
    assert option in events[-2]["error"]["message"]


def test_missing_call_and_setup_outcomes(tmp_path):
    (tmp_path / "conftest.py").write_text("""
def pytest_runtest_setup(item):
    # Simulate a plugin suppressing the call phase after configuration.
    item.config.option.setuponly = item.name == "test_missing"
""")
    (tmp_path / "test_setup.py").write_text("""
import pytest

@pytest.mark.teshi("suite.feature", "one")
def test_missing():
    assert False

@pytest.mark.teshi("suite.feature", "one")
def test_runs():
    pass

@pytest.mark.teshi("suite.feature", "skip")
@pytest.mark.skip(reason="private-value")
def test_skip():
    pass

@pytest.fixture
def broken():
    raise RuntimeError("private-value")

@pytest.mark.teshi("suite.feature", "error")
def test_error(broken):
    pass
""")
    events = run(tmp_path, ["one", "skip", "error"], expected=1)
    outcomes = {e["case_id"]: e for e in events if e["type"].startswith("case_")}
    assert "call" in outcomes["opaque/0"]["error"]["message"]
    assert outcomes["opaque/1"]["type"] == "case_skipped"
    assert "setup failed" in outcomes["opaque/2"]["error"]["message"]


@pytest.mark.parametrize("args", [[], ["-n", "2"]])
def test_filtered_outline_is_incomplete(tmp_path, monkeypatch, args):
    (tmp_path / "suite.feature").write_text("""Feature: checkout
  Scenario Outline: rows
    Given result <value>
    Examples:
      | value |
      | good  |
      | bad   |
""")
    (tmp_path / "test_rows.py").write_text("""
import pytest
from pytest_bdd import given, scenarios
scenarios("suite.feature")

@given("result good")
def good():
    pass

@given("result bad")
def bad():
    assert False

@pytest.mark.teshi("suite.feature", "other")
def test_good():
    pass
""")
    monkeypatch.setenv("PYTEST_ADDOPTS", "-k good")
    events = run(tmp_path, ["rows", "other"], *args, expected=1)
    assert [e["text"] for e in events if e["type"] == "start_step"] == ["result good"]
    (failure,) = [e for e in events if e["type"] == "case_failed"]
    assert failure["case_id"] == "opaque/0"
    assert "1/2" in failure["error"]["message"]
    assert events[-1]["passed"] == 1


def test_session_failure_preserves_passed_case(tmp_path):
    (tmp_path / "test_ok.py").write_text("""
import pytest

@pytest.mark.teshi("suite.feature", "one")
def test_ok():
    pass
""")
    (tmp_path / "test_broken.py").write_text('raise RuntimeError("private-value")')
    args = ["-n", "2", "--continue-on-collection-errors"]
    events = run(tmp_path, ["one"], *args, expected=1)
    assert events[-1]["passed"] == 1
    assert events[-1]["failed"] == 0
    assert events[-1]["status"] == "failed"

    if "TESHI_BIN" in os.environ:
        (tmp_path / "suite.feature").write_text(
            "Feature: X\n  Scenario: one\n    Given ok\n"
        )
        report, snapshot = run_cli(tmp_path, args, expected=1)
        assert report["status"] == "failed"
        assert report["cases"][0]["status"] == "passed"
        assert snapshot["test_status"] == snapshot["acceptance_status"] == "failed"


@pytest.mark.parametrize("workers", [1, 4])
def test_teshi_batch(tmp_path, workers):
    """Set TESHI_BIN to run the original 87-case workload through the native CLI."""
    if "TESHI_BIN" not in os.environ:
        pytest.skip("Set TESHI_BIN to the native CLI")
    for batch in range(3):
        lines = [f"Feature: batch {batch}"]
        for i in range(batch * 29, (batch + 1) * 29):
            lines.append(f"  Scenario: case {i}")
            keywords = ["Given", "When"] + ["And"] * (4 + (i < 26)) + ["Then"]
            lines.extend(f"    {kw} action {j}" for j, kw in enumerate(keywords))
        (tmp_path / f"batch{batch}.feature").write_text("\n".join(lines) + "\n")
    (tmp_path / "test_cases.py").write_text("""
import os, pytest, time
from pytest_bdd import scenarios, step, parsers
scenarios("batch0.feature", "batch1.feature", "batch2.feature")

@pytest.fixture(scope="session")
def login():
    with open(f"login-{os.getpid()}", "a") as out:
        out.write("once")
    return True

@step(parsers.parse("action {i}"))
def action(i, login):
    assert login
    if os.getenv("TESHI_STEP_DELAY"):
        time.sleep(float(os.environ["TESHI_STEP_DELAY"]))
""")
    args = ["-n", str(workers)] if workers > 1 else []
    report, snapshot = run_cli(tmp_path, args)
    assert report["summary"]["passed"] == 87
    assert sum(len(case["steps"]) for case in report["cases"]) == 635
    for case in report["cases"]:
        assert all(
            s["step_id"].startswith(case["case_id"] + ":L") and s["status"] == "passed"
            for s in case["steps"]
        )
    logins = list(tmp_path.glob("login-*"))
    assert len(logins) == workers
    assert all(file.read_text() == "once" for file in logins)
    assert snapshot["acceptance_status"] == "passed"
    assert snapshot["evidence"]["not_applicable"] == 635
    counts = Counter(e["type"] for e in snapshot["events"])
    assert counts["start_case"] == counts["case_passed"] == 87
    assert counts["start_step"] == counts["end_step"] == counts["planned_step"] == 635


def run_cli(tmp_path, args, expected=0):
    cli = Path(os.environ["TESHI_BIN"]).resolve()
    args = ["-m", "teshi_pytest", *args]
    (tmp_path / "teshi.toml").write_text(f"""[[runners]]
name = "pytest"
cmd = {json.dumps(sys.executable)}
args = {json.dumps(args)}
cwd = "."
[runners.match]
paths = ["**/*.feature"]
""")
    result = subprocess.run(
        [cli, "run", ".", "--report", "results.json"],
        cwd=tmp_path,
        check=False,
        capture_output=True,
        text=True,
        timeout=60 + 635 * float(os.getenv("TESHI_STEP_DELAY", "0")),
    )
    assert result.returncode == expected, (result.stdout[-800:], result.stderr)
    report = json.loads((tmp_path / "results.json").read_text())
    (manifest,) = (tmp_path / ".teshi/runs").glob("*/run.json")
    return report, json.loads(manifest.read_text())
