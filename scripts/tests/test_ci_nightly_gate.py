"""Offline regressions for CI evidence used by merge queue and Nightly."""

import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import nightly_ci_gate as gate

REPO = "teshi-org/teshi"
SHA = "c" * 40
TREE = "e" * 40
PR_HEAD = "a" * 40
RUNS = f"repos/{REPO}/actions/workflows/ci.yml/runs"
PUSH_RUNS = f"{RUNS}?head_sha={SHA}&per_page=100"
PULLS = f"repos/{REPO}/commits/{SHA}/pulls"
PR_RUNS = f"{RUNS}?event=pull_request&head_sha={PR_HEAD}&per_page=100"
ARTIFACTS = f"repos/{REPO}/actions/runs/7/artifacts?name=tested-tree-{TREE}"
MERGE_GROUP_ARTIFACTS = f"repos/{REPO}/actions/runs/9/artifacts?name=tested-tree-{TREE}"
BASE = "b" * 40
QUEUE_PULL = f"repos/{REPO}/pulls/36"
PR_MARKER = f"tested-pr-36-{BASE}-{TREE}-attempt-1"
PR_ARTIFACTS = f"repos/{REPO}/actions/runs/7/artifacts?name={PR_MARKER}"
PR_JOBS = f"repos/{REPO}/actions/runs/7/attempts/1/jobs?per_page=100"
CHECKS = (
    "Quality gates",
    "Terminal interface tests (ubuntu-latest)",
    "Terminal interface tests (windows-latest)",
    "teshi-desktop build (GPUI)",
)


def run(head_sha=SHA, status="completed", conclusion="success", repo=REPO, run_id=7, event=None):
    return {
        "id": run_id,
        "head_sha": head_sha,
        "status": status,
        "conclusion": conclusion,
        "head_repository": {"full_name": repo},
        "event": event,
    }


def pull(base="main", merged=True, repo=REPO):
    return {
        "number": 36,
        "base": {"ref": base},
        "merged_at": "2026-11-11T08:53:30Z" if merged else None,
        "head": {"sha": PR_HEAD, "repo": {"full_name": repo} if repo else None},
    }


def fake_fetch(responses):
    calls = []

    def fetch(path):
        calls.append(path)
        if path not in responses:
            raise AssertionError(f"unexpected API request: {path}")
        return responses[path]

    return fetch, calls


def pr_responses(pulls=None, pr_runs=None, marker_tree=TREE, push_runs=()):
    return {
        PUSH_RUNS: {"workflow_runs": list(push_runs)},
        PULLS: [pull()] if pulls is None else pulls,
        PR_RUNS: {"workflow_runs": [run(PR_HEAD)] if pr_runs is None else pr_runs},
        ARTIFACTS: {"artifacts": [{"name": f"tested-tree-{marker_tree}"}] if marker_tree else []},
    }


class NightlyCiGateTest(unittest.TestCase):
    def test_green_push_run_for_exact_commit_publishes_without_pr_lookup(self):
        fetch, calls = fake_fetch({PUSH_RUNS: {"workflow_runs": [run()]}})
        self.assertEqual(gate.decide(fetch, REPO, SHA, TREE), "success:push")
        self.assertEqual(calls, [PUSH_RUNS], "exact-SHA success must not query pull requests")

    def test_pr_run_gate_cases(self):
        cases = [
            ("identical tree from merged PR", pr_responses(), "success:pull-request #36 run 7"),
            ("PR tested against an older main", pr_responses(marker_tree="f" * 40), "missing"),
            ("PR run without a marker", pr_responses(marker_tree=None), "missing"),
            ("failed PR run", pr_responses(pr_runs=[run(PR_HEAD, conclusion="failure")]), "missing"),
            ("pending PR run", pr_responses(pr_runs=[run(PR_HEAD, status="in_progress", conclusion=None)]), "missing"),
            ("PR run for another head", pr_responses(pr_runs=[run("b" * 40)]), "missing"),
            ("PR run from a fork repository", pr_responses(pr_runs=[run(PR_HEAD, repo="someone/teshi")]), "missing"),
            ("fork pull request", pr_responses(pulls=[pull(repo="someone/teshi")]), "missing"),
            ("deleted fork pull request", pr_responses(pulls=[pull(repo=None)]), "missing"),
            ("unmerged pull request", pr_responses(pulls=[pull(merged=False)]), "missing"),
            ("pull request into another base", pr_responses(pulls=[pull(base="release")]), "missing"),
            (
                "pending push run with no PR evidence",
                pr_responses(pulls=[], push_runs=[run(status="in_progress", conclusion=None)]),
                "not-green:in_progress/None",
            ),
            (
                "failed push run is rescued by an identical PR tree",
                pr_responses(push_runs=[run(conclusion="failure", run_id=8)]),
                "success:pull-request #36 run 7",
            ),
        ]
        for label, responses, expected in cases:
            with self.subTest(label):
                fetch, _ = fake_fetch(responses)
                self.assertEqual(gate.decide(fetch, REPO, SHA, TREE), expected, label)

    def test_merge_queue_and_fork_cases(self):
        cases = [
            (
                "merge queue verified the merged tree",
                {
                    PUSH_RUNS: {"workflow_runs": [run(run_id=9, event="merge_group")]},
                    MERGE_GROUP_ARTIFACTS: {"artifacts": [{"name": f"tested-tree-{TREE}"}]},
                },
                "success:merge-group run 9",
            ),
            (
                "merge queue run without the tree marker",
                {
                    PUSH_RUNS: {"workflow_runs": [run(run_id=9, event="merge_group")]},
                    MERGE_GROUP_ARTIFACTS: {"artifacts": []},
                    PULLS: [],
                },
                "missing",
            ),
            (
                "merge queue run from a fork repository",
                {
                    PUSH_RUNS: {"workflow_runs": [run(run_id=9, event="merge_group", repo="someone/teshi")]},
                    PULLS: [],
                },
                "missing",
            ),
        ]
        for label, responses, expected in cases:
            with self.subTest(label):
                fetch, _ = fake_fetch(responses)
                self.assertEqual(gate.decide(fetch, REPO, SHA, TREE), expected, label)

    def test_api_failure_fails_closed_with_nonzero_exit(self):
        error = subprocess.CalledProcessError(1, ["gh", "api"], stderr="HTTP 403: Resource not accessible")
        stdout, stderr = io.StringIO(), io.StringIO()
        with patch.object(gate, "gh_api", side_effect=error), redirect_stdout(stdout), redirect_stderr(stderr):
            code = gate.main(["--repo", REPO, "--sha", SHA, "--tree", TREE])
        self.assertEqual(code, 1, "API errors must not print a verdict")
        self.assertEqual(stdout.getvalue(), "", "API errors must not print a verdict")
        self.assertIn("HTTP 403", stderr.getvalue())

    def test_malformed_response_fails_closed_with_nonzero_exit(self):
        with patch.object(gate, "gh_api", return_value={"unexpected": []}), redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            self.assertEqual(gate.main(["--repo", REPO, "--sha", SHA, "--tree", TREE]), 1)


class MergeQueueCiGateTest(unittest.TestCase):
    def setUp(self):
        self.group = {
            "head_ref": f"refs/heads/gh-readonly-queue/main/pr-36-{BASE}",
            "head_sha": SHA,
            "base_ref": "refs/heads/main",
            "base_sha": BASE,
        }
        self.responses = {
            QUEUE_PULL: {
                "state": "open",
                "head": {"sha": PR_HEAD, "repo": {"full_name": REPO}},
                "base": {"ref": "main", "repo": {"full_name": REPO}},
            },
            PR_RUNS: {"workflow_runs": [dict(run(PR_HEAD, event="pull_request"), run_attempt=1)]},
            PR_ARTIFACTS: {"artifacts": [{"name": PR_MARKER, "expired": False}]},
            PR_JOBS: {
                "jobs": [
                    {"name": name, "status": "completed", "conclusion": "success"}
                    for name in CHECKS
                ],
            },
        }

    def verdict(self, tree=TREE):
        fetch, _ = fake_fetch(self.responses)
        return gate.merge_group_evidence(fetch, REPO, SHA, tree, self.group)

    def test_reuses_full_pr_attempt_for_identical_tree_and_base(self):
        self.assertEqual(self.verdict(), "success:pull-request #36 run 7 attempt 1")

    def test_different_tree_or_base_requires_full_queue_ci(self):
        for tree, base in [("f" * 40, BASE), (TREE, "f" * 40)]:
            with self.subTest(tree=tree, base=base):
                self.group["base_sha"] = base
                missing_marker = f"tested-pr-36-{base}-{tree}-attempt-1"
                self.responses[f"repos/{REPO}/actions/runs/7/artifacts?name={missing_marker}"] = {"artifacts": []}
                self.assertEqual(self.verdict(tree), "missing")

    def test_requires_proof_from_current_attempt(self):
        self.responses[PR_RUNS]["workflow_runs"][0]["run_attempt"] = 2
        self.responses[PR_ARTIFACTS.replace("attempt-1", "attempt-2")] = self.responses[PR_ARTIFACTS]
        self.assertEqual(self.verdict(), "missing")

    def test_requires_every_required_check_to_succeed_in_same_attempt(self):
        jobs = self.responses[PR_JOBS]["jobs"]
        for invalid_jobs in [
            jobs[:-1],
            jobs[:-1] + [jobs[0]],
            jobs[:-1] + [dict(jobs[-1], conclusion="skipped")],
            jobs[:-1] + [dict(jobs[-1], conclusion="failure")],
        ]:
            with self.subTest(jobs=invalid_jobs):
                self.responses[PR_JOBS]["jobs"] = invalid_jobs
                self.assertEqual(self.verdict(), "missing")

    def test_newer_in_progress_run_prevents_reusing_old_success(self):
        self.responses[PR_RUNS]["workflow_runs"].append(
            run(PR_HEAD, run_id=8, event="pull_request", status="in_progress", conclusion=None)
        )
        self.assertEqual(self.verdict(), "missing")

    def test_ignores_fork_pr_and_invalid_queue_ref(self):
        self.responses[QUEUE_PULL]["head"]["repo"]["full_name"] = "fork/teshi"
        self.assertEqual(self.verdict(), "missing")
        self.group["head_ref"] = "refs/heads/unrelated"
        self.responses.clear()
        self.assertEqual(self.verdict(), "missing")

    def test_expired_marker_requires_full_ci(self):
        self.responses[PR_ARTIFACTS]["artifacts"][0]["expired"] = True
        self.assertEqual(self.verdict(), "missing")

    def test_queue_api_failure_has_no_verdict(self):
        error = subprocess.CalledProcessError(1, ["gh", "api"], stderr="HTTP 503")
        stdout, stderr = io.StringIO(), io.StringIO()
        with tempfile.TemporaryDirectory() as tmp:
            event = Path(tmp) / "event.json"
            event.write_text(json.dumps({"merge_group": self.group}), encoding="utf-8")
            with patch.object(gate, "gh_api", side_effect=error), redirect_stdout(stdout), redirect_stderr(stderr):
                code = gate.main(["--repo", REPO, "--sha", SHA, "--tree", TREE, "--merge-group-event", str(event)])
        self.assertEqual(code, 1)
        self.assertEqual(stdout.getvalue(), "")
        self.assertIn("HTTP 503", stderr.getvalue())


if __name__ == "__main__":
    unittest.main()
