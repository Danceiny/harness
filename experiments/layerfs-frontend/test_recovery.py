import json
from pathlib import Path
import shutil
import tempfile
import unittest

from recovery import recover


class RecoveryTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.paths = [Path(temp.name) / str(i) for i in range(3)]
        for path in self.paths:
            path.mkdir()
        self.snapshot = Path(temp.name) / 'checkpoint'

    def commit(self, i):
        shutil.copytree(self.paths[i], self.snapshot)

    def discard(self, i):
        self.assertTrue(next(self.paths[i].iterdir()).read_bytes().endswith(b'~tail'))
        shutil.rmtree(self.paths[i])

    def mount(self, i):
        shutil.copytree(self.snapshot, self.paths[i])

    def test_writer_death_then_explicit_discard(self):
        result = recover(self.paths, self.commit, self.discard, self.mount)
        self.assertEqual(result['siblings_checked'], 2)
        self.assertNotIn(str(self.snapshot.parent), json.dumps(result))
        self.assertTrue(result['tail_visible_after_kill'])
        self.assertTrue(result['checkpoint_restored'])

    def test_retained_tail_fails(self):
        with self.assertRaisesRegex(RuntimeError, 'checkpoint mismatch'):
            recover(self.paths, self.commit, lambda i: None, lambda i: None)

    def test_sibling_damage_fails(self):
        def broken_mount(i):
            self.mount(i)
            next(self.paths[1].iterdir()).write_bytes(b'changed')

        with self.assertRaisesRegex(RuntimeError, 'sibling marker'):
            recover(self.paths, self.commit, self.discard, broken_mount)
