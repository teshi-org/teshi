"""Unit tests for the TESHI_APP_DATA_DIR isolation gate."""

from __future__ import annotations

import importlib.util
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]


def _load(name: str, rel_path: str):
    spec = importlib.util.spec_from_file_location(name, ROOT / rel_path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


gate = _load("check_app_data_isolation", "scripts/check-app-data-isolation.py")


class AppDataIsolationGateTests(unittest.TestCase):
    def test_real_repo_passes(self) -> None:
        self.assertEqual(gate.check_repo(ROOT), [])

    def test_unisolated_persist_call_is_rejected(self) -> None:
        source = """
#[test]
fn leaks_user_settings() {
    state.try_set_iteration_filter(RequirementIterationFilter::All).unwrap();
}
"""
        errors = gate.check_test_isolation("fake.rs", source)
        self.assertTrue(any("leaks_user_settings" in error for error in errors), errors)

    def test_isolated_persist_call_is_accepted(self) -> None:
        source = """
#[test]
fn isolated_persist() {
    with_isolated_app_data(|| {
        state.try_set_iteration_filter(RequirementIterationFilter::All).unwrap();
    });
}
"""
        self.assertEqual(gate.check_test_isolation("fake.rs", source), [])

    def test_save_settings_must_keep_the_runtime_guard(self) -> None:
        source = """
pub fn save_settings(settings: &AppSettings) -> Result<()> {
    write_atomic(&settings_path()?, settings)
}
"""
        errors = gate.check_save_settings_guard(source)
        self.assertTrue(
            any("deny_unisolated_test_app_data_writes" in error for error in errors),
            errors,
        )

    def test_guarded_save_settings_is_accepted(self) -> None:
        source = """
pub fn save_settings(settings: &AppSettings) -> Result<()> {
    deny_unisolated_test_app_data_writes();
    write_atomic(&settings_path()?, settings)
}
"""
        self.assertEqual(gate.check_save_settings_guard(source), [])

    def test_missing_app_data_file_is_reported(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            errors = gate.check_repo(Path(tmp))
        self.assertTrue(any("app_data.rs" in error for error in errors), errors)
