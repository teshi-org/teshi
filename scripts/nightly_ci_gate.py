#!/usr/bin/env python3
"""Decide whether CI has verified the exact source for merging or publishing.

A green CI push run for the exact main commit qualifies. So does a green
pull_request run of the merged pull request when its checkout had the same Git
tree: merging creates a new main commit, but the tested files are identical,
so waiting for a second CI run on main would only repeat the verification.
A merge queue verifies the merged tree directly or traces it to a full PR
run that tested the same tree against the same base.

Prints ``success:<evidence>``, ``not-green:<states>`` or ``missing`` and exits
0. Any API or parsing failure exits 1 so the workflow can fail closed.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path
from typing import Any, Callable

TREE_ARTIFACT_PREFIX = "tested-tree-"
REQUIRED_CHECKS = {
    "Quality gates",
    "Terminal interface tests (ubuntu-latest)",
    "Terminal interface tests (windows-latest)",
    "teshi-desktop build (GPUI)",
}
QUEUE_REF = re.compile(r"refs/heads/gh-readonly-queue/main/pr-([1-9][0-9]*)-[0-9a-f]{40}")
SHA = re.compile(r"[0-9a-f]{40}")

Fetch = Callable[[str], Any]


def tree_artifact_name(tree: str) -> str:
    """Name of the marker artifact CI uploads for the tree it checked out."""
    return f"{TREE_ARTIFACT_PREFIX}{tree}"


def is_green(run: dict) -> bool:
    return run.get("status") == "completed" and run.get("conclusion") == "success"


def same_repo(owner: dict | None, repo: str) -> bool:
    return (owner or {}).get("full_name") == repo


def decide(fetch: Fetch, repo: str, sha: str, tree: str) -> str:
    """Return the CI verdict for main commit ``sha`` whose Git tree is ``tree``."""
    ci_runs = f"repos/{repo}/actions/workflows/ci.yml/runs"
    # A merge-queue run carries the merged commit but belongs to the queue
    # branch, so query by SHA and verify the repository below.
    exact = [
        run
        for run in fetch(f"{ci_runs}?head_sha={sha}&per_page=100")["workflow_runs"]
        if run.get("head_sha") == sha and same_repo(run.get("head_repository"), repo)
    ]
    marker = tree_artifact_name(tree)
    for run in exact:
        # The marker proves the queue checked out the tree the merged commit has.
        if is_green(run) and run.get("event") == "merge_group" and has_marker(fetch, repo, run, marker):
            return f"success:merge-group run {run['id']}"
    if any(is_green(run) and run.get("event") != "merge_group" for run in exact):
        return "success:push"

    for pull in fetch(f"repos/{repo}/commits/{sha}/pulls"):
        # Fork pull_request runs execute the fork's own workflow file, so their
        # markers prove nothing about what this repository's CI verified.
        if pull["base"]["ref"] != "main" or not pull.get("merged_at") or not same_repo(pull["head"]["repo"], repo):
            continue
        head_sha = pull["head"]["sha"]
        for run in fetch(f"{ci_runs}?event=pull_request&head_sha={head_sha}&per_page=100")["workflow_runs"]:
            if not is_green(run) or run.get("head_sha") != head_sha or not same_repo(run.get("head_repository"), repo):
                continue
            # The marker binds the run to its tested merge checkout; a PR run
            # against an older main has a different tree and cannot qualify.
            if has_marker(fetch, repo, run, marker):
                return f"success:pull-request #{pull['number']} run {run['id']}"

    states = sorted({f"{run.get('status')}/{run.get('conclusion')}" for run in exact if not is_green(run)})
    if states:
        return "not-green:" + ",".join(states)
    return "missing"


def merge_group_evidence(fetch: Fetch, repo: str, sha: str, tree: str, group: dict) -> str:
    """Find the full CI run for this queued PR, using its recorded checkout."""
    ref = QUEUE_REF.fullmatch(group["head_ref"])
    base_sha = group["base_sha"]
    if not ref or group["base_ref"] != "refs/heads/main" or group["head_sha"] != sha or not SHA.fullmatch(base_sha):
        return "missing"

    number = int(ref[1])
    pull = fetch(f"repos/{repo}/pulls/{number}")
    if (
        pull["state"] != "open"
        or pull["base"]["ref"] != "main"
        or not same_repo(pull["base"]["repo"], repo)
        or not same_repo(pull["head"]["repo"], repo)
    ):
        return "missing"

    head = pull["head"]["sha"]
    if not SHA.fullmatch(head):
        return "missing"
    runs = fetch(f"repos/{repo}/actions/workflows/ci.yml/runs?event=pull_request&head_sha={head}&per_page=100")
    candidates = [
        run for run in runs["workflow_runs"]
        if run["event"] == "pull_request" and run["head_sha"] == head and same_repo(run["head_repository"], repo)
    ]
    if not candidates:
        return "missing"
    run = max(candidates, key=lambda item: item["id"])
    if not is_green(run):
        return "missing"

    # The PR workflow records these values from its event and actual checkout.
    # Include the attempt so an old artifact cannot vouch for a partial rerun.
    attempt = run["run_attempt"]
    marker = f"tested-pr-{number}-{base_sha}-{tree}-attempt-{attempt}"
    if not has_marker(fetch, repo, run, marker):
        return "missing"

    jobs = fetch(f"repos/{repo}/actions/runs/{run['id']}/attempts/{attempt}/jobs?per_page=100")["jobs"]
    required = [job for job in jobs if job["name"] in REQUIRED_CHECKS]
    if len(required) != len(REQUIRED_CHECKS) or {job["name"] for job in required} != REQUIRED_CHECKS:
        return "missing"
    if not all(is_green(job) for job in required):
        return "missing"
    return f"success:pull-request #{number} run {run['id']} attempt {attempt}"


def has_marker(fetch: Fetch, repo: str, run: dict, marker: str) -> bool:
    """Whether the run has an unexpired artifact with this exact name."""
    artifacts = fetch(f"repos/{repo}/actions/runs/{run['id']}/artifacts?name={marker}")["artifacts"]
    return any(artifact.get("name") == marker and not artifact.get("expired") for artifact in artifacts)


def gh_api(path: str) -> Any:
    completed = subprocess.run(
        ["gh", "api", "--header", "Accept: application/vnd.github+json", "--header", "X-GitHub-Api-Version: 2022-11-28", path],
        check=True,
        capture_output=True,
        encoding="utf-8",
    )
    return json.loads(completed.stdout)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--repo", required=True, help="owner/name of the repository")
    parser.add_argument("--sha", required=True, help="full commit SHA to verify")
    parser.add_argument("--tree", required=True, help="Git tree SHA of that commit")
    parser.add_argument("--merge-group-event", type=Path, help="merge_group event JSON for a pending queue check")
    args = parser.parse_args(argv)
    try:
        if args.merge_group_event:
            event = json.loads(args.merge_group_event.read_text(encoding="utf-8"))
            verdict = merge_group_evidence(gh_api, args.repo, args.sha, args.tree, event["merge_group"])
        else:
            verdict = decide(gh_api, args.repo, args.sha, args.tree)
        print(verdict)
    except subprocess.CalledProcessError as error:
        print(f"GitHub API request failed: {error.stderr.strip()}", file=sys.stderr)
        return 1
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(f"Invalid GitHub CI evidence: {error!r}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
