import concurrent.futures
from pathlib import Path
import tempfile
import threading
import unittest
from unittest.mock import patch

from bench import prepare_project, inspect_parent


class DemandTest(unittest.TestCase):
    def test_parent_only(self):
        with patch('bench.run', return_value='-pin') as run:
            inspect_parent(Path('/unused'), Path('/base'), 2)
        self.assertEqual(run.call_count, 4)
        for call in run.call_args_list:
            self.assertEqual(call.args[0], 'git')
            self.assertNotIn('update', call.args)

    @patch('prepare._runtime', return_value=['mac', 'abi'])
    def test_waiter_retries_partial_import(self, runtime):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'export').mkdir()
            started = threading.Event()
            release = threading.Event()

            def import_project():
                (root / 'seed').mkdir()
                (root / 'lr').mkdir()

            def fail():
                import_project()
                started.set()
                self.assertTrue(release.wait(10))
                raise RuntimeError('interrupted')

            with concurrent.futures.ThreadPoolExecutor(2) as pool:
                first = pool.submit(prepare_project, root, fail)
                self.assertTrue(started.wait(10))
                second = pool.submit(prepare_project, root, import_project)
                release.set()
                with self.assertRaisesRegex(RuntimeError, 'interrupted'):
                    first.result()
                self.assertEqual(second.result(), prepare_project(root, self.fail))
            self.assertEqual(len(list(root.glob('failed-*/lr'))), 1)
            (root / 'export' / 'input').write_text('changed')
            with self.assertRaisesRegex(RuntimeError, 'inputs changed'):
                prepare_project(root, self.fail)
