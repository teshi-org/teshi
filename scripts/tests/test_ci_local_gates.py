"""Unit tests for local CI parity, TUI string drift lint, and parallel PTY gate."""

from __future__ import annotations

import importlib.util
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]


def _load(name: str, rel_path: str):
    spec = importlib.util.spec_from_file_location(name, ROOT / rel_path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


tui_strings = _load("check_tui_runner_strings", "scripts/check-tui-runner-strings.py")
ci_parity = _load("check_ci_preflight_parity", "scripts/check-ci-preflight-parity.py")
local_tui_gate = _load("run_local_tui_gate", "scripts/run-local-tui-gate.py")
preflight_stamp = _load("preflight_stamp", "scripts/preflight_stamp.py")


class TuiRunnerStringsLintTests(unittest.TestCase):
    def test_detects_duplicate_and_missing_zh_keys(self) -> None:
        sample = """
fn en(key: &str) -> Option<&'static str> {
    Some(match key {
        "a.one" => "Alpha",
        "a.one" => "Alpha dup",
        "a.two" => "Beta",
        _ => return None,
    })
}
fn zh_cn(key: &str) -> Option<&'static str> {
    Some(match key {
        "a.one" => "甲",
        _ => return None,
    })
}
"""
        errors = tui_strings.check_i18n_integrity(sample)
        self.assertTrue(any("duplicate i18n key in en(): 'a.one'" in e for e in errors), errors)
        self.assertTrue(any("key 'a.two' is defined in en() but missing from zh_cn()" in e for e in errors), errors)

    def test_catches_stale_removed_i18n_literal_in_runner_tests(self) -> None:
        base_i18n = """
fn en(key: &str) -> Option<&'static str> {
    Some(match key {
        "chat.queue.resume" => "send a message to resume",
        "chat.send" => "Send",
        _ => return None,
    })
}
fn zh_cn(key: &str) -> Option<&'static str> {
    Some(match key {
        "chat.queue.resume" => "发送消息以继续",
        "chat.send" => "发送",
        _ => return None,
    })
}
"""
        curr_i18n = """
fn en(key: &str) -> Option<&'static str> {
    Some(match key {
        "chat.queue.resume" => "Enter to resume queue",
        "chat.send" => "Send",
        _ => return None,
    })
}
fn zh_cn(key: &str) -> Option<&'static str> {
    Some(match key {
        "chat.queue.resume" => "按 Enter 继续队列",
        "chat.send" => "发送",
        _ => return None,
    })
}
"""
        removed = tui_strings.find_removed_en_literals(
            base_i18n,
            curr_i18n,
            {"crates/teshi-tui/src/i18n.rs": curr_i18n},
        )
        self.assertEqual(
            removed,
            [("chat.queue.resume", "send a message to resume", "Enter to resume queue")],
        )
        errors = tui_strings.scan_runner_stale_literals(
            removed,
            {
                "crates/teshi-tui-runner/tests/chat_activity.rs": (
                    '// old comment "send a message to resume"\n'
                    'terminal.expect_text("send a message to resume", true, 10000).unwrap();\n'
                )
            },
        )
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("chat_activity.rs:2", errors[0])
        self.assertIn("Enter to resume queue", errors[0])

    def test_ignores_literal_still_present_in_production_tui_source(self) -> None:
        base_i18n = """
fn en(key: &str) -> Option<&'static str> {
    Some(match key {
        "old.label" => "Legacy Banner",
        _ => return None,
    })
}
fn zh_cn(key: &str) -> Option<&'static str> {
    Some(match key {
        "old.label" => "旧横幅",
        _ => return None,
    })
}
"""
        curr_i18n = """
fn en(key: &str) -> Option<&'static str> {
    Some(match key {
        _ => return None,
    })
}
fn zh_cn(key: &str) -> Option<&'static str> {
    Some(match key {
        _ => return None,
    })
}
"""
        removed = tui_strings.find_removed_en_literals(
            base_i18n,
            curr_i18n,
            {
                "crates/teshi-tui/src/i18n.rs": curr_i18n,
                "crates/teshi-tui/src/ui.rs": 'const BANNER: &str = "Legacy Banner";\n',
            },
        )
        self.assertEqual(removed, [])

    def test_real_repo_passes_tui_string_lint(self) -> None:
        errors, _ = tui_strings.check_repo(ROOT)
        self.assertEqual(errors, [])

    def test_extracts_multiline_i18n_entries_and_stops_at_end_of_zh_cn(self) -> None:
        sample = '''
fn en(key: &str) -> Option<&'static str> {
    Some(match key {
        "hint.multi" => {
            "First part \\
             second part with \\"quote\\" and \\\\slash."
        }
        _ => return None,
    })
}

fn zh_cn(key: &str) -> Option<&'static str> {
    Some(match key {
        "hint.multi" => {
            "第一部分\\
             第二部分"
        }
        _ => return None,
    })
}

pub fn slash_description(name: &str) -> Option<&'static str> {
    let key = match name {
        "hint.multi" => "command.multi",
        "acp" => "command.acp",
        _ => return None,
    };
    Some(t(key))
}
'''
        en_entries, zh_entries = tui_strings.extract_i18n_tables(sample)
        self.assertEqual(
            en_entries,
            [("hint.multi", 'First part second part with "quote" and \\slash.')],
        )
        self.assertEqual(zh_entries, [("hint.multi", "第一部分第二部分")])
        self.assertEqual(tui_strings.check_i18n_integrity(sample), [])

    def test_no_false_positive_on_common_substrings_still_in_replacement_or_tui(self) -> None:
        base_i18n = """
fn en(key: &str) -> Option<&'static str> {
    Some(match key {
        "footer.ai.input" => "[INPUT] Enter send · Shift+Enter newline · Esc normal · Ctrl+v paste",
        _ => return None,
    })
}
fn zh_cn(key: &str) -> Option<&'static str> {
    Some(match key {
        "footer.ai.input" => "[输入] 旧文案",
        _ => return None,
    })
}
"""
        curr_i18n = """
fn en(key: &str) -> Option<&'static str> {
    Some(match key {
        "footer.ai.input" => "[INPUT] Enter send · Alt+Enter send now · Shift+Enter newline · Esc normal · Ctrl+v paste",
        _ => return None,
    })
}
fn zh_cn(key: &str) -> Option<&'static str> {
    Some(match key {
        "footer.ai.input" => "[输入] 新文案",
        _ => return None,
    })
}
"""
        tui_sources = {"crates/teshi-tui/src/i18n.rs": curr_i18n}
        removed = tui_strings.find_removed_en_literals(base_i18n, curr_i18n, tui_sources)
        self.assertEqual(len(removed), 1)
        errors = tui_strings.scan_runner_stale_literals(
            removed,
            {
                "crates/teshi-tui-runner/tests/overlay_pointer.rs": (
                    'for (cols, rows, stage) in [(150, 30, "normal"), (55, 16, "narrow")] {}\n'
                    'terminal.expect_text("Enter send · Shift+Enter", true, 10000).unwrap();\n'
                )
            },
            combined_tui_source=curr_i18n,
        )
        # "normal" must NOT false-positive, while the genuinely broken multi-word
        # phrase "Enter send · Shift+Enter" MUST be flagged.
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("overlay_pointer.rs:2", errors[0])


class CiPreflightParityTests(unittest.TestCase):
    def test_rejects_floating_stable_toolchain(self) -> None:
        errors = ci_parity.check_toolchain_pin(
            '[toolchain]\nchannel = "stable"\n',
            {".github/workflows/ci.yml": "uses: dtolnay/rust-toolchain@stable\n"},
        )
        self.assertTrue(any("exact Rust version" in e for e in errors), errors)

    def test_rejects_workflow_toolchain_mismatch(self) -> None:
        errors = ci_parity.check_toolchain_pin(
            '[toolchain]\nchannel = "1.100.1"\n',
            {
                ".github/workflows/ci.yml": (
                    "      - uses: dtolnay/rust-toolchain@master\n"
                    '        with:\n          toolchain: "1.99.0"\n'
                )
            },
        )
        self.assertTrue(any("does not match" in e for e in errors), errors)

    def test_real_repo_passes_ci_preflight_parity(self) -> None:
        errors = ci_parity.check_repo(ROOT)
        self.assertEqual(errors, [])

    def test_check_quality_parity_flags_missing_checks_and_hooks(self) -> None:
        ci_yml = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        preflight_sh = (ROOT / "scripts/preflight.sh").read_text(encoding="utf-8")
        preflight_ps1 = (ROOT / "scripts/preflight.ps1").read_text(encoding="utf-8")
        pre_commit = (ROOT / ".githooks/pre-commit").read_text(encoding="utf-8")
        pre_push = (ROOT / ".githooks/pre-push").read_text(encoding="utf-8")

        broken_sh = preflight_sh.replace("scripts/test_release_package.py", "# omitted")
        broken_ps1 = preflight_ps1.replace("cargo', 'doc'", "cargo', 'check'")
        broken_pre_commit = pre_commit.replace("scripts/check-tui-runner-strings.py", "# omitted")

        errors = ci_parity.check_quality_parity(
            ci_yml,
            broken_sh,
            broken_ps1,
            broken_pre_commit,
            pre_push,
        )
        self.assertTrue(any("test_release_package.py" in e for e in errors), errors)
        self.assertTrue(any("cargo doc" in e for e in errors), errors)
        self.assertTrue(any("pre-commit" in e and "check-tui-runner-strings.py" in e for e in errors), errors)


class LocalTuiGateTests(unittest.TestCase):
    def test_runs_preserve_existing_artifacts_and_use_distinct_directories(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            parent = Path(tmp)
            existing_file = parent / "keep.txt"
            existing_file.write_text("keep", encoding="utf-8")
            failed_prepare = subprocess.CompletedProcess([], 1, "", "fixture failure")
            with patch.object(local_tui_gate.subprocess, "run", return_value=failed_prepare):
                for _ in range(2):
                    self.assertEqual(
                        local_tui_gate.main(["--mode", "always", "--artifacts", tmp]), 1
                    )
            self.assertEqual(existing_file.read_text(encoding="utf-8"), "keep")
            self.assertEqual(len(list(parent.glob("run-*/build/prepare.log"))), 2)

    def test_impact_classification_triggers_on_tui_and_skips_docs(self) -> None:
        should_run, matches = local_tui_gate.find_tui_impacting_files(
            ["README.md", "doc/development.md", "scripts/preflight.sh"]
        )
        self.assertFalse(should_run)
        self.assertEqual(matches, [])

        should_run, matches = local_tui_gate.find_tui_impacting_files(
            [
                "README.md",
                "crates/teshi-tui/src/ui.rs",
                "crates/teshi-acp/src/pool.rs",
                "crates/teshi-web-protocol/src/lib.rs",
                "crates/teshi-browser-broker/src/lib.rs",
                "apps/teshi-daemon/src/main.rs",
                "rust-toolchain.toml",
            ]
        )
        self.assertTrue(should_run)
        self.assertEqual(
            matches,
            [
                "crates/teshi-tui/src/ui.rs",
                "crates/teshi-acp/src/pool.rs",
                "crates/teshi-web-protocol/src/lib.rs",
                "crates/teshi-browser-broker/src/lib.rs",
                "apps/teshi-daemon/src/main.rs",
                "rust-toolchain.toml",
            ],
        )

    def test_impact_classification_fails_closed_when_git_unavailable(self) -> None:
        should_run, matches = local_tui_gate.find_tui_impacting_files(None)
        self.assertTrue(should_run)
        self.assertTrue(matches)

    def test_collect_changed_files_detects_non_ascii_feature_paths(self) -> None:
        git_env = local_tui_gate._clean_git_env()
        git_env["GIT_CONFIG_NOSYSTEM"] = "1"
        git_env["GIT_CONFIG_GLOBAL"] = os.devnull

        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            for cmd in (
                ["git", "init", "-b", "main"],
                ["git", "config", "user.email", "test@example.com"],
                ["git", "config", "user.name", "Test User"],
                ["git", "config", "core.autocrlf", "false"],
                ["git", "config", "core.quotepath", "true"],
            ):
                subprocess.run(cmd, cwd=str(repo), env=git_env, check=True, capture_output=True)

            feature_rel = "features/zh-CN/项目/加载/项目目录加载.feature"
            feature_path = repo / feature_rel
            feature_path.parent.mkdir(parents=True, exist_ok=True)
            feature_path.write_text("# language: zh-CN\n功能: 目录加载\n", encoding="utf-8")
            subprocess.run(["git", "add", "-A"], cwd=str(repo), env=git_env, check=True, capture_output=True)
            subprocess.run(["git", "commit", "-m", "init"], cwd=str(repo), env=git_env, check=True, capture_output=True)

            # Edit the Chinese feature file on a branch and verify both unstaged and committed diffs trigger.
            subprocess.run(["git", "checkout", "-b", "feat/cn-feature"], cwd=str(repo), env=git_env, check=True, capture_output=True)
            feature_path.write_text("# language: zh-CN\n功能: 目录加载更新\n", encoding="utf-8")

            changed_unstaged = local_tui_gate.collect_changed_files(repo, explicit_base="main")
            self.assertEqual(changed_unstaged, [feature_rel])
            should_run, matches = local_tui_gate.find_tui_impacting_files(changed_unstaged)
            self.assertTrue(should_run)
            self.assertEqual(matches, [feature_rel])

            subprocess.run(["git", "add", "-A"], cwd=str(repo), env=git_env, check=True, capture_output=True)
            subprocess.run(["git", "commit", "-m", "edit cn feature"], cwd=str(repo), env=git_env, check=True, capture_output=True)

            changed_committed = local_tui_gate.collect_changed_files(repo, explicit_base="main")
            self.assertEqual(changed_committed, [feature_rel])
            should_run, matches = local_tui_gate.find_tui_impacting_files(changed_committed)
            self.assertTrue(should_run)
            self.assertEqual(matches, [feature_rel])


class PreflightStampModeHierarchyTests(unittest.TestCase):
    def test_no_terminal_mode_satisfies_no_tests_but_not_full(self) -> None:
        self.assertTrue(preflight_stamp.mode_satisfies("full", "full"))
        self.assertTrue(preflight_stamp.mode_satisfies("full", "no-terminal"))
        self.assertTrue(preflight_stamp.mode_satisfies("full", "no-tests"))
        self.assertFalse(preflight_stamp.mode_satisfies("no-terminal", "full"))
        self.assertTrue(preflight_stamp.mode_satisfies("no-terminal", "no-terminal"))
        self.assertTrue(preflight_stamp.mode_satisfies("no-terminal", "no-tests"))
        self.assertFalse(preflight_stamp.mode_satisfies("no-tests", "no-terminal"))
        self.assertFalse(preflight_stamp.mode_satisfies("no-tests", "full"))

    def test_record_stamp_upgrades_and_never_downgrades_across_three_modes(self) -> None:
        fake_fp = {
            "schema_version": preflight_stamp.STAMP_SCHEMA_VERSION,
            "platform": "linux",
            "python_minor": "3.12",
            "rustc": "rustc 1.100.1 (fake)",
            "cargo": "cargo 1.100.1 (fake)",
            "rustflags": "",
            "cargo_encoded_rustflags": "",
        }
        git_env = preflight_stamp._clean_git_env()
        git_env["GIT_CONFIG_NOSYSTEM"] = "1"
        git_env["GIT_CONFIG_GLOBAL"] = os.devnull

        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            for cmd in (
                ["git", "init"],
                ["git", "config", "user.email", "test@example.com"],
                ["git", "config", "user.name", "Test User"],
                ["git", "config", "core.autocrlf", "false"],
            ):
                subprocess.run(cmd, cwd=str(repo), env=git_env, check=True, capture_output=True)
            (repo / "a.txt").write_text("hi\n", encoding="utf-8")
            subprocess.run(["git", "add", "-A"], cwd=str(repo), env=git_env, check=True, capture_output=True)
            subprocess.run(["git", "commit", "-m", "init"], cwd=str(repo), env=git_env, check=True, capture_output=True)

            ok, _, eff = preflight_stamp.record_stamp(repo, "no-tests", env_fp=fake_fp)
            self.assertTrue(ok)
            self.assertEqual(eff, "no-tests")
            self.assertFalse(preflight_stamp.check_stamp(repo, "no-terminal", env={}, env_fp=fake_fp)[0])

            # Upgrade no-tests -> no-terminal
            ok, _, eff = preflight_stamp.record_stamp(repo, "no-terminal", env_fp=fake_fp)
            self.assertTrue(ok)
            self.assertEqual(eff, "no-terminal")
            self.assertTrue(preflight_stamp.check_stamp(repo, "no-terminal", env={}, env_fp=fake_fp)[0])
            self.assertFalse(preflight_stamp.check_stamp(repo, "full", env={}, env_fp=fake_fp)[0])

            # Running no-tests must not downgrade no-terminal
            ok, _, eff = preflight_stamp.record_stamp(repo, "no-tests", env_fp=fake_fp)
            self.assertTrue(ok)
            self.assertEqual(eff, "no-terminal")

            # Upgrade no-terminal -> full, then running no-terminal must preserve full
            ok, _, eff = preflight_stamp.record_stamp(repo, "full", env_fp=fake_fp)
            self.assertTrue(ok)
            self.assertEqual(eff, "full")
            ok, _, eff = preflight_stamp.record_stamp(repo, "no-terminal", env_fp=fake_fp)
            self.assertTrue(ok)
            self.assertEqual(eff, "full")
            self.assertTrue(preflight_stamp.check_stamp(repo, "full", env={}, env_fp=fake_fp)[0])


if __name__ == "__main__":
    unittest.main()
