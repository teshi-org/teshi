"""Minimal external v1 runner using only Python's standard library."""

import json
from pathlib import Path
import subprocess
import sys
import time


def emit(event_type, **fields):
    print(json.dumps({"type": event_type, **fields}), flush=True)


def run(case, directory):
    case_id = case["id"]
    text = "the command returns three records"
    command = {"case_id": case_id, "step_id": f"{case_id}:L5"}
    step = {"case_id": case_id, "step_id": f"{case_id}:L6"}
    emit("start_case", case_id=case_id, name=case["scenario"], feature=case["feature_path"])
    emit("start_step", case_id=case_id, step_id=f"{case_id}:L4", text="an isolated Python interpreter")
    emit("end_step", case_id=case_id, step_id=f"{case_id}:L4", status="passed")
    emit("start_step", **command, text="I collect records")
    # Only run this fixed, public fixture. Never interpolate a feature into a shell.
    code = "import json; print(json.dumps({'records': [2, 3, 5]}))"
    start = time.monotonic()
    child = subprocess.run([sys.executable, "-I", "-"], input=code, capture_output=True,
                           text=True, timeout=10, check=False)
    elapsed = round((time.monotonic() - start) * 1000)
    payload = directory / "payloads" / "records.json"
    payload.parent.mkdir(exist_ok=True)
    payload.write_text(child.stdout, encoding="utf-8")
    emit("evidence", **command, id="command", kind="cli", title="Collect records",
         status="passed" if child.returncode == 0 else "failed", duration_ms=elapsed,
         redacted=True, sections=[
             {"title": "Command", "format": "code", "data": "python -I -"},
             {"title": "Output", "format": "json", "source": {
                 "type": "file", "path": "payloads/records.json", "size_bytes": payload.stat().st_size}},
             {"title": "Stderr", "format": "text", "data": child.stderr},
             {"title": "Source", "format": "code", "data": code},
             {"title": "Process", "format": "key_value", "data": {"exit": child.returncode}},
         ])
    emit("end_step", **command, status="passed" if child.returncode == 0 else "failed")
    emit("start_step", **step, text=text)
    count = len(json.loads(child.stdout)["records"]) if child.returncode == 0 else 0
    emit("metric", **step, name="Records", value=count, expected="3", passed=count == 3)
    passed = child.returncode == 0 and count == 3
    status = "passed" if passed else "failed"
    emit("evidence", **step, id="check", parent_id="command", kind="validation", title="Check result",
         status=status, redacted=True, sections=[
             {"title": "Checks", "format": "assertions", "data": [
                 {"name": "Record count", "expected": 3, "actual": count, "passed": count == 3},
                 {"name": "Exit code", "expected": 0, "actual": child.returncode,
                  "passed": child.returncode == 0}]},
             {"title": "Elapsed", "format": "metric",
              "data": {"name": "Runtime", "value": elapsed, "unit": "ms"}},
         ])
    emit("end_step", **step, status=status)
    if passed:
        emit("case_passed", case_id=case_id, duration_ms=elapsed)
    else:
        emit("case_failed", case_id=case_id, error={"message": "Invalid command output"})
    return passed


if __name__ == "__main__":
    request = json.loads(sys.stdin.readline())
    root = Path(request["meta"]["evidence_run_directory"])
    cases = request["cases"]
    emit("start_run", protocol_version=1, total=len(cases), capabilities=["steps", "metrics", "evidence"])
    passed = sum(run(case, root) for case in cases)
    emit("end_run", passed=passed, failed=len(cases) - passed, skipped=0)
