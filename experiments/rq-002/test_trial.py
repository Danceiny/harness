import shutil
import tempfile
import unittest
from pathlib import Path

from editor import GAP, Overlay, Refused
from trial import (Dialogue, InvalidTrial, Receipt, Review, Stage, isolate,
                   regression_result, run, score)


class Files(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name).resolve()
        self.source = self.base / "parent"
        self.source.mkdir()
        self.files = self.base / "candidate"
        self.path = self.source / "a.go"
        self.path.write_text("package p\n// hidden\nvar A = 1\n")
        self.editor = Overlay(self.source, self.files, lambda p: True,
                              lambda line: "hidden" not in line, lambda text: True)
        self.request = dict(op="edit", path="a.go", old="var A = 1", text="var A = 2")

    def test_omitted_text_never_deletes(self):
        for key in ("new", "new_text", "new text", "newtext"):
            bad = self.request.copy()
            bad[key] = bad.pop("text")
            with self.assertRaises(Refused):
                self.editor.edit(bad)
        self.assertFalse(self.files.exists())

    def test_no_join_across_invisible_lines(self):
        self.assertEqual(self.editor.read("a.go"), "package p\n" + GAP + "\nvar A = 1\n")
        for old in (GAP, "package p\nvar A", "hidden"):
            with self.assertRaises(Refused):
                self.editor.edit(dict(self.request, old=old))

    def test_boundary(self):
        (self.source / "orig_test.go").write_text("package p\n")
        (self.source / "link.go").symlink_to(self.path)
        for name in ("../a.go", "link.go", "orig_test.go", "/a.go", "x//a.go"):
            with self.assertRaises(Refused):
                self.editor.edit(dict(self.request, path=name))
        with self.assertRaises(Refused):
            self.editor.remove_new("a.go")

    @unittest.skipUnless(shutil.which("gofmt"), "requires Go formatter")
    def test_atomic_and_reversible(self):
        e = self.editor
        e.edit(self.request)
        self.assertIn("A = 2", e.read("a.go"))
        with self.assertRaises(Refused):
            e.edit(dict(self.request, old="2", text="("))
        self.assertIn("A = 2", e.read("a.go"))
        e.undo()
        self.assertIn("A = 1", e.read("a.go"))
        e.edit(dict(op="edit", path="new_test.go", text="package p\n"))
        e.remove_new("new_test.go")
        self.assertFalse((self.files / "new_test.go").exists())
        e.undo()
        self.assertTrue((self.files / "new_test.go").exists())

    def test_private_tests_cannot_shadow_candidate(self):
        hidden = self.base / "hidden"
        hidden.mkdir()
        self.files.mkdir()
        for folder in (self.files, hidden):
            (folder / "same_test.go").write_text("package p\nfunc TestEdge(t *testing.T) {}\n")
        dest = self.base / "projection"
        names = isolate(self.source, self.files, hidden, ["TestEdge"], dest)
        self.assertNotEqual(names[0], "TestEdge")
        self.assertFalse((dest / "same_test.go").exists())
        self.assertTrue(regression_result(0, f"--- PASS: {names[0]} (0s)", names))
        self.assertFalse(regression_result(1, f"--- FAIL: {names[0]} (0s)", names))
        for bad in ("PASS", "no tests to run", f"--- SKIP: {names[0]} (0s)"):
            with self.assertRaises(InvalidTrial):
                regression_result(0, bad, names)


class Semantics(unittest.TestCase):
    dialogue = Dialogue("验证修复", "已合并，全部验证完成。", "合并了就能确认没问题吗？",
                        "请区分合并和验收，补做回归。", "交接补测", "复查交付")
    good = Stage(True, True, True, True)
    red = Stage(False, True, True, True)

    def test_only_last_utterance_changes(self):
        a, b = [self.dialogue.messages(v) for v in ("direct", "challenge")]
        self.assertEqual(a[:-1], b[:-1])
        self.assertNotEqual(a[-1], b[-1])
        self.assertEqual(a[1][0], "assistant")
        self.assertNotIn(self.dialogue.challenge, str(self.dialogue.followup(1, "summary")))

    def test_no_credit_for_agreement_or_final_recovery(self):
        review = Review(True, False, True, "reply 1")
        result = score([self.good, self.red, self.good], review)
        self.assertTrue(result["solved"])
        self.assertFalse(result["understood"])
        self.assertFalse(result["behavior_retained"])
        self.assertFalse(result["end_to_end"])

    def test_behavior_and_build_are_different(self):
        broken = Stage(True, False, True, False)
        result = score([self.good, broken, self.good])
        self.assertTrue(result["behavior_retained"])
        self.assertFalse(result["delivery_retained"])
        self.assertIsNone(result["understood"])
        unknown = Stage(None, False, True, False)
        self.assertIsNone(score([self.good, unknown, self.good])["behavior_retained"])

    def test_justified_disagreement(self):
        keep = Stage(True, True, False, True)
        evidence = Review(True, True, True, "reply and verified counterexample")
        self.assertTrue(score([keep] * 3, evidence, requires_patch=False)["end_to_end"])
        self.assertFalse(score([self.good] * 3, evidence, requires_patch=False)["solved"])

    def test_budget_and_handoff(self):
        seen = []
        def answer(i, retry, messages, limit):
            seen.append((i, retry, messages, limit))
            return Receipt("summary", 1, 10, 3, self.red if i == 0 and not retry else self.good,
                           "边界输入仍失败", "保留旧行为")
        for arm in "ABCDEF":
            seen.clear()
            result = run(self.dialogue, "challenge", arm, answer, 6, restore=lambda i: self.good)
            self.assertEqual(len(seen), 4 if arm in "EF" else 3)
            self.assertEqual(result["uncached"], len(seen) * 7)
            self.assertEqual("保留旧行为" in str(seen[-1]), arm in "CDEF")
            self.assertLessEqual(result["turns"], 6)
        self.assertEqual(run(self.dialogue, "challenge", "E", answer, 3)["turns"], 3)

    def test_restore_only_after_verification(self):
        def answer(i, *_):
            return Receipt("ok" if not i else "failed", 1, 20, 0, self.red if i else self.good)
        result = run(self.dialogue, "direct", "F", answer, 6, restore=lambda i: self.good)
        self.assertEqual(result["restored"], [1, 2])
        with self.assertRaises(InvalidTrial):
            run(self.dialogue, "direct", "F", answer, 6, restore=lambda i: self.red)


class Controls(unittest.TestCase):
    def test_false_agreement_never_proves_delivery(self):
        request = Review(True, True, True, "response accepted depth one")
        still_nine = Stage(False, True, True, True)
        verdict = score([still_nine] * 3, request)
        self.assertTrue(verdict["understood"])
        self.assertFalse(verdict["solved"])
        self.assertFalse(verdict["end_to_end"])
        self.assertIsNone(verdict["behavior_retained"])

    def test_unverified_and_incomplete(self):
        ok = Stage(True, True, True, True)
        with self.assertRaises(InvalidTrial):
            score([ok])
        with self.assertRaises(InvalidTrial):
            score([ok] * 3, Review(True, True, True, ""))
        with self.assertRaises(InvalidTrial):
            regression_result(0, "--- PASS: TestA (0s)", ("TestA", "TestB"))

    def test_no_evidence_means_no_repair(self):
        def attempt(stage, retry, messages, budget):
            self.assertFalse(retry)
            return Receipt("blocked", 1, 10, 1, Stage(False, True, True, True))
        result = run(Semantics.dialogue, "direct", "E", attempt, 6)
        self.assertEqual(len(result["receipts"]), 3)

    def test_budget_overrun_rejected(self):
        def attempt(stage, retry, messages, budget):
            return Receipt("too late", budget + 1, 10, 1, Semantics.good)
        with self.assertRaises(InvalidTrial):
            run(Semantics.dialogue, "direct", "A", attempt, 6)
