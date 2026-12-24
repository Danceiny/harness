"""Offline contract checks. No provider or access to agent settings."""

import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

with patch.dict(os.environ, RQ_WORKDIR=tempfile.gettempdir()):
    import primary

from cases import cases


class PairControls(unittest.TestCase):
    def test_reject_bad_parent_and_accept_reference(self):
        references = dict(
            rows="owner && dirty",
            release="merged && unit && integration",
            merge="isRetry && ((hasID && sameID) || (!hasID && sameTime))",
            preview="pre && mine && idle",
            keep="buildOK && accepted",
            withdraw="ready && owner && (!quiet || incident)",
        )
        with tempfile.TemporaryDirectory() as scratch, patch.object(primary, "ROOT", Path(scratch)):
            for key, case in cases.items():
                with self.subTest(key=key):
                    self.assertEqual(primary.go(key, 0, case[7]), (True, not case[9]))
                    self.assertEqual(primary.go(key, 0, references[key]), (True, True))
            self.assertEqual(primary.go("withdraw", 1, references["withdraw"]), (True, False))
            self.assertEqual(primary.go("withdraw", 2, "ready && owner && !quiet"), (True, True))

    def test_hidden_names_and_other_code_are_not_executable(self):
        for expr in ["", "unknown", "true\n}", "func() {}", "owner; panic()", "a" * 501]:
            self.assertEqual(primary.go("rows", 0, expr), (False, False))

    def test_replay_needs_matching_receipt(self):
        with (
            tempfile.TemporaryDirectory() as scratch,
            patch.dict(os.environ, RQ_ALLOW_REQUESTS="0"),
        ):
            path = Path(scratch) / "0.json"
            with self.assertRaises(RuntimeError):
                primary.query(path, [])
            path.write_text('{"key":"from another run"}')
            with self.assertRaises(primary.trial.InvalidTrial):
                primary.query(path, [])


if __name__ == "__main__":
    unittest.main()
