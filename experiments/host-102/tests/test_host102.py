#!/usr/bin/env python3
"""P1-1 (#102) tests: selective submodule init, gitlink check, dirty submodule conflict,
pinned frozen install, shared pnpm content store with isolated writable trees, reuse key,
serialized population, atomic publish, producer failure tolerance, two revisions, native
addon ABI mismatch, interrupted install, backend-only work, and secret exclusion.

Run: python3 experiments/host-102/tests/test_host102.py
Prints `ok - <name>` lines and a final `host102 tests: N/N passed` summary.
Standard library Python only; offline; never touches the real home or ~/.harness.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
EXP = HERE.parent
sys.path.insert(0, str(EXP))
sys.path.append(str(EXP.parent))

import bootstrap  # noqa: E402
import fixture  # noqa: E402
from side_by_side import side_by_side  # noqa: E402

FAKE = EXP / "fake_pnpm.sh"
BOOT = EXP / "bootstrap.py"
# Only what hangs takes this long. An install is some twenty calls of git and as many of other programs, and a
# busy machine takes minutes over them.
HANG_SECONDS = 1800


def run_boot(*args, env=None, timeout=HANG_SECONDS):
    command = [sys.executable, str(BOOT), *map(str, args), "--json"]
    merged = dict(os.environ)
    if env:
        merged.update(env)
    proc = subprocess.run(command, capture_output=True, text=True, env=merged, timeout=timeout)
    payload = None
    if proc.stdout.strip().startswith("{"):
        payload = json.loads(proc.stdout)
    return proc.returncode, payload, proc.stdout, proc.stderr


def read_js(path):
    """Reads a fixture module through symlinks, the way `require` would resolve it."""
    try:
        return path.read_text(encoding="utf-8")
    except OSError as error:
        return "ERROR: %s" % error


def read_abi(path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))["abi"]
    except (OSError, ValueError) as error:
        return "ERROR: %s" % error


class Base(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = Path(tempfile.mkdtemp(prefix="host102-tests-"))
        cls.desc = fixture.build(cls.tmp / "fx")

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def setUp(self):
        # Every test gets its own store and cache so no test observes another's entries.
        name = self.id().split(".")[-1]
        self.store = self.tmp / ("store-" + name)
        self.cache = self.tmp / ("cache-" + name)

    def fresh_checkout(self, revision="a", name=None):
        name = name or ("co-" + next(tempfile._get_candidate_names()))
        return fixture.checkout(self.desc, self.tmp / name, revision)

    def install(self, repo, env=None, pnpm=FAKE, extra=()):
        # A fixed Node ABI keeps the key deterministic on machines without Node; tests that
        # exercise the ABI override pass their own --node-abi and do not get the default.
        extra = tuple(extra)
        if "--node-abi" not in extra:
            extra = ("--node-abi", "147") + extra
        merged = {"HOST102_SIMULATED_ABI": "147"}
        if env:
            merged.update(env)
        return run_boot("install", "--repo", repo, "--path", "frontend/web",
                        "--store", self.store, "--cache", self.cache, "--pnpm", pnpm,
                        *extra, env=merged)


class SelectiveInitTest(Base):
    def test_select_initializes_only_the_named_path_at_its_gitlink(self):
        repo = self.fresh_checkout("a")
        code, payload, _, err = run_boot("select", "--repo", repo, "--path", "frontend/web")
        self.assertEqual(code, 0, err)
        row = payload["results"][0]
        self.assertEqual(row["status"], "initialized")
        self.assertEqual(row["head"], self.desc["web"]["v1"])
        self.assertEqual(row["gitlink"], self.desc["web"]["v1"])
        self.assertFalse(row["dirty"])
        # frontend/admin was NOT initialized
        self.assertFalse((repo / "frontend/admin/.git").exists())
        self.assertEqual(list((repo / "frontend/admin").iterdir()), [])
        # the web submodule HEAD matches the recorded gitlink
        head = subprocess.run(["git", "-C", str(repo / "frontend/web"), "rev-parse", "HEAD"],
                              capture_output=True, text=True).stdout.strip()
        self.assertEqual(head, self.desc["web"]["v1"])

    def test_select_reports_local_uncommitted_edits(self):
        repo = self.fresh_checkout("a")
        run_boot("select", "--repo", repo, "--path", "frontend/web")
        (repo / "frontend/web/notes.txt").write_text("local\n", encoding="utf-8")
        (repo / "frontend/web/apps/web/index.js").write_text("module.exports='edited';\n",
                                                            encoding="utf-8")
        code, payload, _, _ = run_boot("select", "--repo", repo, "--path", "frontend/web")
        self.assertEqual(code, 0)
        row = payload["results"][0]
        self.assertEqual(row["status"], "ok")
        self.assertTrue(row["dirty"])
        paths = [entry["path"] for entry in row["dirty_files"]]
        self.assertIn("notes.txt", paths)
        self.assertIn("apps/web/index.js", paths)
        self.assertTrue(all(len(entry["sha256"]) == 64 for entry in row["dirty_files"]))

    def test_select_stops_on_conflicting_local_edits_instead_of_overwriting(self):
        repo = self.fresh_checkout("a")
        run_boot("select", "--repo", repo, "--path", "frontend/web")
        edited = "module.exports = 'my-uncommitted-work';\n"
        (repo / "frontend/web/apps/web/index.js").write_text(edited, encoding="utf-8")
        # Move the superproject to rev B, whose gitlink is web@v2.
        subprocess.run(["git", "-C", str(repo), "checkout", "-q", self.desc["rev_b"]],
                       check=True, capture_output=True)
        code, payload, _, _ = run_boot("select", "--repo", repo, "--path", "frontend/web")
        self.assertEqual(code, 2, payload)
        self.assertFalse(payload["ok"])
        row = payload["results"][0]
        self.assertEqual(row["status"], "conflict")
        self.assertEqual(row["gitlink"], self.desc["web"]["v2"])
        self.assertEqual(row["head"], self.desc["web"]["v1"])
        self.assertIn("conflict", row["reason"])
        # The local edit is untouched and HEAD was not moved.
        self.assertEqual((repo / "frontend/web/apps/web/index.js").read_text(), edited)
        head = subprocess.run(["git", "-C", str(repo / "frontend/web"), "rev-parse", "HEAD"],
                              capture_output=True, text=True).stdout.strip()
        self.assertEqual(head, self.desc["web"]["v1"])

    def test_select_moves_a_clean_submodule_to_the_recorded_gitlink(self):
        repo = self.fresh_checkout("a")
        run_boot("select", "--repo", repo, "--path", "frontend/web")
        subprocess.run(["git", "-C", str(repo), "checkout", "-q", self.desc["rev_b"]],
                       check=True, capture_output=True)
        code, payload, _, err = run_boot("select", "--repo", repo, "--path", "frontend/web")
        self.assertEqual(code, 0, err)
        row = payload["results"][0]
        self.assertEqual(row["status"], "updated")
        self.assertEqual(row["head"], self.desc["web"]["v2"])


class TwoRevisionsTest(Base):
    def test_two_revisions_switch_and_reuse_their_own_cache_entries(self):
        repo = self.fresh_checkout("a")
        code, first, _, err = self.install(repo)
        self.assertEqual(code, 0, err)
        self.assertEqual(first["cache"], "miss-published")
        self.assertEqual(first["key"], bootstrap.compute_key(
            repo, "frontend/web", str(FAKE), node_abi_override="147")["key"])
        web = repo / "frontend/web"
        self.assertIn("+web-1.0.0", read_js(web / "apps/web/index.js"))
        self.assertIn("'ui-1.0.0'", read_js(web / "apps/web/node_modules/@host102/ui/index.js"))
        self.assertIn("local-dep@1.0.0-patched", read_js(web / "node_modules/local-dep/index.js"))

        subprocess.run(["git", "-C", str(repo), "checkout", "-q", self.desc["rev_b"]],
                       check=True, capture_output=True)
        code, second, _, err = self.install(repo)
        self.assertEqual(code, 0, err)
        self.assertEqual(second["cache"], "miss-published")
        self.assertNotEqual(second["key"], first["key"])
        web = repo / "frontend/web"
        self.assertIn("+web-2.0.0", read_js(web / "apps/web/index.js"))
        self.assertIn("'ui-2.0.0'", read_js(web / "apps/web/node_modules/@host102/ui/index.js"))
        self.assertIn("local-dep@2.0.0-patched", read_js(web / "node_modules/local-dep/index.js"))

        subprocess.run(["git", "-C", str(repo), "checkout", "-q", self.desc["rev_a"]],
                       check=True, capture_output=True)
        code, third, _, err = self.install(repo)
        self.assertEqual(code, 0, err)
        self.assertEqual(third["cache"], "hit")
        self.assertEqual(third["key"], first["key"])
        self.assertFalse(third["pnpm"]["invoked"])
        web = repo / "frontend/web"
        self.assertIn("+web-1.0.0", read_js(web / "apps/web/index.js"))
        self.assertIn("local-dep@1.0.0-patched", read_js(web / "node_modules/local-dep/index.js"))


class DirtySubmoduleTest(Base):
    def test_dirty_content_changes_the_key_and_a_second_checkout_misses(self):
        clean = self.fresh_checkout("a")
        code, clean_result, _, err = self.install(clean)
        self.assertEqual(code, 0, err)
        dirty = self.fresh_checkout("a")
        run_boot("select", "--repo", dirty, "--path", "frontend/web")
        (dirty / "frontend/web/apps/web/index.js").write_text(
            "module.exports = 'dirty-local-edit';\n", encoding="utf-8")
        code, dirty_result, _, err = self.install(dirty)
        self.assertEqual(code, 0, err)
        self.assertNotEqual(dirty_result["key"], clean_result["key"])
        self.assertEqual(dirty_result["cache"], "miss-published")
        self.assertEqual(dirty_result["select"]["dirty"], True)
        # The dirty checkout keeps its own edit; a clean checkout with the same gitlink still
        # hits the clean key, not the dirty one.
        self.assertIn("dirty-local-edit", read_js(dirty / "frontend/web/apps/web/index.js"))
        third = self.fresh_checkout("a")
        code, third_result, _, err = self.install(third)
        self.assertEqual(code, 0, err)
        self.assertEqual(third_result["cache"], "hit")
        self.assertEqual(third_result["key"], clean_result["key"])

    def test_conflicting_dirty_edit_stops_install_before_touching_the_tree(self):
        repo = self.fresh_checkout("a")
        run_boot("select", "--repo", repo, "--path", "frontend/web")
        (repo / "frontend/web/apps/web/index.js").write_text("module.exports = 'keep-me';\n")
        subprocess.run(["git", "-C", str(repo), "checkout", "-q", self.desc["rev_b"]],
                       check=True, capture_output=True)
        code, payload, _, _ = self.install(repo)
        self.assertEqual(code, 2, payload)
        self.assertEqual(payload["error"], "select_conflict")
        self.assertEqual((repo / "frontend/web/apps/web/index.js").read_text(),
                         "module.exports = 'keep-me';\n")
        self.assertFalse((repo / "frontend/web/node_modules").exists())


class NativeAddonTest(Base):
    def test_abi_mismatch_is_a_key_miss_and_rebuilds_the_addon(self):
        repo = self.fresh_checkout("a")
        code, abi1, _, err = self.install(repo, extra=("--node-abi", "147"),
                                          env={"HOST102_SIMULATED_ABI": "147"})
        self.assertEqual(code, 0, err)
        self.assertEqual(read_abi(repo / "frontend/web/node_modules/native-addon/build/abi.json"), "147")
        # Same checkout, same gitlink, different Node ABI: must miss and rebuild.
        code, abi2, _, err = self.install(repo, extra=("--node-abi", "137"),
                                          env={"HOST102_SIMULATED_ABI": "137"})
        self.assertEqual(code, 0, err)
        self.assertEqual(abi2["cache"], "miss-published")
        self.assertNotEqual(abi2["key"], abi1["key"])
        self.assertEqual(read_abi(repo / "frontend/web/node_modules/native-addon/build/abi.json"), "137")
        # A second checkout with the same ABI hits.
        other = self.fresh_checkout("a")
        code, abi3, _, err = self.install(other, extra=("--node-abi", "137"),
                                          env={"HOST102_SIMULATED_ABI": "137"})
        self.assertEqual(code, 0, err)
        self.assertEqual(abi3["cache"], "hit")
        self.assertEqual(abi3["key"], abi2["key"])
        self.assertEqual(read_abi(other / "frontend/web/node_modules/native-addon/build/abi.json"), "137")

    def test_abi_enters_the_key_and_the_native_build_output(self):
        repo = self.fresh_checkout("a")
        env = {"HOST102_SIMULATED_ABI": "999"}
        code, result, _, err = self.install(repo, env=env, extra=("--node-abi", "999"))
        self.assertEqual(code, 0, err)
        self.assertEqual(read_abi(repo / "frontend/web/node_modules/native-addon/build/abi.json"), "999")
        key_here = bootstrap.compute_key(repo, "frontend/web", str(FAKE), node_abi_override="999")["key"]
        key_other = bootstrap.compute_key(repo, "frontend/web", str(FAKE), node_abi_override="146")["key"]
        self.assertNotEqual(key_here, key_other)
        self.assertEqual(result["key"], key_here)


class InterruptedInstallTest(Base):
    def test_producer_killed_mid_install_leaves_no_half_entry_and_next_run_recovers(self):
        repo = self.fresh_checkout("a")
        code, payload, _, _ = self.install(repo, env={"HOST102_FAULT": "kill-after-store"})
        self.assertNotEqual(code, 0)
        self.assertEqual(payload["error"], "install_failed")
        self.assertEqual(payload["cache"], "miss-unpublished")
        key = payload["key"]
        self.assertIsNotNone(key)
        # Nothing was published under the key: no complete marker, no directory treated as a hit.
        self.assertFalse((self.cache / key / "complete").exists())
        code, retry, _, err = self.install(repo)
        self.assertEqual(code, 0, err)
        self.assertEqual(retry["key"], key)
        self.assertEqual(retry["cache"], "miss-published")
        self.assertTrue((self.cache / key / "complete").is_file())
        self.assertIn("+web-1.0.0", read_js(repo / "frontend/web/apps/web/index.js"))

    def test_a_failing_postinstall_is_not_published_and_does_not_poison_the_store(self):
        repo = self.fresh_checkout("a")
        code, payload, _, _ = self.install(repo, env={"HOST102_FAIL_POSTINSTALL": "1"})
        self.assertNotEqual(code, 0)
        self.assertEqual(payload["error"], "install_failed")
        self.assertEqual(payload["cache"], "miss-unpublished")
        self.assertFalse((self.cache / payload["key"] / "complete").exists())
        # The next run without the fault succeeds and publishes.
        code, retry, _, err = self.install(repo)
        self.assertEqual(code, 0, err)
        self.assertEqual(retry["cache"], "miss-published")
        self.assertEqual(retry["key"], payload["key"])

    def test_an_incomplete_entry_left_by_a_crash_is_ignored_and_replaced(self):
        repo = self.fresh_checkout("a")
        run_boot("select", "--repo", repo, "--path", "frontend/web")
        key = bootstrap.compute_key(repo, "frontend/web", str(FAKE), node_abi_override="147")["key"]
        stale = self.cache / key
        stale.mkdir(parents=True)
        (stale / "manifest.json").write_text("{not json", encoding="utf-8")
        # No `complete` marker: must be a miss, not a hit, and must not be served.
        code, result, _, err = self.install(repo)
        self.assertEqual(code, 0, err)
        self.assertEqual(result["cache"], "miss-published")
        self.assertEqual(result["key"], key)
        self.assertTrue((self.cache / key / "complete").is_file())
        self.assertIn("+web-1.0.0", read_js(repo / "frontend/web/apps/web/index.js"))

    def test_serialized_population_waits_for_the_holder_and_then_hits(self):
        repo_a = self.fresh_checkout("a", "serial-a")
        repo_b = self.fresh_checkout("a", "serial-b")
        run_boot("select", "--repo", repo_a, "--path", "frontend/web")
        key = bootstrap.compute_key(repo_a, "frontend/web", str(FAKE), node_abi_override="147")["key"]
        marker = self.tmp / "hold.marker"
        release = self.tmp / "release.flag"
        for path in (marker, release):
            if path.exists():
                path.unlink()
        env = dict(os.environ)
        env.update({
            "HOST102_FAULT": "hold",
            "HOST102_HOLD_MARKER": str(marker),
            "HOST102_RELEASE_FILE": str(release),
        })
        holder = subprocess.Popen(
            [sys.executable, str(BOOT), "install", "--repo", str(repo_a), "--path", "frontend/web",
             "--store", str(self.store), "--cache", str(self.cache), "--pnpm", str(FAKE),
             "--node-abi", "147", "--json"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env,
        )
        deadline = time.time() + HANG_SECONDS
        while not marker.exists():
            self.assertLess(time.time(), deadline, "holder never reached the hold point")
            time.sleep(0.05)
        started = time.monotonic()
        waiter = subprocess.Popen(
            [sys.executable, str(BOOT), "install", "--repo", str(repo_b), "--path", "frontend/web",
             "--store", str(self.store), "--cache", str(self.cache), "--pnpm", str(FAKE),
             "--node-abi", "147", "--json"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        time.sleep(0.4)
        self.assertIsNone(waiter.poll(), "the second producer must wait on the key lock")
        release.write_text("go", encoding="utf-8")
        holder_out, _ = holder.communicate(timeout=HANG_SECONDS)
        waiter_out, _ = waiter.communicate(timeout=HANG_SECONDS)
        waited = time.monotonic() - started
        self.assertEqual(holder.returncode, 0, holder_out)
        self.assertEqual(waiter.returncode, 0, waiter_out)
        holder_doc = json.loads(holder_out)
        waiter_doc = json.loads(waiter_out)
        self.assertEqual(holder_doc["key"], key)
        self.assertEqual(holder_doc["cache"], "miss-published")
        self.assertEqual(waiter_doc["key"], key)
        self.assertEqual(waiter_doc["cache"], "hit")
        self.assertFalse(waiter_doc["pnpm"]["invoked"])
        self.assertGreater(waited, 0.4)


class BackendOnlyTest(Base):
    def test_backend_task_initializes_no_submodule_and_writes_no_store_or_cache(self):
        repo = self.fresh_checkout("a")
        store = self.tmp / "backend-store"
        cache = self.tmp / "backend-cache"
        before = sorted(str(p) for p in repo.rglob("*") if ".git" not in p.parts)
        code, payload, _, err = run_boot("backend", "--repo", repo, "--check", "sh backend/check.sh")
        self.assertEqual(code, 0, err)
        self.assertTrue(payload["ok"])
        self.assertFalse(payload["frontend_bootstrap"])
        self.assertEqual(payload["initialized_submodules"], [])
        self.assertEqual(payload["check"]["stdout"], "backend-ok")
        self.assertFalse((repo / "frontend/web/.git").exists())
        self.assertFalse((repo / "frontend/admin/.git").exists())
        self.assertFalse((repo / "frontend/web/node_modules").exists())
        self.assertFalse(store.exists())
        self.assertFalse(cache.exists())
        after = sorted(str(p) for p in repo.rglob("*") if ".git" not in p.parts)
        self.assertEqual(before, after)

    def test_backend_check_runs_without_any_frontend_package_tree(self):
        repo = self.fresh_checkout("a")
        code, payload, _, _ = run_boot("backend", "--repo", repo, "--check",
                                       "test ! -e frontend/web/node_modules && test ! -e frontend/web/pnpm-lock.yaml && echo ok")
        self.assertEqual(code, 0)
        self.assertEqual(payload["check"]["stdout"], "ok")


class KeyInputsTest(Base):
    def key(self, repo, extra=()):
        code, payload, _, err = run_boot("key", "--repo", repo, "--path", "frontend/web",
                                         "--pnpm", FAKE, *extra)
        return code, payload, err

    def test_missing_inputs_are_a_miss_and_named(self):
        repo = self.fresh_checkout("a")
        code, payload, err = self.key(repo)
        self.assertEqual(code, 1, err)
        self.assertIsNone(payload["key"])
        self.assertIn("submodule", payload["missing"])
        self.assertIn("lockfile", payload["missing"])
        run_boot("select", "--repo", repo, "--path", "frontend/web")
        (repo / "frontend/web/pnpm-lock.yaml").unlink()
        code, payload, _ = self.key(repo)
        self.assertEqual(code, 1)
        self.assertIn("lockfile", payload["missing"])
        code, payload, _ = self.key(repo, ("--node-abi", "147", "--os", "darwin", "--arch", "arm64", "--libc", "none"))
        self.assertEqual(code, 1)
        self.assertEqual(payload["missing"], ["lockfile"])

    def test_each_declared_input_changes_the_key(self):
        repo = self.fresh_checkout("a")
        run_boot("select", "--repo", repo, "--path", "frontend/web")
        base_args = ("--node-abi", "147", "--os", "darwin", "--arch", "arm64", "--libc", "none")
        code, base, err = self.key(repo, base_args)
        self.assertEqual(code, 0, err)
        base_key = base["key"]

        # lockfile
        lock = repo / "frontend/web/pnpm-lock.yaml"
        original_lock = lock.read_text()
        lock.write_text(original_lock + "\n# edited\n")
        code, changed, _ = self.key(repo, base_args)
        self.assertNotEqual(changed["key"], base_key, "lockfile change must change the key")
        lock.write_text(original_lock)

        # workspace manifest
        manifest = repo / "frontend/web/packages/ui/package.json"
        original = manifest.read_text()
        manifest.write_text(original.replace('"version": "0.1.0"', '"version": "0.1.1"'))
        code, changed, _ = self.key(repo, base_args)
        self.assertNotEqual(changed["key"], base_key, "workspace manifest change must change the key")
        manifest.write_text(original)

        # patch
        patch = repo / "frontend/web/patches/local-dep@1.0.0.patch"
        original_patch = patch.read_text()
        patch.write_text(original_patch + "\n")
        code, changed, _ = self.key(repo, base_args)
        self.assertNotEqual(changed["key"], base_key, "patch change must change the key")
        patch.write_text(original_patch)

        # node abi
        code, changed, _ = self.key(repo, ("--node-abi", "137", "--os", "darwin", "--arch", "arm64", "--libc", "none"))
        self.assertNotEqual(changed["key"], base_key, "node ABI change must change the key")

        # package manager version
        code, changed, _ = self.key(repo, base_args + ("--pnpm", FAKE))
        self.assertEqual(changed["key"], base_key)
        mismatch = self.tmp / "pnpm-other.sh"
        mismatch.write_text("#!/bin/sh\necho 10.16.0\n")
        mismatch.chmod(0o755)
        code, changed, _, _ = run_boot("key", "--repo", repo, "--path", "frontend/web",
                                       "--pnpm", mismatch, *base_args)
        self.assertEqual(code, 1)
        self.assertEqual(changed["error"], "package_manager_mismatch")

        # OS / arch / libc
        for flags in (
            ("--node-abi", "147", "--os", "linux", "--arch", "arm64", "--libc", "glibc2.39"),
            ("--node-abi", "147", "--os", "darwin", "--arch", "x64", "--libc", "none"),
            ("--node-abi", "147", "--os", "darwin", "--arch", "arm64", "--libc", "glibc2.39"),
        ):
            code, changed, _ = self.key(repo, flags)
            self.assertNotEqual(changed["key"], base_key, "platform change must change the key: %s" % (flags,))

        # build flags
        code, changed, _ = self.key(repo, base_args + ("--build-flag", "NODE_ENV=production"))
        self.assertNotEqual(changed["key"], base_key, "build flag change must change the key")
        code, same, _ = self.key(repo, base_args + ("--build-flag", "NODE_ENV=production"))
        self.assertEqual(same["key"], changed["key"], "same inputs give the same key")

        # dirty input
        (repo / "frontend/web/apps/web/index.js").write_text("module.exports='dirty';\n")
        code, changed, _ = self.key(repo, base_args)
        self.assertNotEqual(changed["key"], base_key, "dirty input must change the key")

    def test_environment_enters_only_when_relevant_and_secrets_never_enter(self):
        repo = self.fresh_checkout("a")
        run_boot("select", "--repo", repo, "--path", "frontend/web")
        base_args = ("--node-abi", "147", "--os", "darwin", "--arch", "arm64", "--libc", "none")
        code, base, _ = self.key(repo, base_args)
        env = dict(os.environ)
        env["NODE_ENV"] = "production"
        proc = subprocess.run(
            [sys.executable, str(BOOT), "key", "--repo", str(repo), "--path", "frontend/web",
             "--pnpm", str(FAKE), *base_args, "--json"],
            capture_output=True, text=True, env=env,
        )
        changed = json.loads(proc.stdout)
        self.assertNotEqual(changed["key"], base["key"], "NODE_ENV is a relevant environment input")
        # Secret-looking variables are listed as excluded and never hashed or printed.
        env = dict(os.environ)
        env["NPM_TOKEN"] = "super-secret-token-value"
        env["GITHUB_TOKEN"] = "ghp_example_secret"
        proc = subprocess.run(
            [sys.executable, str(BOOT), "key", "--repo", str(repo), "--path", "frontend/web",
             "--pnpm", str(FAKE), *base_args, "--json"],
            capture_output=True, text=True, env=env,
        )
        secret = json.loads(proc.stdout)
        self.assertEqual(secret["key"], base["key"], "secrets must not enter the key")
        names = [row["name"] for row in secret["excluded_env"]]
        self.assertIn("NPM_TOKEN", names)
        self.assertIn("GITHUB_TOKEN", names)
        self.assertNotIn("super-secret-token-value", proc.stdout)
        self.assertNotIn("ghp_example_secret", proc.stdout)
        self.assertNotIn("super-secret-token-value", proc.stderr)


class IsolationTest(Base):
    def test_content_store_is_shared_by_hardlink_while_writable_trees_are_checkout_local(self):
        repo_a = self.fresh_checkout("a", "iso-a")
        repo_b = self.fresh_checkout("a", "iso-b")
        code, a, _, err = self.install(repo_a)
        self.assertEqual(code, 0, err)
        code, b, _, err = self.install(repo_b)
        self.assertEqual(code, 0, err)
        self.assertEqual(b["cache"], "hit")
        self.assertEqual(a["import_method"], "hardlink")

        # Pure content package (no lifecycle script, not patched): hardlinked to the shared store.
        def stat_of(path):
            st = os.lstat(path)
            return st.st_dev, st.st_ino, st.st_nlink

        shared_a = repo_a / "frontend/web/node_modules/.pnpm/shared-lib@file+vendor+shared-lib-1.0.0.tgz/node_modules/shared-lib/big.txt"
        shared_b = repo_b / "frontend/web/node_modules/.pnpm/shared-lib@file+vendor+shared-lib-1.0.0.tgz/node_modules/shared-lib/big.txt"
        self.assertEqual(stat_of(shared_a)[:2], stat_of(shared_b)[:2])
        self.assertGreaterEqual(stat_of(shared_a)[2], 2)
        # The store file is the same inode as both checkouts' copies.
        store_file = None
        for candidate in (self.store / "v10" / "files").rglob("*"):
            if candidate.is_file() and candidate.stat().st_ino == stat_of(shared_a)[1]:
                store_file = candidate
        self.assertIsNotNone(store_file, "shared-lib must come from the content store by hardlink")

        # Writable trees: the patched package and the lifecycle-script native addon are distinct
        # inodes per checkout, never hardlinked to the store or to each other.
        native_a = repo_a / "frontend/web/node_modules/.pnpm/native-addon@file+vendor+native-addon-2.0.0.tgz/node_modules/native-addon/index.js"
        native_b = repo_b / "frontend/web/node_modules/.pnpm/native-addon@file+vendor+native-addon-2.0.0.tgz/node_modules/native-addon/index.js"
        self.assertNotEqual(stat_of(native_a)[:2], stat_of(native_b)[:2])
        self.assertEqual(stat_of(native_a)[2], 1)
        patched_a = repo_a / "frontend/web/node_modules/.pnpm/local-dep@file+vendor+local-dep-1.0.0.tgz_patch_hash=25eb1cf2ba7c4dd8a8dde2b448e1d7d3745fe9840eb98fc37d65ed8d08bef9e2/node_modules/local-dep/index.js"
        patched_b = repo_b / "frontend/web/node_modules/.pnpm/local-dep@file+vendor+local-dep-1.0.0.tgz_patch_hash=25eb1cf2ba7c4dd8a8dde2b448e1d7d3745fe9840eb98fc37d65ed8d08bef9e2/node_modules/local-dep/index.js"
        self.assertNotEqual(stat_of(patched_a)[:2], stat_of(patched_b)[:2])
        self.assertEqual(stat_of(patched_a)[2], 1)
        # No symlink in a checkout is absolute or escapes the checkout.
        for repo in (repo_a, repo_b):
            for path in (repo / "frontend/web/node_modules").rglob("*"):
                if path.is_symlink():
                    target = os.readlink(path)
                    self.assertFalse(os.path.isabs(target), "%s is absolute" % path)
                    resolved = os.path.realpath(path)
                    self.assertTrue(resolved.startswith(os.path.realpath(repo / "frontend/web")),
                                    "%s escapes the checkout: %s" % (path, resolved))
        # Mutating a writable package in checkout A does not change checkout B.
        (repo_a / "frontend/web/node_modules/.pnpm/native-addon@file+vendor+native-addon-2.0.0.tgz/node_modules/native-addon/build/abi.json").write_text('{"abi":"mutated"}')
        self.assertEqual(read_abi(repo_b / "frontend/web/node_modules/native-addon/build/abi.json"), "147")

    def test_symlinks_are_recreated_on_a_cache_hit_and_live_in_the_checkout(self):
        repo = self.fresh_checkout("a")
        code, first, _, err = self.install(repo)
        self.assertEqual(code, 0, err)
        # Wipe the checkout's node_modules entirely, then hit the cache again.
        shutil.rmtree(repo / "frontend/web/node_modules")
        code, second, _, err = self.install(repo)
        self.assertEqual(code, 0, err)
        self.assertEqual(second["cache"], "hit")
        self.assertFalse(second["pnpm"]["invoked"])
        self.assertTrue((repo / "frontend/web/node_modules/local-dep").is_symlink())
        self.assertTrue((repo / "frontend/web/apps/web/node_modules/@host102/ui").is_symlink())
        self.assertTrue((repo / "frontend/web/packages/ui/node_modules/local-dep").is_symlink())
        self.assertIn("+web-1.0.0", read_js(repo / "frontend/web/apps/web/index.js"))
        # And no path in the manifest points into another checkout.
        manifest_path = self.cache / second["key"] / "manifest.json"
        manifest = json.loads(manifest_path.read_text())
        for entry in manifest["entries"]:
            if entry["type"] == "symlink":
                self.assertFalse(os.path.isabs(entry["target"]))


class PinnedInstallTest(Base):
    def test_frozen_offline_install_is_used_and_pnpm_is_pinned(self):
        repo = self.fresh_checkout("a")
        log = self.tmp / "pnpm.log"
        if log.exists():
            log.unlink()
        code, payload, _, err = self.install(repo, env={"HOST102_PNPM_LOG": str(log)})
        self.assertEqual(code, 0, err)
        lines = [json.loads(line) for line in log.read_text().splitlines() if line.strip()]
        installs = [row for row in lines if row["argv"] and row["argv"][0] == "install"]
        self.assertEqual(len(installs), 1)
        argv = installs[0]["argv"]
        self.assertIn("--frozen-lockfile", argv)
        self.assertIn("--offline", argv)
        self.assertIn("--store-dir", argv)
        self.assertIn("hardlink", argv)
        self.assertTrue(any("side-effects-cache=false" in word for word in argv))
        # A package manager that reports the wrong version is refused before installing.
        wrong = self.tmp / "pnpm-wrong.sh"
        wrong.write_text("#!/bin/sh\necho 10.14.0\n")
        wrong.chmod(0o755)
        repo2 = self.fresh_checkout("a", "wrong-pm")
        code, payload, _, _ = self.install(repo2, pnpm=wrong)
        self.assertEqual(code, 1)
        self.assertEqual(payload["error"], "package_manager_mismatch")
        self.assertIn("pnpm@10.15.1", payload["detail"])
        self.assertFalse((repo2 / "frontend/web/node_modules").exists())


class RealPnpmTest(Base):
    """Runs the same bootstrap against the real pnpm 10.15.1 when it is on PATH.

    Skipped (not failed) when pnpm 10.15.1 is not installed, so `make verify` stays runnable on
    a machine with only Rust, git and Python; the simulated tests above still run everywhere.
    """

    def real_pnpm(self):
        try:
            proc = subprocess.run(["pnpm", "--version"], capture_output=True, text=True)
        except OSError:
            return None
        version = proc.stdout.strip()
        return "pnpm" if proc.returncode == 0 and version == "10.15.1" else None

    def test_real_pnpm_frozen_offline_install_and_hardlink_reuse(self):
        pnpm = self.real_pnpm()
        if pnpm is None:
            self.skipTest("pnpm 10.15.1 is not on PATH")
        env = {"HOST102_SIMULATED_ABI": "147"}
        co_a = self.fresh_checkout("a", "real-a")
        code, first, _, err = self.install(co_a, pnpm=pnpm, env=env)
        self.assertEqual(code, 0, err)
        self.assertEqual(first["cache"], "miss-published")
        self.assertEqual(first["pnpm"]["version"], "10.15.1")
        self.assertEqual(first["import_method"], "hardlink")
        web_a = co_a / "frontend/web"
        self.assertIn("local-dep@1.0.0-patched", read_js(web_a / "node_modules/local-dep/index.js"))
        self.assertIn("+web-1.0.0", read_js(web_a / "apps/web/index.js"))
        self.assertIn("'ui-1.0.0'", read_js(web_a / "apps/web/node_modules/@host102/ui/index.js"))
        self.assertEqual(read_abi(web_a / "node_modules/native-addon/build/abi.json"), "147")
        # second checkout: cache hit, no pnpm invocation, links recreated locally
        co_b = self.fresh_checkout("a", "real-b")
        code, second, _, err = self.install(co_b, pnpm=pnpm, env=env)
        self.assertEqual(code, 0, err)
        self.assertEqual(second["cache"], "hit")
        self.assertFalse(second["pnpm"]["invoked"])
        self.assertEqual(second["key"], first["key"])
        web_b = co_b / "frontend/web"
        self.assertIn("local-dep@1.0.0-patched", read_js(web_b / "node_modules/local-dep/index.js"))
        self.assertIn("'ui-1.0.0'", read_js(web_b / "apps/web/node_modules/@host102/ui/index.js"))
        self.assertTrue((web_b / "node_modules/local-dep").is_symlink())
        self.assertTrue((web_b / "apps/web/node_modules/@host102/ui").is_symlink())
        # shared content package hardlinked from the store; writable trees are distinct inodes
        shared_a = web_a / "node_modules/.pnpm/shared-lib@file+vendor+shared-lib-1.0.0.tgz/node_modules/shared-lib/big.txt"
        shared_b = web_b / "node_modules/.pnpm/shared-lib@file+vendor+shared-lib-1.0.0.tgz/node_modules/shared-lib/big.txt"
        self.assertEqual(os.lstat(shared_a).st_ino, os.lstat(shared_b).st_ino)
        self.assertGreaterEqual(os.lstat(shared_a).st_nlink, 2)
        native_a = web_a / "node_modules/.pnpm/native-addon@file+vendor+native-addon-2.0.0.tgz/node_modules/native-addon/index.js"
        native_b = web_b / "node_modules/.pnpm/native-addon@file+vendor+native-addon-2.0.0.tgz/node_modules/native-addon/index.js"
        self.assertNotEqual(os.lstat(native_a).st_ino, os.lstat(native_b).st_ino)
        self.assertEqual(os.lstat(native_a).st_nlink, 1)
        # revision B with the real pnpm: new key, new content
        subprocess.run(["git", "-C", str(co_a), "checkout", "-q", self.desc["rev_b"]],
                       check=True, capture_output=True)
        code, rev_b, _, err = self.install(co_a, pnpm=pnpm, env={"HOST102_SIMULATED_ABI": "147"})
        self.assertEqual(code, 0, err)
        self.assertEqual(rev_b["cache"], "miss-published")
        self.assertNotEqual(rev_b["key"], first["key"])
        self.assertIn("local-dep@2.0.0-patched", read_js(web_a / "node_modules/local-dep/index.js"))
        self.assertIn("+web-2.0.0", read_js(web_a / "apps/web/index.js"))


class SecretInLogsTest(Base):
    def test_secret_environment_values_do_not_appear_in_logs_or_manifests(self):
        repo = self.fresh_checkout("a")
        env = {"NPM_TOKEN": "very-secret-abc", "MY_API_KEY": "another-secret-xyz"}
        code, payload, stdout, stderr = self.install(repo, env=env)
        self.assertEqual(code, 0, stderr)
        self.assertNotIn("very-secret-abc", stdout)
        self.assertNotIn("another-secret-xyz", stdout)
        self.assertNotIn("very-secret-abc", stderr)
        self.assertNotIn("another-secret-xyz", stderr)
        for path in self.cache.rglob("*"):
            if path.is_file():
                text = path.read_text(errors="ignore")
                self.assertNotIn("very-secret-abc", text)
                self.assertNotIn("another-secret-xyz", text)


class BenchAndReportTest(Base):
    def test_bench_reports_cold_warm_and_unique_disk_and_marks_simulated(self):
        proc = subprocess.run([sys.executable, str(EXP / "bench.py"), "--pnpm", "fake", "--json"],
                              capture_output=True, text=True, timeout=HANG_SECONDS)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        report = json.loads(proc.stdout)
        self.assertEqual(report["evidence"], "simulated")
        self.assertIn("simulated", report["label"])
        self.assertEqual(report["cold"]["payload"]["cache"], "miss-published")
        self.assertEqual(report["warm_new_checkout"]["payload"]["cache"], "hit")
        self.assertEqual(report["warm_same_checkout"]["payload"]["cache"], "hit")
        self.assertGreater(report["cold"]["elapsed_ms"], 0)
        self.assertGreater(report["warm_new_checkout"]["elapsed_ms"], 0)
        disk = report["disk"]
        self.assertGreater(disk["unique_bytes"], 0)
        # unique <= sum of logical sizes: shared hardlinks are counted once.
        total_logical = sum(row["logical_bytes"] for row in disk["per_path"].values())
        self.assertLessEqual(disk["unique_bytes"], total_logical)
        # The shared-lib content is shared between store and both checkouts.
        self.assertGreater(disk["per_path"]["checkout_1_node_modules"]["shared_bytes"], 0)
        self.assertGreater(disk["per_path"]["store"]["shared_bytes"], 0)
        # Unknowns are null, never 0.
        for key in ("cow_clone_duplication", "network_time", "real_registry_download"):
            self.assertIsNone(report["unknowns"][key])


if __name__ == "__main__":
    runner = unittest.TextTestRunner(stream=sys.stdout, verbosity=2)
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    result = runner.run(side_by_side(suite))
    total = result.testsRun
    skipped = len(result.skipped)
    passed = total - len(result.failures) - len(result.errors) - skipped
    suffix = ", %d skipped" % skipped if skipped else ""
    print("host102 tests: %d/%d passed%s" % (passed, total, suffix))
    sys.exit(0 if not result.failures and not result.errors else 1)
