import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from workspace import Build, Service, replay


class BudgetTest(unittest.TestCase):
    def test_short_regression_and_caps(self):
        jobs = [Build('a', 'one', 0, 200, 400), Build('b', 'one', 0, 100, 300),
                Build('c', 'two', 0, 100, 200),
                Build('quick', 'two', 0, 10, 10, ((5, 10), (10, 25)))]
        report = replay(jobs, 2, {'one': 1, 'two': 1})
        self.assertEqual(report['projects']['one'], {'prepare_ms': 300, 'build_ms': 700})
        self.assertEqual(report['error_ms']['quick'], -5)
        self.assertIsNone(report['error_ms']['a'])
        modes = report['policies']
        self.assertEqual(modes['direct']['peak'], 4)
        self.assertEqual(modes['fixed']['wait_ms']['quick'], 600)
        self.assertEqual(modes['adaptive']['wait_ms']['quick'], 0)
        self.assertEqual(modes['adaptive']['peak'], 2)
        self.assertEqual(modes['adaptive']['start_ms']['b'], 600)
        self.assertEqual(modes['adaptive']['start_ms']['c'], 20)
        self.assertGreater(modes['adaptive']['end_ms'], modes['direct']['end_ms'])

    def test_pressure_and_unknown_costs(self):
        jobs = [Build(str(i), str(i), 30, 1, 30, ((1, 2),)) for i in range(4)]
        result = replay(jobs, 4, {j.project: 1 for j in jobs},
                        [{'t': 0, 'level': 'critical'}, {'t': 20, 'level': 'critical'}])
        self.assertTrue(all(v is None for v in result['prediction_ms'].values()))
        self.assertEqual(set(result['policies']['adaptive']['wait_ms'].values()), {5000})
        self.assertEqual(result['policies']['fixed']['wait_ms']['0'], 0)
        with self.assertRaises(ValueError):
            replay(jobs, 4, {})

    def test_real_watcher_and_disk(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / 'repo'
            subprocess.run(['git', 'init', '-q', repo], check=True)
            watcher = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(600)'])
            def stop():
                watcher.terminate()
                watcher.wait(timeout=10)
            service = Service(repo, root, stop)
            try:
                service.cache.write(os.urandom(256 * 1024))
                for owner in ('a', 'a', 'b'):
                    service.acquire(owner)
                with self.assertRaises(ValueError):
                    service.release('unknown')
                service.release('a')
                service.release('b')
                self.assertIsNone(watcher.poll())
                self.assertEqual(service.reclaim(True)['reason'], 'leased')
                service.release('a')
                self.assertIsNotNone(watcher.poll())
                with self.assertRaises(ValueError):
                    service.acquire('late')
                dirty = repo / 'dirty'
                dirty.write_text('keep')
                self.assertEqual(service.reclaim(True)['reason'], 'dirty')
                self.assertEqual(dirty.read_text(), 'keep')
                dirty.unlink()
                preview = service.reclaim()
                self.assertEqual(preview['reason'], 'candidate')
                self.assertEqual(preview['released_bytes'], 0)
                actual = service.reclaim(True)
                self.assertGreater(actual['released_bytes'], 0)
                self.assertEqual(actual['released_bytes'], preview['allocated_bytes'])
                self.assertEqual(service.reclaim(True)['released_bytes'], 0)
                print('released_bytes', actual['released_bytes'])
            finally:
                if watcher.poll() is None:
                    stop()
                service.cache.close()


if __name__ == '__main__':
    unittest.main()
