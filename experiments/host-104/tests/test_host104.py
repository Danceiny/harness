#!/usr/bin/env python3
"""HOST-104 (#104) tests: immutable build cache reuse and lease-backed frontend services.

Covers:
  1. distinct environments cannot mix (ports, browser profiles, cookies);
  2. an active consumer keeps its lease;
  3. a crashed owner is reclaimed and leaves no unclaimed listener or process;
  4. a changed input misses the cache; a missing input misses;
  5. a read-only cache is reused across checkouts while writable output is not shared;
  6. reclaim never touches another engineer's or an unregistered process/path;
  7. an expired or released lease is reclaimed.

Run: python3 experiments/host-104/tests/test_host104.py
Prints `ok - <name>` lines and a final `host104 tests: N/N passed` summary.
Standard library only; no network; never the real home.
"""

from __future__ import annotations

import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
REPO = ROOT.parent.parent
sys.path.insert(0, str(ROOT))
sys.path.append(str(ROOT.parent))

import cache  # noqa: E402
import services  # noqa: E402
from side_by_side import side_by_side  # noqa: E402

BINARY = os.environ.get("HARNESS_BIN") or str(REPO / "target" / "debug" / "harness")


def make_source(root: Path, files: int = 6, tag: str = "v1") -> Path:
    source = root / "src"
    source.mkdir(parents=True, exist_ok=True)
    for index in range(files):
        (source / ("file%d.js" % index)).write_text(
            "export const %s%d = %d;\n" % (tag, index, index * 7919) * 40, encoding="utf-8"
        )
    (source / "main.js").write_text("import './file0.js';\n", encoding="utf-8")
    return source


def free_port() -> int:
    return services.free_port()


def wait_for(predicate, timeout: float = services.HANG_SECONDS) -> bool:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return True
        time.sleep(0.05)
    return False


# --- 4, 5: the immutable build cache ---------------------------------------------------------


class BuildCacheTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="host104-cache-"))
        self.source = make_source(self.root, files=5)
        self.cache = cache.BuildCache(self.root / "cache")

    def tearDown(self):
        cache.remove_tree(self.root)

    def test_a_changed_input_misses_and_the_same_inputs_hit(self):
        first = self.cache.build(self.source, self.root / "out-1", work=20000)
        self.assertEqual((first.status, first.compiled), ("miss", True))
        again = self.cache.build(self.source, self.root / "out-2", work=20000)
        self.assertEqual((again.status, again.compiled), ("hit", False))
        self.assertEqual(again.key, first.key)
        self.assertEqual(again.outputs, first.outputs)

        # Content change: a different key, a miss.
        (self.source / "file0.js").write_text("export const changed = 1;\n", encoding="utf-8")
        changed = self.cache.build(self.source, self.root / "out-3", work=20000)
        self.assertEqual((changed.status, changed.compiled), ("miss", True))
        self.assertNotEqual(changed.key, first.key)
        self.assertNotEqual(changed.outputs, first.outputs)

        # Adding a file is an input change too.
        (self.source / "extra.js").write_text("export const extra = 2;\n", encoding="utf-8")
        added = self.cache.build(self.source, self.root / "out-4", work=20000)
        self.assertEqual((added.status, added.compiled), ("miss", True))
        self.assertNotEqual(added.key, changed.key)

        # A rename with the same content is an input change: the path is in the key.
        (self.source / "extra.js").rename(self.source / "renamed.js")
        renamed = self.cache.build(self.source, self.root / "out-5", work=20000)
        self.assertEqual((renamed.status, renamed.compiled), ("miss", True))
        self.assertNotEqual(renamed.key, added.key)

    def test_flags_platform_toolchain_and_env_are_inputs(self):
        base = self.cache.build(self.source, work=20000)
        self.assertEqual(base.status, "miss")
        self.assertEqual(
            self.cache.build(self.source, flags="--minify", work=20000).status, "miss"
        )
        self.assertEqual(
            self.cache.build(self.source, platform_name="linux-x64", work=20000).status, "miss"
        )
        self.assertEqual(
            self.cache.build(
                self.source, toolchain=cache.default_toolchain(compiler="other/2"), work=20000
            ).status,
            "miss",
        )
        self.assertEqual(
            self.cache.build(self.source, env={"NODE_ENV": "production"}, work=20000).status,
            "miss",
        )
        # Same env again hits; a different value misses.
        self.assertEqual(
            self.cache.build(self.source, env={"NODE_ENV": "production"}, work=20000).status,
            "hit",
        )
        self.assertEqual(
            self.cache.build(self.source, env={"NODE_ENV": "development"}, work=20000).status,
            "miss",
        )

    def test_a_secret_environment_value_never_enters_the_key_or_the_entry(self):
        secret = "super-secret-token-value-123"
        first = self.cache.build(
            self.source, env={"NODE_ENV": "production", "API_TOKEN": secret}, work=20000
        )
        self.assertEqual(first.status, "miss")
        computed = self.cache.key(self.source, env={"NODE_ENV": "production", "API_TOKEN": secret})
        self.assertEqual(computed.public_env, {"NODE_ENV": "production"})
        self.assertEqual(computed.secret_env_names, ["API_TOKEN"])
        self.assertNotIn(secret, computed.key)
        self.assertNotIn(secret, json.dumps(computed.inputs))
        manifest = self.cache.lookup(first.key)
        self.assertIsNotNone(manifest)
        self.assertNotIn(secret, json.dumps(manifest))
        self.assertEqual(manifest["secret_env_names"], ["API_TOKEN"])
        # A different secret value is the same key (not an input); the same secret is a hit.
        other = self.cache.build(
            self.source, env={"NODE_ENV": "production", "API_TOKEN": "another-secret"}, work=20000
        )
        self.assertEqual((other.status, other.key), ("hit", first.key))

    def test_a_missing_input_misses_and_compiles_nothing(self):
        missing = self.cache.build(self.source, required=["must-exist.js"], work=20000)
        self.assertEqual((missing.status, missing.compiled), ("miss", False))
        self.assertIsNone(missing.key)
        self.assertIn("must-exist.js", missing.reason)
        absent = self.cache.build(self.root / "no-such-source", work=20000)
        self.assertEqual((absent.status, absent.compiled), ("miss", False))
        self.assertIsNone(absent.key)
        empty = self.root / "empty"
        empty.mkdir()
        blank = self.cache.build(empty, work=20000)
        self.assertEqual((blank.status, blank.compiled), ("miss", False))
        self.assertIsNone(blank.key)

    def test_a_failed_or_corrupt_producer_is_a_miss_and_never_a_partial_hit(self):
        failed = self.cache.build(self.source, self.root / "out-fail", work=20000, fail=True)
        self.assertEqual((failed.status, failed.compiled), ("failed", True))
        self.assertFalse(self.cache.entry_dir(failed.key).exists(), "a failed build publishes nothing")
        after = self.cache.build(self.source, self.root / "out-ok", work=20000)
        self.assertEqual((after.status, after.compiled), ("miss", True))
        # Corrupt one output of a published entry: the next build is a miss and republishes.
        entry = self.cache.entry_dir(after.key)
        target = entry / "main.js"
        os.chmod(target, 0o644)
        target.write_bytes(b"tampered")
        os.chmod(target, 0o444)
        repaired = self.cache.build(self.source, self.root / "out-repaired", work=20000)
        self.assertEqual((repaired.status, repaired.compiled), ("miss", True))
        self.assertEqual(repaired.key, after.key)
        self.assertEqual(self.cache.lookup(repaired.key)["outputs"], after.outputs)

    def test_concurrent_builders_of_one_key_compile_once(self):
        import concurrent.futures

        counter = self.root / "compiles.txt"
        source = make_source(self.root / "parallel", files=4, tag="p")
        cache_dir = cache.BuildCache(self.root / "cache-parallel")

        def build(index):
            return cache_dir.build(
                source, self.root / ("parallel-out-%d" % index), work=40000, counter=counter
            )

        with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
            results = list(pool.map(build, [0, 1, 2]))
        self.assertEqual(sorted(result.status for result in results), ["hit", "hit", "miss"])
        self.assertEqual(sum(1 for result in results if result.compiled), 1)
        lines = counter.read_text(encoding="utf-8").splitlines()
        self.assertEqual(len(lines), 1, "the compiler ran once for one key")
        self.assertEqual(len({result.key for result in results}), 1)

    def test_the_cache_is_immutable_and_reused_across_checkouts_with_local_writable_output(self):
        # Two checkouts with the same source: the second reuses the read-only entry.
        checkout_a = self.root / "checkout-a"
        checkout_b = self.root / "checkout-b"
        shutil.copytree(self.source, checkout_a / "src")
        shutil.copytree(self.source, checkout_b / "src")
        shared = cache.BuildCache(self.root / "shared-cache")
        counter = self.root / "compiles.txt"

        cold = shared.build(checkout_a / "src", checkout_a / "dist", work=30000, counter=counter)
        self.assertEqual((cold.status, cold.compiled), ("miss", True))
        warm = shared.build(checkout_b / "src", checkout_b / "dist", work=30000, counter=counter)
        self.assertEqual((warm.status, warm.compiled), ("hit", False))
        self.assertEqual(warm.key, cold.key)
        self.assertEqual(warm.outputs, cold.outputs)
        self.assertEqual(len(counter.read_text(encoding="utf-8").splitlines()), 1)

        # The entry is read-only: files 0444, directories 0555.
        entry = shared.entry_dir(cold.key)
        self.assertEqual(entry.stat().st_mode & 0o777, 0o555)
        for base, _dirs, files in os.walk(entry):
            for name in files:
                mode = (Path(base) / name).stat().st_mode & 0o777
                self.assertEqual(mode, 0o444, "%s is read-only" % name)

        # Writable outputs are checkout-local copies: not links into the cache, not shared.
        for checkout in (checkout_a, checkout_b):
            for relative in cold.outputs:
                path = checkout / "dist" / relative
                self.assertTrue(path.is_file())
                self.assertFalse(path.is_symlink())
                stat = path.stat()
                self.assertEqual(stat.st_nlink, 1, "%s is a private copy" % path)
                self.assertTrue(stat.st_mode & 0o200, "%s is writable" % path)
                self.assertEqual(cache.sha256_file(path), cold.outputs[relative])

        # Mutating one checkout's writable output touches neither the cache nor the other checkout.
        (checkout_a / "dist" / "main.js").write_bytes(b"checkout-a-local-edit")
        self.assertEqual(cache.sha256_file(checkout_b / "dist" / "main.js"), cold.outputs["main.js"])
        self.assertEqual(cache.sha256_file(entry / "main.js"), cold.outputs["main.js"])
        # A later build re-materializes fresh output from the intact cache.
        again = shared.build(checkout_a / "src", checkout_a / "dist", work=30000, counter=counter)
        self.assertEqual(again.status, "hit")
        self.assertEqual(cache.sha256_file(checkout_a / "dist" / "main.js"), cold.outputs["main.js"])


# --- 1, 2, 3, 6, 7: lease-backed resources through the real binary ---------------------------


class BinaryTest(unittest.TestCase):
    def setUp(self):
        if not os.path.exists(BINARY):
            self.skipTest("harness binary not built; set HARNESS_BIN or build target/debug/harness")


class CheckoutTest(BinaryTest):
    def test_checkout_keeps_the_git_wait_budget_in_the_scratch_environment(self):
        # Observe the real launches instead of making a slow git hold up every replay.
        with tempfile.TemporaryDirectory() as tmp, mock.patch.dict(os.environ, {"HARNESS_PATIENCE": "1"}):
            with mock.patch.object(subprocess, "run", wraps=subprocess.run) as launches:
                sandbox = services.Sandbox(BINARY, Path(tmp))
                sandbox.checkout("checkout-a")
                sandbox.checkout("checkout-b", project="checkout-a")
            commands = [launch.args[0][0] for launch in launches.call_args_list]
            self.assertIn(BINARY, commands)
            self.assertIn("git", commands)
            for launch in launches.call_args_list:
                with self.subTest(command=launch.args[0]):
                    env = launch.kwargs.get("env") or {}
                    self.assertEqual(env.get("HARNESS_PATIENCE"), str(services.HANG_SECONDS))
                    self.assertEqual(env.get("HOME"), str(sandbox.user_home))
                    self.assertEqual(env.get("GIT_CONFIG_GLOBAL"), "/dev/null")
                    self.assertEqual(env.get("GIT_CONFIG_NOSYSTEM"), "1")


class LeaseSandboxTest(BinaryTest):
    def setUp(self):
        super().setUp()
        self.root = Path(tempfile.mkdtemp(prefix="host104-lease-"))
        self.sandbox = services.Sandbox(BINARY, self.root)
        self.services = services.Services(self.sandbox)
        self.checkout = self.sandbox.checkout("checkout-a")

    def tearDown(self):
        self.sandbox.release_all(checkout="checkout-a")
        try:
            for name in list(self.sandbox.checkouts):
                self.sandbox.release_all(checkout=name)
        except Exception:
            pass
        self.sandbox.close()

    # --- 1: distinct environments cannot mix ------------------------------------------------

    def test_a_port_leased_for_one_environment_is_not_shared_with_another(self):
        task = self.sandbox.task("Port isolation")
        port = free_port()
        dev = self.services.reserve_port(task=task, checkout="checkout-a", env="dev", port=port)
        self.assertEqual(dev["env"], "dev")
        self.assertEqual(dev["task"], task)
        self.assertEqual(dev["root"], os.path.realpath(self.checkout))
        self.assertEqual(dev["ref"], "port:%d" % port)

        with self.assertRaises(services.IsolationError) as caught:
            self.services.reserve_port(task=task, checkout="checkout-a", env="staging", port=port)
        self.assertIn("dev", str(caught.exception))
        self.assertIn("staging", str(caught.exception))
        # The same environment and task cannot lease it twice either.
        with self.assertRaises(services.IsolationError):
            self.services.reserve_port(task=task, checkout="checkout-a", env="dev", port=port)
        # A different environment gets a different port.
        staging = self.services.reserve_port(task=task, checkout="checkout-a", env="staging")
        self.assertNotEqual(staging["ref"], dev["ref"])
        self.assertEqual(staging["env"], "staging")
        # The same port in a sibling checkout of the same project is still the same host port.
        self.sandbox.checkout("checkout-b", project="checkout-a")
        with self.assertRaises(services.IsolationError):
            self.services.reserve_port(
                task=task, checkout="checkout-b", env="dev", port=port
            )

    def test_a_listening_port_with_no_lease_is_refused(self):
        task = self.sandbox.task("Unleased listener")
        port = free_port()
        squatter = subprocess.Popen(
            [
                sys.executable,
                str(services.FIXTURES / "listener.py"),
                "--port",
                str(port),
                "--host",
                "127.0.0.1",
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        try:
            self.assertTrue(wait_for(lambda: services.listening(port)), "the squatter listens")
            with self.assertRaises(services.IsolationError) as caught:
                self.services.reserve_port(task=task, checkout="checkout-a", env="dev", port=port)
            self.assertIn("no dev lease owns it", str(caught.exception))
        finally:
            services.stop_process_group(squatter.pid)
            squatter.wait(timeout=services.HANG_SECONDS)
        self.assertTrue(wait_for(lambda: not services.port_in_use(port)))

    def test_browser_profiles_and_cookies_are_isolated_by_task_checkout_and_environment(self):
        task = self.sandbox.task("Browser isolation")
        other_task = self.sandbox.task("Other browser task")
        self.sandbox.checkout("checkout-b", project="checkout-a")

        dev = self.services.start_browser(
            task=task, checkout="checkout-a", env="dev", cookies={"session": "dev-secret"}
        )
        staging = self.services.start_browser(
            task=task, checkout="checkout-a", env="staging", cookies={"session": "staging-secret"}
        )
        sibling = self.services.start_browser(
            task=task, checkout="checkout-b", env="dev", cookies={"session": "sibling-secret"}
        )
        other = self.services.start_browser(
            task=other_task, checkout="checkout-a", env="dev", cookies={"session": "other-secret"}
        )
        profiles = {
            "dev": self.services.profile_dir(task=task, checkout="checkout-a", env="dev"),
            "staging": self.services.profile_dir(task=task, checkout="checkout-a", env="staging"),
            "sibling": self.services.profile_dir(task=task, checkout="checkout-b", env="dev"),
            "other": self.services.profile_dir(task=other_task, checkout="checkout-a", env="dev"),
        }
        self.assertEqual(len({str(path) for path in profiles.values()}), 4, "four distinct profiles")
        # A sibling uses the same task and environment. Its launch must observe its own
        # browser's state, even when the first browser has already written a marker.
        states = [json.loads(path.read_text(encoding="utf-8"))
                  for path in (self.sandbox.root / "state").glob("browser-*.json")]
        self.assertEqual(
            {state["pid"]: Path(state["profile"]) for state in states},
            {browser.pid: browser.path for browser in (dev, staging, sibling, other)},
        )
        for key, profile in profiles.items():
            jar = profile / "Cookies"
            self.assertTrue(jar.is_file(), "the %s browser wrote its cookie jar" % key)
            self.assertTrue((profile / "Downloads").is_dir(), "downloads are inside the profile")
            cookies = json.loads(jar.read_text(encoding="utf-8"))
            self.assertEqual(cookies, {"session": "%s-secret" % key})
            # No other environment's cookie value appears anywhere in this profile.
            text = jar.read_text(encoding="utf-8")
            for other_key in profiles:
                if other_key != key:
                    self.assertNotIn("%s-secret" % other_key, text)

        # Each browser and profile is its own lease, with its env, task and root recorded.
        for resource, env in ((dev, "dev"), (staging, "staging"), (sibling, "dev"), (other, "dev")):
            process_lease = self.sandbox.lease_get(resource.lease_id)
            profile_lease = self.sandbox.lease_get(resource.extra["profile_lease"])
            self.assertEqual(process_lease["env"], env)
            self.assertEqual(profile_lease["env"], env)
            self.assertEqual(profile_lease["kind"], "path")
            self.assertEqual(profile_lease["ref"], str(resource.path))
            self.assertEqual(profile_lease["task"], resource.task)
            self.assertEqual(profile_lease["root"], os.path.realpath(self.checkout) if resource.checkout == "checkout-a" else os.path.realpath(self.sandbox.checkout("checkout-b")))
        self.assertNotEqual(dev.path, staging.path)
        self.assertNotEqual(dev.path, sibling.path)
        self.assertNotEqual(dev.path, other.path)
        # The leases show the environment.
        listed = self.sandbox.run(["lease", "list"], cwd=self.checkout).stdout
        self.assertIn("[dev]", listed)
        self.assertIn("[staging]", listed)

    def test_a_watcher_lease_ignores_generated_trees(self):
        task = self.sandbox.task("Watcher")
        (self.checkout / "src").mkdir(exist_ok=True)
        (self.checkout / "src" / "app.js").write_text("export const app = 1;\n", encoding="utf-8")
        (self.checkout / "dist").mkdir(exist_ok=True)
        (self.checkout / "dist" / "bundle.js").write_text("built\n", encoding="utf-8")
        (self.checkout / "node_modules" / "pkg").mkdir(parents=True, exist_ok=True)
        (self.checkout / "node_modules" / "pkg" / "index.js").write_text("dep\n", encoding="utf-8")
        watcher = self.services.start_watcher(task=task, checkout="checkout-a", env="dev")
        watched = watcher.extra["watched"]
        self.assertIn("src/app.js", watched)
        self.assertNotIn("dist/bundle.js", watched)
        self.assertNotIn("node_modules/pkg/index.js", watched)
        self.assertFalse(any(item.startswith(".harness/") for item in watched))
        self.assertFalse(any(item.startswith(".git/") for item in watched))
        lease = self.sandbox.lease_get(watcher.lease_id)
        self.assertEqual((lease["kind"], lease["env"], lease["task"]), ("process", "dev", task))
        self.assertTrue(services.alive(watcher.pid))

    # --- 2: an active consumer keeps its lease ----------------------------------------------

    def test_an_active_consumer_keeps_its_lease(self):
        task = self.sandbox.task("Active consumer")
        server = self.services.start_dev_server(task=task, checkout="checkout-a", env="dev")
        port = server.extra["port"]
        profile = self.services.reserve_profile(task=task, checkout="checkout-a", env="dev")
        watcher = self.services.start_watcher(task=task, checkout="checkout-a", env="dev")
        browser = self.services.start_browser(task=task, checkout="checkout-a", env="dev")

        # The task is open, the leases are unexpired and the processes are alive.
        dry = self.sandbox.gc(checkout="checkout-a", extra=["--dry-run"]).stdout
        # The claim, not the punctuation: the sentence after it names what gc looked at.
        self.assertIn("Nothing to reclaim", dry)
        self.sandbox.gc(checkout="checkout-a")
        self.assertTrue(services.listening(port), "the dev server still listens")
        self.assertTrue(services.alive(server.pid))
        self.assertTrue(services.alive(watcher.pid))
        self.assertTrue(services.alive(browser.pid))
        held = {lease["id"] for lease in self.sandbox.leases()}
        for lease_id in (
            server.lease_id,
            server.extra["port_lease"],
            profile["id"],
            watcher.lease_id,
            browser.lease_id,
            browser.extra["profile_lease"],
        ):
            self.assertIn(lease_id, held, "lease %s is kept while its consumer is active" % lease_id)

    def test_an_unexpired_lease_of_an_open_task_is_kept_but_an_expired_one_is_due(self):
        task = self.sandbox.task("Expiry clock")
        dir_a = self.checkout / ".harness" / "local" / "scratch-a"
        dir_b = self.checkout / ".harness" / "local" / "scratch-b"
        dir_a.mkdir(parents=True)
        dir_b.mkdir(parents=True)
        (dir_a / "data").write_text("a", encoding="utf-8")
        (dir_b / "data").write_text("b", encoding="utf-8")
        t0 = "2026-12-20T10:00:00Z"
        soon = self.sandbox.lease_add(
            "path", str(dir_a), task=task, env="dev", ttl="1m", note="expires", now=t0
        )
        later = self.sandbox.lease_add(
            "path", str(dir_b), task=task, env="dev", ttl="2h", note="stays", now=t0
        )
        # Before expiry: nothing is due.
        dry = self.sandbox.gc(checkout="checkout-a", extra=["--dry-run"], now="2026-12-20T10:00:30Z")
        self.assertIn("Nothing to reclaim", dry.stdout)
        # Two minutes later: the one-minute lease is due and released; the two-hour lease stays.
        at = "2026-12-20T10:02:00Z"
        dry = self.sandbox.gc(checkout="checkout-a", extra=["--dry-run"], now=at)
        self.assertIn("would release", dry.stdout)
        self.assertIn(str(dir_a), dry.stdout)
        self.assertTrue(dir_a.exists(), "dry run removes nothing")
        done = self.sandbox.gc(checkout="checkout-a", now=at)
        self.assertIn("released path", done.stdout)
        self.assertFalse(dir_a.exists(), "the expired lease's directory was removed")
        self.assertTrue(dir_b.exists(), "the unexpired lease stays")
        held = {lease["id"] for lease in self.sandbox.leases()}
        self.assertNotIn(soon["id"], held)
        self.assertIn(later["id"], held)

    # --- 3: a crashed owner is reclaimed and leaves no unclaimed listener ------------------

    def test_a_crashed_owner_is_reclaimed_and_leaves_no_unclaimed_listener(self):
        task = self.sandbox.task("Crashed owner")
        server = self.services.start_dev_server(task=task, checkout="checkout-a", env="dev")
        port = server.extra["port"]
        child = server.extra["child"]
        self.assertTrue(services.listening(port), "the dev server listens before the crash")
        self.assertTrue(services.alive(child))

        # The owner dies hard; its listener child is orphaned and still holds the port.
        os.kill(server.pid, signal.SIGKILL)
        self.assertTrue(wait_for(lambda: not services.alive(server.pid)), "owner is dead")
        self.assertTrue(services.listening(port), "the orphaned listener still holds the port")

        # An active task does not protect a lease whose owner is gone: gc reclaims it now.
        outcome = self.sandbox.gc(checkout="checkout-a")
        self.assertIn("released process", outcome.stdout)
        self.assertIn("cleanup", outcome.stdout)
        self.assertTrue(wait_for(lambda: not services.listening(port)), "no unclaimed listener remains")
        self.assertTrue(wait_for(lambda: not services.alive(child)), "the orphaned child is gone")
        self.assertFalse(services.port_in_use(port), "the port is free")
        held = {lease["id"] for lease in self.sandbox.leases()}
        self.assertNotIn(server.lease_id, held, "the crashed owner's lease is gone")
        # The port lease is the task's claim, not the dead process's: it stays while the task is
        # open, and releasing it now succeeds because the port is free.
        port_lease = server.extra["port_lease"]
        self.assertIn(port_lease, held)
        released = self.sandbox.lease_release(port_lease)
        self.assertIn("cleanup", released.stdout)
        self.assertNotIn(port_lease, {lease["id"] for lease in self.sandbox.leases()})

    def test_closing_the_task_reclaims_its_running_services(self):
        task = self.sandbox.task("Task closes")
        server = self.services.start_dev_server(task=task, checkout="checkout-a", env="dev")
        watcher = self.services.start_watcher(task=task, checkout="checkout-a", env="dev")
        browser = self.services.start_browser(task=task, checkout="checkout-a", env="dev")
        port = server.extra["port"]
        self.sandbox.cancel_task(task)
        outcome = self.sandbox.gc(checkout="checkout-a")
        self.assertIn("released", outcome.stdout)
        self.assertTrue(wait_for(lambda: not services.listening(port)), "dev server stopped")
        self.assertTrue(wait_for(lambda: not services.alive(watcher.pid)), "watcher stopped")
        self.assertTrue(wait_for(lambda: not services.alive(browser.pid)), "browser stopped")
        self.assertEqual(self.sandbox.leases(), [], "every lease of the closed task is given back")

    def test_a_crashed_browser_owner_is_reclaimed_and_its_profile_path_removed(self):
        task = self.sandbox.task("Crashed browser")
        browser = self.services.start_browser(
            task=task, checkout="checkout-a", env="dev", cookies={"session": "dev-secret"}
        )
        profile = browser.path
        self.assertTrue((profile / "Cookies").is_file())
        os.kill(browser.pid, signal.SIGKILL)
        self.assertTrue(wait_for(lambda: not services.alive(browser.pid)))
        outcome = self.sandbox.gc(checkout="checkout-a")
        self.assertIn("released process", outcome.stdout)
        # The crashed process's lease is reclaimed; the profile path lease is the open task's
        # claim and stays until the task closes.
        held = {lease["id"] for lease in self.sandbox.leases()}
        self.assertNotIn(browser.lease_id, held)
        self.assertIn(browser.extra["profile_lease"], held)
        self.assertTrue(profile.exists())
        self.sandbox.cancel_task(task)
        closed = self.sandbox.gc(checkout="checkout-a")
        self.assertIn("released path", closed.stdout)
        self.assertTrue(wait_for(lambda: not profile.exists()), "the closed task's profile path is removed")
        self.assertEqual(self.sandbox.leases(), [], "no lease remains once the task closes")
        self.assertFalse(services.alive(browser.pid))

    def test_a_crashed_watcher_owner_is_reclaimed(self):
        task = self.sandbox.task("Crashed watcher")
        watcher = self.services.start_watcher(task=task, checkout="checkout-a", env="dev")
        os.kill(watcher.pid, signal.SIGKILL)
        self.assertTrue(wait_for(lambda: not services.alive(watcher.pid)))
        outcome = self.sandbox.gc(checkout="checkout-a")
        self.assertIn("released process", outcome.stdout)
        self.assertEqual(self.sandbox.leases(), [])
        self.assertFalse(services.alive(watcher.pid))

    # --- 6: never reclaim another engineer's or an unregistered process or path -------------

    def test_reclaim_never_touches_another_engineers_or_an_unregistered_process_or_path(self):
        task = self.sandbox.task("Own resources")
        server = self.services.start_dev_server(task=task, checkout="checkout-a", env="dev")
        port = server.extra["port"]

        # An unregistered sleeper (started by this test, not leased): never touched.
        unregistered = subprocess.Popen(
            [sys.executable, "-c", "import time; time.sleep(120)"],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        # A path in the workspace that no lease names: never touched.
        unregistered_path = self.checkout / "keep-me.txt"
        unregistered_path.write_text("keep\n", encoding="utf-8")
        # Another engineer's lease of a path and a process, for a task of theirs.
        other = {"HARNESS_ENGINEER": "other"}
        self.sandbox.run(
            ["engineer", "add", "other", "--id", "other-test", "--name", "Other", "--role", "test engineer"]
        )
        self.sandbox.run(
            ["task", "new", "Other resources", "--dod", "ok", "--due", "2h"], cwd=self.checkout, extra=other
        )
        other_dir = self.checkout / ".harness" / "local" / "other-engineer-scratch"
        other_dir.mkdir(parents=True)
        (other_dir / "data").write_text("other", encoding="utf-8")
        other_lease = self.sandbox.run(
            ["lease", "add", "path", str(other_dir), "--task", "other-resources", "--ttl", "1m", "--env", "dev"],
            cwd=self.checkout,
            extra=other,
        ).stdout
        self.assertIn("holds path", other_lease)
        other_sleeper = subprocess.Popen(
            [sys.executable, "-c", "import time; time.sleep(120)"],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        self.sandbox.run(
            ["lease", "add", "process", str(other_sleeper.pid), "--task", "other-resources", "--ttl", "1m"],
            cwd=self.checkout,
            extra=other,
        )
        try:
            # Crash our own owner, expire our leases by the clock, then reclaim as this engineer.
            os.kill(server.pid, signal.SIGKILL)
            self.sandbox.gc(checkout="checkout-a", now="2026-12-20T10:05:00Z")
            self.assertTrue(services.alive(unregistered.pid), "an unregistered process is never killed")
            self.assertTrue(unregistered_path.exists(), "an unregistered path is never deleted")
            self.assertTrue(services.alive(other_sleeper.pid), "another engineer's process lease is not ours")
            self.assertTrue(other_dir.exists(), "another engineer's path lease is not ours")
            # Another engineer's leases.json still holds both leases, untouched.
            other_book = json.loads(
                (self.sandbox.home / "engineers" / "other" / "leases.json").read_text(encoding="utf-8")
            )
            self.assertEqual(len(other_book), 2)
            for lease in other_book.values():
                self.assertEqual(lease["engineer"], "other-test")
            # Our own crashed dev server's lease was reclaimed (the listener is gone).
            self.assertTrue(wait_for(lambda: not services.listening(port)))
            self.assertNotIn(server.lease_id, {lease["id"] for lease in self.sandbox.leases()})
        finally:
            services.stop_process_group(unregistered.pid)
            services.stop_process_group(other_sleeper.pid)
            unregistered.wait(timeout=services.HANG_SECONDS)
            other_sleeper.wait(timeout=services.HANG_SECONDS)

    def test_reclaim_in_one_project_does_not_touch_another_projects_lease(self):
        self.sandbox.checkout("checkout-b")
        task_a = self.sandbox.task("Project A", checkout="checkout-a")
        task_b = self.sandbox.task("Project B", checkout="checkout-b")
        dir_a = self.checkout / ".harness" / "local" / "a-scratch"
        dir_b = self.sandbox.checkout("checkout-b") / ".harness" / "local" / "b-scratch"
        dir_a.mkdir(parents=True)
        dir_b.mkdir(parents=True)
        (dir_a / "x").write_text("a", encoding="utf-8")
        (dir_b / "x").write_text("b", encoding="utf-8")
        t0 = "2026-12-20T10:00:00Z"
        self.sandbox.lease_add("path", str(dir_a), task=task_a, ttl="1m", checkout="checkout-a", now=t0)
        lease_b = self.sandbox.lease_add(
            "path", str(dir_b), task=task_b, ttl="1m", checkout="checkout-b", now=t0
        )
        self.sandbox.gc(checkout="checkout-a", now="2026-12-20T12:00:00Z")
        self.assertFalse(dir_a.exists(), "this project's expired lease was reclaimed")
        self.assertTrue(dir_b.exists(), "the other project's lease was not")
        self.assertIn(lease_b["id"], {lease["id"] for lease in self.sandbox.leases(checkout="checkout-b")})

    # --- 7: expired or released lease reclaimed --------------------------------------------

    def test_an_explicitly_released_lease_is_reclaimed_now(self):
        task = self.sandbox.task("Release now")
        path = self.checkout / ".harness" / "local" / "scratch-release"
        path.mkdir(parents=True)
        (path / "data").write_text("x" * 100, encoding="utf-8")
        path_lease = self.sandbox.lease_add("path", str(path), task=task, env="dev", ttl="2h")
        self.assertTrue(path.exists())
        outcome = self.sandbox.lease_release(path_lease["id"])
        self.assertIn("removed", outcome.stdout)
        self.assertFalse(path.exists())
        self.assertNotIn(path_lease["id"], {lease["id"] for lease in self.sandbox.leases()})

        server = self.services.start_dev_server(task=task, checkout="checkout-a", env="dev")
        port = server.extra["port"]
        outcome = self.sandbox.lease_release(server.lease_id)
        self.assertIn("cleanup", outcome.stdout)
        self.assertTrue(wait_for(lambda: not services.listening(port)), "the released dev server stops")
        self.assertFalse(services.port_in_use(port))
        self.assertNotIn(server.lease_id, {lease["id"] for lease in self.sandbox.leases()})

    def test_gc_dry_run_reports_and_release_all_gives_everything_back(self):
        task = self.sandbox.task("Release all")
        server = self.services.start_dev_server(task=task, checkout="checkout-a", env="dev")
        port = server.extra["port"]
        dry = self.sandbox.gc(checkout="checkout-a", extra=["--dry-run", "--release-all"])
        self.assertIn("would release", dry.stdout)
        self.assertTrue(services.listening(port), "dry run removes nothing")
        self.assertIn(server.lease_id, {lease["id"] for lease in self.sandbox.leases()})
        done = self.sandbox.gc(checkout="checkout-a", extra=["--release-all"])
        self.assertIn("released", done.stdout)
        self.assertTrue(wait_for(lambda: not services.listening(port)))
        self.assertEqual(self.sandbox.leases(), [])


class FixtureLifetimeTest(unittest.TestCase):
    def start(self, script, *args):
        process = subprocess.Popen(
            [sys.executable, str(ROOT / "fixtures" / script), *args],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        self.addCleanup(self.stop, process)
        return process

    def stop(self, process):
        if process.poll() is None:
            try:
                os.killpg(process.pid, signal.SIGTERM)
            except OSError:
                process.terminate()
            try:
                process.wait(timeout=services.HANG_SECONDS)
            except subprocess.TimeoutExpired:
                process.kill()

    def test_a_watcher_exits_when_its_state_directory_is_removed(self):
        root = Path(tempfile.mkdtemp(prefix="host104-lifetime-"))
        self.addCleanup(shutil.rmtree, root, True)
        watched = root / "checkout"
        watched.mkdir()
        (watched / "README.md").write_text("watch\n", encoding="utf-8")
        state = root / "state" / "watcher.json"
        process = self.start(
            "watcher.py",
            "--root",
            str(watched),
            "--state",
            str(state),
        )
        self.assertTrue(wait_for(state.is_file), "the watcher wrote its state")
        shutil.rmtree(state.parent)
        self.assertTrue(
            wait_for(lambda: process.poll() is not None),
            "the watcher exits when its state directory is gone",
        )

    def test_a_dev_server_and_its_listener_exit_when_the_state_directory_is_removed(self):
        root = Path(tempfile.mkdtemp(prefix="host104-lifetime-"))
        self.addCleanup(shutil.rmtree, root, True)
        state = root / "state" / "devserver.json"
        port = free_port()
        process = self.start(
            "devserver.py",
            "--port",
            str(port),
            "--state",
            str(state),
        )
        self.assertTrue(wait_for(lambda: state.is_file() and services.listening(port)))
        child = json.loads(state.read_text(encoding="utf-8"))["child"]
        shutil.rmtree(state.parent)
        self.assertTrue(
            wait_for(lambda: process.poll() is not None),
            "the owner exits when its state directory is gone",
        )
        self.assertTrue(
            wait_for(lambda: not services.alive(child) and not services.listening(port)),
            "the listener exits when the state directory is gone",
        )

    def test_a_browser_exits_when_its_profile_is_removed(self):
        root = Path(tempfile.mkdtemp(prefix="host104-lifetime-"))
        self.addCleanup(shutil.rmtree, root, True)
        profile = root / "profile"
        state = root / "state" / "browser.json"
        process = self.start(
            "browser.py",
            "--profile",
            str(profile),
            "--state",
            str(state),
        )
        self.assertTrue(wait_for(state.is_file), "the browser wrote its state")
        shutil.rmtree(profile)
        self.assertTrue(
            wait_for(lambda: process.poll() is not None),
            "the browser exits when its profile is gone",
        )


class BenchOutput(unittest.TestCase):
    def test_measured_simulated_and_unknown_are_labelled_apart(self):
        bench = ROOT / "bench.py"
        self.assertTrue(bench.is_file(), "bench.py exists")
        result = subprocess.run(
            [sys.executable, str(bench), "--json", "--rounds", "1"],
            capture_output=True,
            text=True,
            env=dict(os.environ, HARNESS_BIN=BINARY),
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads(result.stdout)
        self.assertEqual(report["schema"], "harness.host104.bench/v1")
        build = report["measured"]["build"]
        self.assertEqual(build["kind"], "measured")
        self.assertEqual(build["misses"], 1)
        self.assertEqual(build["hits"], 1)
        self.assertGreater(build["cold_median_seconds"], build["warm_median_seconds"])
        self.assertEqual(report["measured"]["crashed_reclaim"]["kind"], "measured")
        self.assertEqual(report["measured"]["crashed_reclaim"]["unclaimed_listeners"], 0)
        idle = report["measured"]["idle_processes"]
        self.assertIn(idle["kind"], ("measured", "unknown"))
        if idle["kind"] == "measured":
            self.assertGreater(idle["processes_before"], 0)
            self.assertEqual(idle["processes_after"], 0)
        for row in report["simulated"]:
            self.assertEqual(row["kind"], "simulated")
        self.assertTrue(report["unknown"], "unknown values are listed, not filled with 0")
        for row in report["unknown"]:
            self.assertEqual(row["kind"], "unknown")
            self.assertIsNone(row["value"])
            self.assertTrue(row["why"])


if __name__ == "__main__":
    class Result(unittest.TextTestResult):
        def addSuccess(self, test):
            super().addSuccess(test)
            print("ok - %s" % test._testMethodName)

        def addFailure(self, test, err):
            super().addFailure(test, err)
            print("not ok - %s" % test._testMethodName)

        def addError(self, test, err):
            super().addError(test, err)
            print("not ok - %s" % test._testMethodName)

        def addSkip(self, test, reason):
            super().addSkip(test, reason)
            print("skip - %s: %s" % (test._testMethodName, reason))

    runner = unittest.TextTestRunner(stream=sys.stdout, verbosity=2, resultclass=Result)
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    result = runner.run(side_by_side(suite))
    total = result.testsRun
    skipped = len(result.skipped)
    passed = total - len(result.failures) - len(result.errors) - skipped
    print("host104 tests: %d/%d passed" % (passed, total - skipped))
    sys.exit(0 if not result.failures and not result.errors else 1)
