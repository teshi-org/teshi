"""Publication fixtures run without modifying a real installation."""

import json
from pathlib import Path
import tempfile
import tomllib
import unittest
import sys
from unittest.mock import patch

import update_manifest as manifest

# Publication fixtures follow the workspace version so a version bump does not
# leave the identity contract asserting against a stale tag.
VERSION = tomllib.loads(
    (Path(__file__).resolve().parents[1] / "Cargo.toml").read_text(encoding="utf-8")
)["workspace"]["package"]["version"]
STABLE_TAG = f"v{VERSION}"
NIGHTLY_TAG = f"{STABLE_TAG}-nightly.20260908.aaaaaaa"


class UpdateManifestTests(unittest.TestCase):
    def test_nightly_number_is_exported_for_binary_build(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "identity.json"
            github_env = Path(directory) / "github-env"
            with patch.dict("os.environ", {"TESHI_RELEASE_TIMESTAMP": "2026-09-08T01:02:03Z", "TESHI_NIGHTLY_RELEASE_NUMBER": "101", "GITHUB_ENV": str(github_env)}), \
                 patch.object(sys, "argv", ["update_manifest.py", "identity", "--tag", NIGHTLY_TAG, "--sequence", "99", "--output", str(output)]), \
                 patch.object(manifest.subprocess, "check_output", return_value="a" * 40):
                manifest.main()
            exported = github_env.read_text(encoding="utf-8")
            self.assertIn("TESHI_NIGHTLY_NUMBER=101\n", exported)
            self.assertIn("TESHI_BUILD_SEQUENCE=99\n", exported)
            self.assertIn("TESHI_BUILD_DATE=20260908\n", exported)

    @patch.dict("os.environ", {"TESHI_RELEASE_TIMESTAMP": "2026-09-08T01:02:03Z"})
    def test_build_identity_and_nightly_tag(self):
        sha = "a" * 40
        stable = manifest.identity(STABLE_TAG, sha, 10)
        nightly = manifest.identity(NIGHTLY_TAG, sha, 11)
        self.assertEqual(stable["channel"], "stable")
        self.assertEqual(nightly["build_sequence"], 11)
        self.assertEqual(stable["git_sha"], nightly["git_sha"])
        for tag, commit, sequence in [(STABLE_TAG, "a" * 7, 1), (STABLE_TAG, sha, 0), (f"{STABLE_TAG}-nightly.20260908.bbbbbbb", sha, 1)]:
            with self.assertRaises(ValueError):
                manifest.identity(tag, commit, sequence)

    def test_bundle_requires_desktop_and_excludes_self_hash(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name in ("teshi.exe", "teshi-update-helper.exe"):
                (root / name).write_bytes(b"executable")
            with self.assertRaises(ValueError):
                manifest.bundle(root, {}, manifest.TARGETS[0], "portable")
            (root / "teshi-im-bridge.exe").write_bytes(b"im-bridge")
            with self.assertRaises(ValueError):
                manifest.bundle(root, {}, manifest.TARGETS[0], "portable")
            (root / "teshi-desktop.exe").write_bytes(b"desktop")
            result = manifest.bundle(root, {}, manifest.TARGETS[0], "portable")
            self.assertEqual(len(result["files"]), 4)
            self.assertNotIn(manifest.MANIFEST, [f["path"] for f in result["files"]])
            self.assertEqual(json.loads((root / manifest.MANIFEST).read_text()), result)

    def test_windows_exe_bundle_can_omit_desktop_for_nightly_cli(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "bin").mkdir()
            for name in ("teshi.exe", "teshi-update-helper.exe", "teshi-im-bridge.exe"):
                (root / "bin" / name).write_bytes(b"executable")
            result = manifest.bundle(root, {}, manifest.TARGETS[0], "exe", require_desktop=False)
            self.assertEqual(
                [file["path"] for file in result["files"]],
                [
                    "bin/teshi-im-bridge.exe",
                    "bin/teshi-update-helper.exe",
                    "bin/teshi.exe",
                ],
            )

    def test_publication_requires_every_target_and_checksums_manifest(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with self.assertRaises(FileNotFoundError):
                manifest.release(root, {}, STABLE_TAG)
            for target in manifest.TARGETS:
                ext = "zip" if "windows" in target else "tar.gz"
                (root / f"teshi-{STABLE_TAG}-{target}.{ext}").write_bytes(b"fixture")
            (root / f"teshi-{STABLE_TAG}-x64.msi").write_bytes(b"msi fixture")
            (root / f"teshi-{STABLE_TAG}-x64-setup.exe").write_bytes(b"setup fixture")
            manifest.release(root, {}, STABLE_TAG)
            self.assertIn("update-manifest.json", (root / "SHA256SUMS").read_text())
            self.assertIn(f"teshi-{STABLE_TAG}-x64-setup.exe", (root / "SHA256SUMS").read_text())
            self.assertEqual(len(json.loads((root / "update-manifest.json").read_text())["assets"]), 5)
            manifest.verify_release(root)
            (root / f"teshi-{STABLE_TAG}-x64.msi").write_bytes(b"tampered")
            with self.assertRaises(ValueError):
                manifest.verify_release(root)

    def test_publication_can_include_only_the_windows_setup_exe(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / f"teshi-{STABLE_TAG}-x64-setup.exe").write_bytes(b"setup fixture")
            manifest.release(root, {}, STABLE_TAG, include=("exe",))
            assets = json.loads((root / "update-manifest.json").read_text())["assets"]
            self.assertEqual([asset["kind"] for asset in assets], ["exe"])
            self.assertEqual(
                [asset["name"] for asset in assets],
                [f"teshi-{STABLE_TAG}-x64-setup.exe"],
            )
            self.assertIn(f"teshi-{STABLE_TAG}-x64-setup.exe", (root / "SHA256SUMS").read_text())
            self.assertNotIn(".msi", (root / "SHA256SUMS").read_text())
            manifest.verify_release(root)


if __name__ == "__main__":
    unittest.main()
