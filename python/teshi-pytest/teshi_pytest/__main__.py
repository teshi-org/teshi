"""Read one v1 request and publish case results after pytest teardown."""

import json
import os
import sys
from collections import Counter
from dataclasses import dataclass, field

import pytest

from .plugin import Selection


@dataclass
class Case:
    name: str
    started: bool = False
    first_phase: float | None = None
    last_phase: float = 0.0
    expected: int = 0
    outcomes: set[int] = field(default_factory=set)
    completed: set[int] = field(default_factory=set)
    failure: str | None = None
    skipped: bool = False
    result: str | None = None


class Runner:
    def __init__(self, request, output):
        self.request = request
        self.cases = {c["id"]: Case(c["scenario"]) for c in request["cases"]}
        self.output = output
        self.usage_error = None

    def send(self, kind, **fields):
        print(json.dumps(dict(type=kind, **fields)), file=self.output, flush=True)

    def pytest_configure(self, config):
        if config.getoption("setuponly", False) or config.getoption("setupplan", False):
            self.usage_error = (
                "Teshi cannot run tests with --setup-only or --setup-plan"
            )
        elif config.getoption("dist", default="no") == "each":
            self.usage_error = (
                "Teshi requires a scheduler that runs each pytest item once"
            )
        if self.usage_error:
            raise pytest.UsageError(self.usage_error)
        config.pluginmanager.register(Selection(self.request, self.event))

    @pytest.hookimpl(optionalhook=True)
    def pytest_configure_node(self, node):
        node.workerinput["teshi"] = self.request

    def event(self, case_id, kind, **fields):
        case = self.cases[case_id]
        if not case.started:
            case.started = True
            self.send("start_case", case_id=case_id, name=case.name)
        if kind != "start_case":
            self.send(kind, case_id=case_id, **fields)

    def pytest_runtest_logreport(self, report):
        if not hasattr(report, "teshi"):
            return
        case_id, index, count, events, error = report.teshi
        case = self.cases[case_id]
        if case.result is not None or index in case.completed:
            return
        case.expected = count
        # Include fixture setup and teardown even when worker reports arrive late.
        case.first_phase = min(case.first_phase or report.start, report.start)
        case.last_phase = max(case.last_phase, report.stop)
        self.event(case_id, "start_case")
        for kind, fields in events:
            self.event(case_id, kind, **fields)
        if report.failed and case.failure is None:
            # Do not persist captured output, traceback locals or fixture values.
            case.failure = f"pytest {report.when} failed (item {index}/{count})"
            if error:
                case.failure += f" [{error}]"
        case.skipped |= report.skipped
        # A failed or skipped setup legitimately prevents the call phase.
        if report.when == "call" or (
            report.when == "setup" and (report.failed or report.skipped)
        ):
            case.outcomes.add(index)
        if report.when == "teardown":
            if index not in case.outcomes and not case.failure:
                case.failure = f"Missing pytest call report (item {index}/{count})"
            case.completed.add(index)
            if len(case.completed) == count:
                self.finish(case_id)

    def finish(self, case_id):
        case = self.cases[case_id]
        elapsed = (
            round(1000 * (case.last_phase - case.first_phase))
            if case.first_phase
            else 0
        )
        if case.failure:
            case.result = "failed"
            self.send(
                "case_failed",
                case_id=case_id,
                duration_ms=elapsed,
                error={"message": case.failure},
            )
        elif case.skipped:
            case.result = "skipped"
            self.send(
                "case_skipped", case_id=case_id, reason="pytest skipped or xfailed"
            )
        else:
            case.result = "passed"
            self.send("case_passed", case_id=case_id, duration_ms=elapsed)

    def run(self):
        self.send(
            "start_run",
            protocol_version=1,
            total=len(self.cases),
            capabilities=["steps"],
        )
        status = pytest.main(
            ["-p", "teshi_pytest.plugin", *sys.argv[1:]], plugins=[self]
        )
        for case_id, case in self.cases.items():
            if case.result is None:
                if case.expected:
                    case.failure = case.failure or (
                        f"Incomplete pytest case ({len(case.completed)}/{case.expected} "
                        "items completed)"
                    )
                elif self.usage_error:
                    case.failure = self.usage_error
                elif status in (0, pytest.ExitCode.NO_TESTS_COLLECTED):
                    case.failure = "No matching pytest item"
                else:
                    reason = getattr(status, "name", "unknown status")
                    case.failure = (
                        f"pytest did not complete ({reason}, exit {int(status)})"
                    )
                self.finish(case_id)
        totals = Counter(c.result for c in self.cases.values())
        # Collection and session errors can fail pytest after every case passed.
        # Replay otherwise infers success from the case counts alone.
        session_failure = status != pytest.ExitCode.OK and not totals["failed"]
        self.send(
            "end_run",
            passed=totals["passed"],
            failed=totals["failed"],
            skipped=totals["skipped"],
            blocked=0,
            **({"status": "failed"} if session_failure else {}),
        )
        return int(bool(status or totals["failed"]))


def main():
    request = json.loads(sys.stdin.buffer.readline())
    if request.get("command") != "run" or request.get("protocol_version") != 1:
        raise SystemExit("Expected a Teshi protocol v1 run request")
    # Separate the protocol descriptor before pytest installs fd capture. Even
    # a test writing raw JSON to fd 1 must not be able to mimic runner events.
    with (
        os.fdopen(os.dup(1), "w", encoding="utf-8") as output,
        open(os.devnull, "w") as sink,
    ):
        os.dup2(sink.fileno(), 1)
        os.dup2(sink.fileno(), 2)
        return Runner(request, output).run()


if __name__ == "__main__":
    sys.exit(main())
