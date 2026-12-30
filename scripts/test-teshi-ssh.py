"""Regression tests for the local Teshi SSH client. No desktop or SSH required."""

import io
import runpy
import unittest
from pathlib import Path
from unittest.mock import patch

client = runpy.run_path(str(Path(__file__).with_name("teshi-ssh")))


class ClientTest(unittest.TestCase):
    def test_only_paired_markers_are_removed_at_every_chunk_boundary(self):
        token = "a" * 32
        prefix = b"\x1b]teshi-ime;" + token.encode() + b";"
        other = b"\x1b]teshi-ime;" + b"b" * 32 + b";N\x07"
        unchanged = "双拼".encode() + b"\x1b[2J\xff" + other + prefix + b"X\x07"
        data = prefix + b"N\x07" + unchanged + prefix + b"T\x07" + prefix[:5]
        for split in range(1, len(data)):
            chunks = iter((data[:split], data[split:], b""))
            source = io.BytesIO()
            source.read1 = lambda size: next(chunks)
            output = io.BytesIO()
            events = []
            client["relay"](source, output, token, events.append)
            self.assertEqual(events, [b"N", b"T"])
            self.assertEqual(output.getvalue(), unchanged + prefix[:5])

    def test_manual_choice_focus_and_teardown(self):
        current = b"2"

        def fcitx(*args):
            nonlocal current
            if args:
                current = {"-o": b"2", "-c": b"1"}[args[0]]
            return current

        ime = client["InputMethod"](False)
        with patch.dict(ime.update.__globals__, fcitx=fcitx):
            ime.update(b"N")
            self.assertEqual(current, b"1")
            ime.update(b"T")
            self.assertEqual(current, b"2")
            current = b"1"
            ime.update(b"N")
            ime.update(b"T")
            self.assertEqual(current, b"1")
            ime.update(b"Q")
            self.assertEqual(current, b"2")
            ime.update(b"N")
            ime.update(b"B")
            ime.update(b"Q")
            self.assertEqual(current, b"1")


if __name__ == "__main__":
    unittest.main()
