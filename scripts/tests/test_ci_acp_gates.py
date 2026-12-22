"""Unit tests for ACP architecture gates, local live ACP gate, and private-term lint."""

from __future__ import annotations

import importlib.util
import json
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


acp_gates = _load("check_acp_gates", "scripts/check-acp-gates.py")
local_acp_gate = _load("run_local_acp_gate", "scripts/run-local-acp-gate.py")
private_terms = _load("check_private_terms", "scripts/check-private-terms.py")


class AcpArchitectureGatesTests(unittest.TestCase):
    def test_real_repo_passes_acp_gates(self) -> None:
        self.assertEqual(acp_gates.check_repo(ROOT), [])

    def test_unregistered_daemon_command_is_rejected(self) -> None:
        protocol = (ROOT / acp_gates.PROTOCOL_REL).read_text(encoding="utf-8")
        personal = (ROOT / acp_gates.PERSONAL_REL).read_text(encoding="utf-8")
        im_bridge = (ROOT / acp_gates.IM_BRIDGE_REL).read_text(encoding="utf-8")
        mutated = protocol.replace(
            "    CancelTurn {\n",
            "    UnmappedNewAcpCommand {\n        session_id: String,\n    },\n    CancelTurn {\n",
        )
        errors = acp_gates.check_daemon_im_bridge_parity(mutated, personal, im_bridge)
        self.assertTrue(
            any("UnmappedNewAcpCommand" in e for e in errors),
            errors,
        )

    def test_remote_op_missing_from_im_bridge_is_rejected(self) -> None:
        protocol = (ROOT / acp_gates.PROTOCOL_REL).read_text(encoding="utf-8")
        personal = (ROOT / acp_gates.PERSONAL_REL).read_text(encoding="utf-8")
        im_bridge = (ROOT / acp_gates.IM_BRIDGE_REL).read_text(encoding="utf-8").replace(
            '"op":"send_queued_now"', '"op":"removed"'
        )
        errors = acp_gates.check_daemon_im_bridge_parity(protocol, personal, im_bridge)
        self.assertTrue(
            any("send_queued_now" in e and "never emitted" in e for e in errors),
            errors,
        )

    def test_live_test_must_be_ignored(self) -> None:
        sample_ignored = '#[test]\n#[ignore = "local"]\nfn live_probe() {}\n'
        sample_unignored = "#[test]\nfn live_probe() {}\n"
        self.assertTrue(acp_gates._has_test_fn(sample_ignored, "live_probe", require_ignore=True))
        self.assertFalse(acp_gates._has_test_fn(sample_unignored, "live_probe", require_ignore=True))

    def test_unshipped_new_app_binary_is_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / ".github/workflows").mkdir(parents=True)
            (root / "apps/teshi-new-tool/src").mkdir(parents=True)
            (root / "Cargo.toml").write_text(
                '[workspace]\nmembers = ["apps/teshi-new-tool"]\n',
                encoding="utf-8",
            )
            (root / "apps/teshi-new-tool/Cargo.toml").write_text(
                '[package]\nname = "teshi-new-tool"\nversion = "0.1.0"\n',
                encoding="utf-8",
            )
            (root / "apps/teshi-new-tool/src/main.rs").write_text("fn main() {}\n", encoding="utf-8")
            (root / ".github/workflows/release.yml").write_text(
                "cargo build --bin teshi\n",
                encoding="utf-8",
            )
            errors = acp_gates.check_release_app_packaging(root)
            self.assertTrue(any("teshi-new-tool" in e for e in errors), errors)


class LocalAcpGateTests(unittest.TestCase):
    def test_impact_detection_matches_acp_and_skips_unrelated(self) -> None:
        should_run, matches = local_acp_gate.find_acp_impacting_files(
            ["README.md", "apps/teshi-im-bridge/src/main.rs"]
        )
        self.assertTrue(should_run)
        self.assertEqual(matches, ["apps/teshi-im-bridge/src/main.rs"])

        should_run, matches = local_acp_gate.find_acp_impacting_files(
            ["README.md", "doc/keybindings.md"]
        )
        self.assertFalse(should_run)
        self.assertEqual(matches, [])

        # Unknown git diff fails closed.
        should_run, _ = local_acp_gate.find_acp_impacting_files(None)
        self.assertTrue(should_run)

    def test_resolves_config_from_env_and_json_file(self) -> None:
        env_cfg = local_acp_gate.resolve_live_acp_config(
            env={"TESHI_LIVE_ACP_PROGRAM": "/opt/fake-acp", "TESHI_LIVE_ACP_ARGS_JSON": '["acp"]'}
        )
        assert env_cfg is not None
        self.assertEqual(env_cfg["program"], "/opt/fake-acp")
        self.assertEqual(env_cfg["args_json"], '["acp"]')

        with tempfile.TemporaryDirectory() as tmp:
            cfg_path = Path(tmp) / "live-acp.json"
            cfg_path.write_text(
                json.dumps({"program": "/opt/local-agent", "args": ["acp", "--stdio"], "timeout_secs": 90}),
                encoding="utf-8",
            )
            file_cfg = local_acp_gate.resolve_live_acp_config(env={}, config_file=cfg_path)
            assert file_cfg is not None
            self.assertEqual(file_cfg["program"], "/opt/local-agent")
            self.assertEqual(file_cfg["args_json"], '["acp", "--stdio"]')
            self.assertEqual(file_cfg["timeout_secs"], "90")

            bad_path = Path(tmp) / "bad.json"
            bad_path.write_text(json.dumps({"program": ""}), encoding="utf-8")
            with self.assertRaises(ValueError):
                local_acp_gate.resolve_live_acp_config(env={}, config_file=bad_path)

    def test_fails_closed_locally_when_unconfigured_and_skips_in_ci(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            missing_cfg = Path(tmp) / "missing.json"
            # Without config in local mode (--mode always), must fail closed.
            old_ci = local_acp_gate.os.environ.pop("CI", None)
            old_gha = local_acp_gate.os.environ.pop("GITHUB_ACTIONS", None)
            old_prog = local_acp_gate.os.environ.pop("TESHI_LIVE_ACP_PROGRAM", None)
            old_skip = local_acp_gate.os.environ.pop("TESHI_ALLOW_SKIP_LIVE_ACP", None)
            try:
                rc = local_acp_gate.main(["--mode", "always", "--config", str(missing_cfg)])
                self.assertEqual(rc, 1)

                local_acp_gate.os.environ["TESHI_ALLOW_SKIP_LIVE_ACP"] = "1"
                rc = local_acp_gate.main(["--mode", "always", "--config", str(missing_cfg)])
                self.assertEqual(rc, 0)
                local_acp_gate.os.environ.pop("TESHI_ALLOW_SKIP_LIVE_ACP", None)

                local_acp_gate.os.environ["CI"] = "true"
                rc = local_acp_gate.main(["--mode", "always", "--config", str(missing_cfg)])
                self.assertEqual(rc, 0)
            finally:
                for key, val in (
                    ("CI", old_ci),
                    ("GITHUB_ACTIONS", old_gha),
                    ("TESHI_LIVE_ACP_PROGRAM", old_prog),
                    ("TESHI_ALLOW_SKIP_LIVE_ACP", old_skip),
                ):
                    if val is None:
                        local_acp_gate.os.environ.pop(key, None)
                    else:
                        local_acp_gate.os.environ[key] = val


class PrivateTermsGateTests(unittest.TestCase):
    def test_real_repo_passes_private_terms_gate(self) -> None:
        self.assertEqual(private_terms.check_repo(ROOT), [])

    def test_flags_personal_home_paths_and_allows_generic_placeholders(self) -> None:
        ok = private_terms.scan_text(
            "src/example.rs",
            'let p = "/home/user/project";\nlet w = "C:\\\\Users\\\\alice\\\\work";\n',
            [],
            current_user="user",
        )
        self.assertEqual(ok, [])

        bad = private_terms.scan_text(
            "src/example.rs",
            (
                f'let p = "{"/home/" + "realdev" + "/secret"}";\n'
                f'let w = "{"C:/Users/" + "realdev" + "/file"}";\n'
                f'let w2 = "{"C:\\\\users\\\\" + "realdev" + "\\\\escaped"}";\n'
            ),
            [],
            current_user="realdev",
        )
        self.assertEqual(len(bad), 3, bad)
        self.assertIn("realdev", bad[0])
        self.assertIn("realdev", bad[2])

    def test_flags_terms_from_local_forbidden_terms_file(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            terms_file = Path(tmp) / "forbidden-terms.txt"
            terms_file.write_text(
                "# Local private agent names\nSECRET_LOCAL_TOOL\nregex:private[-_]endpoint\n",
                encoding="utf-8",
            )
            patterns = private_terms.load_forbidden_patterns(terms_file)
            self.assertEqual(len(patterns), 2)
            hits = private_terms.scan_text(
                "doc/test.md",
                "Normal text\nCall secret_local_tool here\nAnd private-endpoint too\n",
                patterns,
            )
            self.assertEqual(len(hits), 2, hits)
            self.assertIn("doc/test.md:2", hits[0])
            self.assertIn("doc/test.md:3", hits[1])


if __name__ == "__main__":
    unittest.main()
