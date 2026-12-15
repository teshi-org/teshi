"""Unit tests for content-addressed local preflight pass stamps."""

from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("preflight_stamp", ROOT / "scripts/preflight_stamp.py")
assert SPEC is not None and SPEC.loader is not None
stamp = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(stamp)

FAKE_ENV_FP = {
    "schema_version": stamp.STAMP_SCHEMA_VERSION,
    "platform": "linux",
    "python_minor": "3.12",
    "rustc": "rustc 1.85.0 (fake)",
    "cargo": "cargo 1.85.0 (fake)",
    "rustflags": "",
    "cargo_encoded_rustflags": "",
}


def _isolated_git_env() -> dict[str, str]:
    env = stamp._clean_git_env()
    env["GIT_CONFIG_NOSYSTEM"] = "1"
    env["GIT_CONFIG_GLOBAL"] = os.devnull
    return env


def _git(repo: Path, *args: str) -> str:
    result = subprocess.run(
        ["git", *args],
        cwd=str(repo),
        env=_isolated_git_env(),
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=True,
    )
    return result.stdout.rstrip("\r\n")


def _write_lf(path: Path, text: str) -> None:
    path.write_bytes(text.encode("utf-8"))


def _init_repo(repo: Path) -> None:
    _git(repo, "init")
    _git(repo, "config", "user.email", "test@example.com")
    _git(repo, "config", "user.name", "Test User")
    # Pin line-ending settings locally so Windows system autocrlf does not
    # diverge from GIT_CONFIG_NOSYSTEM=1 used by _git().
    _git(repo, "config", "core.autocrlf", "false")
    _git(repo, "config", "core.safecrlf", "false")
    _write_lf(repo / ".gitignore", "ignored.tmp\n")
    _write_lf(repo / "src.txt", "hello\n")
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "initial")


def _list_object_files(repo: Path) -> set[str]:
    objects_dir = repo / ".git" / "objects"
    return {
        str(p.relative_to(objects_dir))
        for p in objects_dir.rglob("*")
        if p.is_file()
    }


class PreflightStampTests(unittest.TestCase):
    def test_dirty_verified_tree_stays_valid_after_commit_without_mutating_git_state(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            _init_repo(repo)

            objects_before = _list_object_files(repo)
            _write_lf(repo / "src.txt", "hello updated\n")
            _write_lf(repo / "new_untracked.txt", "untracked payload\n")
            status_before = _git(repo, "status", "--porcelain")
            self.assertEqual(status_before, " M src.txt\n?? new_untracked.txt")

            ok, recorded_tree, effective_mode = stamp.record_stamp(repo, "full", env_fp=FAKE_ENV_FP)
            self.assertTrue(ok, recorded_tree)
            self.assertEqual(effective_mode, "full")

            # Computing the snapshot must not mutate the real index or write loose objects.
            self.assertEqual(_git(repo, "status", "--porcelain"), status_before)
            self.assertEqual(_list_object_files(repo), objects_before)

            matched, entry = stamp.check_stamp(repo, "full", env={}, env_fp=FAKE_ENV_FP)
            self.assertTrue(matched)
            assert entry is not None
            self.assertEqual(entry["tree_sha"], recorded_tree)

            # Committing the exact same contents keeps the working-tree SHA identical.
            _git(repo, "add", "-A")
            _git(repo, "commit", "-m", "update src")
            matched_after_commit, _ = stamp.check_stamp(repo, "full", env={}, env_fp=FAKE_ENV_FP)
            self.assertTrue(matched_after_commit)

    def test_autocrlf_true_with_crlf_files_stays_consistent_after_commit(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            _init_repo(repo)
            _git(repo, "config", "core.autocrlf", "true")

            (repo / "src.txt").write_bytes(b"hello\r\ncrlf\r\n")
            ok, recorded_tree, _ = stamp.record_stamp(repo, "full", env_fp=FAKE_ENV_FP)
            self.assertTrue(ok, recorded_tree)

            _git(repo, "add", "src.txt")
            _git(repo, "commit", "-m", "commit crlf under autocrlf")
            matched_after_commit, _ = stamp.check_stamp(repo, "full", env={}, env_fp=FAKE_ENV_FP)
            self.assertTrue(matched_after_commit)

    def test_partial_staging_and_deletions_and_subdirectories(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            _init_repo(repo)

            nested = repo / "nested" / "sub"
            nested.mkdir(parents=True)
            nested_file = nested / "mod.rs"
            nested_file.write_text("pub fn a() {}\n", encoding="utf-8")
            _git(repo, "add", "-A")
            _git(repo, "commit", "-m", "add nested")

            # Stage one version, then write a different version to the working tree.
            (repo / "src.txt").write_text("staged version\n", encoding="utf-8")
            _git(repo, "add", "src.txt")
            (repo / "src.txt").write_text("working tree version\n", encoding="utf-8")
            cached_diff_before = _git(repo, "diff", "--cached")

            ok, _, _ = stamp.record_stamp(repo, "full", env_fp=FAKE_ENV_FP)
            self.assertTrue(ok)
            self.assertEqual(_git(repo, "diff", "--cached"), cached_diff_before)
            self.assertEqual(_git(repo, "status", "--porcelain"), "MM src.txt")
            self.assertTrue(stamp.check_stamp(repo, "full", env={}, env_fp=FAKE_ENV_FP)[0])

            # Deleting a tracked file in a subdirectory must invalidate the stamp.
            nested_file.unlink()
            self.assertFalse(stamp.check_stamp(repo, "full", env={}, env_fp=FAKE_ENV_FP)[0])
            self.assertEqual(_git(repo, "diff", "--cached"), cached_diff_before)

    def test_file_changes_invalidate_stamp_while_ignored_files_do_not(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            _init_repo(repo)

            ok, _, _ = stamp.record_stamp(repo, "full", env_fp=FAKE_ENV_FP)
            self.assertTrue(ok)

            # Ignored file should not bust the cache.
            (repo / "ignored.tmp").write_text("build artifact\n", encoding="utf-8")
            self.assertTrue(stamp.check_stamp(repo, "full", env={}, env_fp=FAKE_ENV_FP)[0])

            # Untracked non-ignored file must invalidate the cache.
            (repo / "extra.rs").write_text("fn main() {}\n", encoding="utf-8")
            self.assertFalse(stamp.check_stamp(repo, "full", env={}, env_fp=FAKE_ENV_FP)[0])
            (repo / "extra.rs").unlink()

            # Restoring the exact tree restores the cache hit.
            self.assertTrue(stamp.check_stamp(repo, "full", env={}, env_fp=FAKE_ENV_FP)[0])

            # Editing a tracked file must invalidate the cache.
            (repo / "src.txt").write_text("changed\n", encoding="utf-8")
            self.assertFalse(stamp.check_stamp(repo, "full", env={}, env_fp=FAKE_ENV_FP)[0])

    def test_mode_hierarchy_non_downgrade_and_invalid_modes(self) -> None:
        self.assertFalse(stamp.mode_satisfies("unknown", "unknown"))
        self.assertFalse(stamp.mode_satisfies("full", "unknown"))

        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            _init_repo(repo)

            ok, _, eff = stamp.record_stamp(repo, "no-tests", env_fp=FAKE_ENV_FP)
            self.assertTrue(ok)
            self.assertEqual(eff, "no-tests")
            self.assertTrue(stamp.check_stamp(repo, "no-tests", env={}, env_fp=FAKE_ENV_FP)[0])
            self.assertFalse(stamp.check_stamp(repo, "full", env={}, env_fp=FAKE_ENV_FP)[0])

            ok, _, eff = stamp.record_stamp(repo, "full", env_fp=FAKE_ENV_FP)
            self.assertTrue(ok)
            self.assertEqual(eff, "full")
            _, full_entry = stamp.check_stamp(repo, "full", env={}, env_fp=FAKE_ENV_FP)
            assert full_entry is not None
            original_verified_at = full_entry["verified_at"]
            self.assertTrue(stamp.check_stamp(repo, "no-tests", env={}, env_fp=FAKE_ENV_FP)[0])

            # Running --no-tests later must preserve full mode and its original verified_at.
            ok, _, eff = stamp.record_stamp(repo, "no-tests", env_fp=FAKE_ENV_FP)
            self.assertTrue(ok)
            self.assertEqual(eff, "full")
            matched, preserved = stamp.check_stamp(repo, "full", env={}, env_fp=FAKE_ENV_FP)
            self.assertTrue(matched)
            assert preserved is not None
            self.assertEqual(preserved["verified_at"], original_verified_at)

    def test_fingerprint_mismatch_force_and_ci_bypass_cache(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            _init_repo(repo)

            ok, _, _ = stamp.record_stamp(repo, "full", env_fp=FAKE_ENV_FP)
            self.assertTrue(ok)

            mismatches = (
                {"rustc": "rustc 1.86.0 (fake)"},
                {"cargo": "cargo 1.86.0 (fake)"},
                {"platform": "win32"},
                {"python_minor": "3.13"},
                {"schema_version": stamp.STAMP_SCHEMA_VERSION + 1},
                {"rustflags": "-A warnings"},
                {"cargo_encoded_rustflags": "-A\x1fwarnings"},
            )
            for override in mismatches:
                with self.subTest(override=override):
                    altered = dict(FAKE_ENV_FP, **override)
                    self.assertFalse(stamp.check_stamp(repo, "full", env={}, env_fp=altered)[0])

            # Force flag and environment override must bypass cache.
            self.assertFalse(stamp.check_stamp(repo, "full", force=True, env={}, env_fp=FAKE_ENV_FP)[0])
            self.assertFalse(
                stamp.check_stamp(
                    repo,
                    "full",
                    env={"TESHI_PREFLIGHT_FORCE": "1"},
                    env_fp=FAKE_ENV_FP,
                )[0]
            )

            # CI environments must never skip via local cache.
            self.assertFalse(stamp.check_stamp(repo, "full", env={"CI": "true"}, env_fp=FAKE_ENV_FP)[0])
            self.assertFalse(
                stamp.check_stamp(
                    repo,
                    "full",
                    env={"GITHUB_ACTIONS": "true"},
                    env_fp=FAKE_ENV_FP,
                )[0]
            )

    def test_mid_run_modification_skips_recording_unverified_tree(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            _init_repo(repo)

            start_tree = stamp.compute_working_tree_sha(repo)
            self.assertIsNotNone(start_tree)

            # Simulate editing a file while tests are running.
            (repo / "src.txt").write_text("edited mid-run\n", encoding="utf-8")
            ok, detail, _ = stamp.record_stamp(
                repo,
                "full",
                expected_tree=start_tree,
                env_fp=FAKE_ENV_FP,
            )
            self.assertFalse(ok)
            self.assertIn("working tree changed during run", detail)
            self.assertFalse(stamp.check_stamp(repo, "full", env={}, env_fp=FAKE_ENV_FP)[0])

    def test_linked_worktree_stores_stamp_in_common_git_dir_and_handles_concurrent_writes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            repo = base / "main-repo"
            wt_a = base / "wt-a"
            wt_b = base / "wt-b"
            repo.mkdir()
            _init_repo(repo)
            _git(repo, "worktree", "add", "-b", "feature/a", str(wt_a))
            _git(repo, "worktree", "add", "-b", "feature/b", str(wt_b))

            (wt_a / "src.txt").write_text("branch a\n", encoding="utf-8")
            (wt_b / "src.txt").write_text("branch b\n", encoding="utf-8")

            with ThreadPoolExecutor(max_workers=2) as pool:
                fut_a = pool.submit(stamp.record_stamp, wt_a, "full", env_fp=FAKE_ENV_FP)
                fut_b = pool.submit(stamp.record_stamp, wt_b, "full", env_fp=FAKE_ENV_FP)
                ok_a, _, _ = fut_a.result()
                ok_b, _, _ = fut_b.result()

            self.assertTrue(ok_a)
            self.assertTrue(ok_b)

            common_stamp = repo / ".git" / stamp.STAMP_FILENAME
            self.assertTrue(common_stamp.is_file())
            self.assertTrue(stamp.check_stamp(wt_a, "full", env={}, env_fp=FAKE_ENV_FP)[0])
            self.assertTrue(stamp.check_stamp(wt_b, "full", env={}, env_fp=FAKE_ENV_FP)[0])

    def test_hook_git_env_vars_do_not_hijack_stamp_resolution(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            repo = base / "repo"
            other = base / "other"
            repo.mkdir()
            other.mkdir()
            _init_repo(repo)
            _init_repo(other)
            (other / "src.txt").write_text("other repo\n", encoding="utf-8")

            script = str(ROOT / "scripts/preflight_stamp.py")
            polluted_env = _isolated_git_env()
            for key in ("CI", "GITHUB_ACTIONS", "TESHI_PREFLIGHT_FORCE"):
                polluted_env.pop(key, None)
            polluted_env["GIT_DIR"] = str(other / ".git")
            polluted_env["GIT_WORK_TREE"] = str(other)
            polluted_env["GIT_INDEX_FILE"] = str(other / ".git" / "index")

            rec = subprocess.run(
                [sys.executable, script, "--repo-root", str(repo), "record", "--mode", "full"],
                env=polluted_env,
                capture_output=True,
                text=True,
                encoding="utf-8",
                check=True,
            )
            self.assertIn("recorded verified stamp", rec.stdout)
            self.assertTrue((repo / ".git" / stamp.STAMP_FILENAME).is_file())
            self.assertFalse((other / ".git" / stamp.STAMP_FILENAME).exists())

    def test_non_git_directory_degrades_gracefully(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            non_repo = Path(tmp) / "plain"
            non_repo.mkdir()
            script = str(ROOT / "scripts/preflight_stamp.py")
            clean_env = _isolated_git_env()

            tree_proc = subprocess.run(
                [sys.executable, script, "--repo-root", str(non_repo), "tree"],
                env=clean_env,
                capture_output=True,
                text=True,
                encoding="utf-8",
                check=False,
            )
            self.assertEqual(tree_proc.returncode, 1)

            check_proc = subprocess.run(
                [sys.executable, script, "--repo-root", str(non_repo), "check", "--mode", "full"],
                env=clean_env,
                capture_output=True,
                text=True,
                encoding="utf-8",
                check=False,
            )
            self.assertEqual(check_proc.returncode, 1)

            rec_proc = subprocess.run(
                [sys.executable, script, "--repo-root", str(non_repo), "record", "--mode", "full"],
                env=clean_env,
                capture_output=True,
                text=True,
                encoding="utf-8",
                check=False,
            )
            self.assertEqual(rec_proc.returncode, 0)
            self.assertIn("preflight: note:", rec_proc.stdout)

    def test_corrupt_stamp_file_recovers_and_bounds_entries(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            _init_repo(repo)

            path = stamp.stamp_file_path(repo)
            assert path is not None
            path.write_text("{corrupt json", encoding="utf-8")
            self.assertEqual(stamp.load_stamps(path), [])

            entries = [
                dict(FAKE_ENV_FP, tree_sha=f"{idx:040x}", mode="full", verified_at="2026-12-14T00:00:00Z")
                for idx in range(stamp.MAX_STAMP_ENTRIES + 5)
            ]
            stamp.save_stamps(path, entries)
            reloaded = stamp.load_stamps(path)
            self.assertEqual(len(reloaded), stamp.MAX_STAMP_ENTRIES)
            self.assertEqual(reloaded[-1]["tree_sha"], f"{stamp.MAX_STAMP_ENTRIES + 4:040x}")

    def test_cli_roundtrip_check_record_and_force(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            _init_repo(repo)

            script = str(ROOT / "scripts/preflight_stamp.py")
            clean_env = _isolated_git_env()
            for key in ("CI", "GITHUB_ACTIONS", "TESHI_PREFLIGHT_FORCE"):
                clean_env.pop(key, None)

            tree_proc = subprocess.run(
                [sys.executable, script, "--repo-root", str(repo), "tree"],
                env=clean_env,
                capture_output=True,
                text=True,
                encoding="utf-8",
                check=True,
            )
            tree_sha = tree_proc.stdout.strip()
            self.assertEqual(len(tree_sha), 40)

            miss_proc = subprocess.run(
                [sys.executable, script, "--repo-root", str(repo), "check", "--mode", "full"],
                env=clean_env,
                capture_output=True,
                text=True,
                encoding="utf-8",
                check=False,
            )
            self.assertEqual(miss_proc.returncode, 1)

            rec_proc = subprocess.run(
                [
                    sys.executable,
                    script,
                    "--repo-root",
                    str(repo),
                    "record",
                    "--mode",
                    "full",
                    "--expected-tree",
                    tree_sha,
                ],
                env=clean_env,
                capture_output=True,
                text=True,
                encoding="utf-8",
                check=True,
            )
            self.assertIn("recorded verified stamp", rec_proc.stdout)

            hit_proc = subprocess.run(
                [sys.executable, script, "--repo-root", str(repo), "check", "--mode", "full"],
                env=clean_env,
                capture_output=True,
                text=True,
                encoding="utf-8",
                check=False,
            )
            self.assertEqual(hit_proc.returncode, 0, hit_proc.stdout + hit_proc.stderr)
            self.assertIn("already verified for tree", hit_proc.stdout)

            force_proc = subprocess.run(
                [
                    sys.executable,
                    script,
                    "--repo-root",
                    str(repo),
                    "check",
                    "--mode",
                    "full",
                    "--force",
                ],
                env=clean_env,
                capture_output=True,
                text=True,
                encoding="utf-8",
                check=False,
            )
            self.assertEqual(force_proc.returncode, 1)


if __name__ == "__main__":
    unittest.main()
