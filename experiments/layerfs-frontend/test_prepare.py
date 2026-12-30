import concurrent.futures
from pathlib import Path
import tempfile
import threading
import time
import unittest
from unittest.mock import patch

from prepare import ensure


class PrepareTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name) / "state"
        self.src = self.root.parent / "src"
        self.src.mkdir()
        self.lock = self.src / "package-lock.json"
        self.lock.write_text("v1")
        runtime = patch("prepare._runtime", return_value=["abi1"])
        self.runtime = runtime.start()
        self.addCleanup(runtime.stop)

    def run_once(self, fn):
        return ensure(self.root, self.src, fn)

    def test_concurrent(self):
        calls = []
        start = threading.Barrier(6)

        def produce():
            calls.append(1)
            time.sleep(.05)

        def worker(_):
            start.wait(timeout=10)
            return self.run_once(produce)

        with concurrent.futures.ThreadPoolExecutor(6) as pool:
            keys = list(pool.map(worker, range(6)))
        self.assertEqual(calls, [1])
        self.assertEqual(len(set(keys)), 1)

    def test_ignored_and_changed(self):
        key = self.run_once(lambda: None)
        for name in ["node_modules", "dist", ".git"]:
            directory = self.src / name
            directory.mkdir()
            (directory / "output").write_text("ignored")
        self.assertEqual(key, self.run_once(self.fail))
        self.lock.write_text("v2")
        with self.assertRaises(RuntimeError):
            self.run_once(self.fail)
        self.lock.write_text("v1")
        self.runtime.return_value = ["abi2"]
        with self.assertRaises(RuntimeError):
            self.run_once(self.fail)

    def test_install_command_is_part_of_identity(self):
        from bench import install
        from prepare import INSTALL
        self.run_once(lambda: None)
        with patch("prepare.INSTALL", INSTALL + ("--omit=dev",)) as changed:
            with patch("bench.run") as run:
                install(self.src)
                run.assert_called_once_with(*changed, cwd=self.src)
            with self.assertRaises(RuntimeError):
                self.run_once(self.fail)

    def test_runtime_drift_cannot_publish(self):
        with self.assertRaises(RuntimeError):
            self.run_once(lambda: setattr(self.runtime, "return_value", ["abi2"]))
        self.assertFalse((self.root / ".prepare.ready").exists())
        self.assertEqual(self.run_once(lambda: None), self.run_once(self.fail))

    def test_partial_failure(self):
        with self.assertRaises(ZeroDivisionError):
            self.run_once(lambda: 1 / 0)
        with self.assertRaises(RuntimeError):
            self.run_once(lambda: self.lock.write_text("v2"))
        self.assertEqual(self.run_once(lambda: None), self.run_once(self.fail))

    def test_reject_symlink(self):
        (self.src / "link").symlink_to(self.lock)
        with self.assertRaises(ValueError):
            self.run_once(self.fail)


if __name__ == "__main__":
    unittest.main()
