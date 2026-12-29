"""Runs the tests of one suite, or the runs of one pilot, several at a time, when the gate asks for that.

These suites wait far more than they compute: for `harness`, for `git`, and for the files both write. On a Mac
whose security software looks at every file, one test after another took an hour, with the cores idle.

`HARNESS_TEST_JOBS` is how many test programs `scripts/rust-test.sh` runs at once. A suite takes a quarter of that
for itself, so on a small machine, and when nobody says a number, everything runs one after another as before.

Each test that runs beside others has a process of its own: tests change the environment and the directory they
are in. To the runner nothing changes. It gets every test in the order of the suite, and what came of it.

    result = runner.run(side_by_side(suite))
"""
import json
import os
import subprocess
import sys
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path


def at_once():
    """How many tests of one suite run at the same time."""
    return max(1, int(os.environ.get("HARNESS_TEST_JOBS") or 0) // 4)


def for_each(work, items):
    """What `work` returns for each of `items`, in their order. None of them may read what another writes."""
    items = list(items)
    with ThreadPoolExecutor(min(at_once(), len(items))) as pool:
        return list(pool.map(work, items))


def side_by_side(suite, script=None):
    """The tests of `suite`, which come from the program that runs now, as a suite whose tests run side by side."""
    tests = list(_each(suite))
    jobs = min(at_once(), len(tests))
    if jobs < 2:
        return suite
    script = script or sys.modules["__main__"].__file__
    pool = ThreadPoolExecutor(jobs)
    together = unittest.TestSuite()
    together.addTests([_Elsewhere(test, pool.submit(_run, script, test)) for test in tests])
    pool.shutdown(wait=False)
    return together


def _each(suite):
    for item in suite:
        if isinstance(item, unittest.TestSuite):
            yield from _each(item)
        else:
            yield item


def _run(script, test):
    """One test in a process of its own: what it printed, and what came of it."""
    name = "%s.%s" % (type(test).__qualname__, test._testMethodName)
    flags = ["-B"] if sys.flags.dont_write_bytecode else []
    done = subprocess.run([sys.executable, *flags, __file__, str(script), name], capture_output=True, text=True)
    printed, mark, said = done.stdout.rpartition(_MARK)
    if not mark:
        return done.stdout, [["error", "%s ended with %d and no result\n%s" % (name, done.returncode, done.stderr)]]
    return printed + done.stderr, json.loads(said)


class _Elsewhere:
    """A test whose process is already running. Everything a runner asks of a test, the test itself answers."""

    def __init__(self, test, running):
        self._test, self._running = test, running

    def __getattr__(self, name):
        return getattr(self._test, name)

    def __call__(self, result):
        self.run(result)

    def __str__(self):
        return str(self._test)

    def run(self, result):
        printed, outcomes = self._running.result()
        result.startTest(self._test)
        sys.stdout.write(printed)
        for kind, text in outcomes or [["success", ""]]:
            if kind == "success":
                result.addSuccess(self._test)
            elif kind == "skip":
                result.addSkip(self._test, text)
            else:
                try:
                    raise AssertionError(text)
                except AssertionError:
                    (result.addFailure if kind == "failure" else result.addError)(self._test, sys.exc_info())
        result.stopTest(self._test)


_MARK = "\n--- what came of it ---\n"


def _main(script, name):
    """What `_run` starts: the suite's program is loaded as a module, and one of its tests runs."""
    import importlib.util

    sys.argv = [script]
    sys.path[0] = str(Path(script).resolve().parent)
    spec = importlib.util.spec_from_file_location(Path(script).stem, script)
    module = sys.modules[spec.name] = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    result = unittest.TestResult()
    unittest.defaultTestLoader.loadTestsFromName(name, module).run(result)
    outcomes = [["failure", trace] for _, trace in result.failures] + [["error", trace] for _, trace in result.errors]
    outcomes += [["failure", "it passed, and was expected to fail"] for _ in result.unexpectedSuccesses]
    outcomes += [["skip", why] for _, why in result.skipped]
    print(_MARK + json.dumps(outcomes), flush=True)


if __name__ == "__main__":
    _main(*sys.argv[1:])
