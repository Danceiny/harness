"""A target accepts only the trialled revision rule under a matching contract."""
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import org_stage as org
import ver_stage


class OrganizationTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.row = ver_stage.replay(dict(case_id="H04", expected="current", observed="stale"))

    def test_only_approved_assets_travel(self):
        path, digest = org.export(dict(self.row, private_note="source-only"), self.root)
        self.assertNotIn("source-only", path.read_text())
        self.assertNotIn("baseline", org.x1.load_bundle(path)["items"]["items/regression/case.json"])
        other = ver_stage.replay(dict(case_id="H04", expected="current", observed="older"))
        self.assertNotEqual(digest, org.export(other, self.root)[1])

    def test_different_candidate_cannot_reuse_trial(self):
        self.row["candidate"]["id"] = "untested"
        with self.assertRaisesRegex(ValueError, "does not match"):
            org.export(self.row, self.root)

    def test_incompatible_target_never_starts_the_checker(self):
        path, _ = org.export(self.row, self.root)
        pack = org.offer(path, self.root)
        target = self.root / "target"
        target.mkdir()
        with patch.object(org.subprocess, "run") as run:
            self.assertIsNone(org.trial(pack, target, "compatible-range/v1"))
            run.assert_not_called()
        self.assertEqual(list(target.iterdir()), [])
        (pack / "contract.json").write_text('{"requires":"compatible-range/v1"}')
        with self.assertRaisesRegex(org.x2.PackError, "tampered"):
            org.trial(pack, target, "compatible-range/v1")
