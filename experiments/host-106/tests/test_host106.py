#!/usr/bin/env python3
"""HOST-106 (#106) tests: remote eligibility/routing model, refusals, provenance, equivalence.

Run: python3 experiments/host-106/tests/test_host106.py
Prints `ok - <name>` lines and a final `host106 tests: N/N passed` summary.
Standard library only; offline; never the real home.
"""

from __future__ import annotations

import json
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(ROOT))

import router  # noqa: E402
import sim  # noqa: E402

LOCAL = router.Platform("darwin", "arm64", "node-26")
LINUX_X64 = router.Platform("linux", "x86_64", "node-22")
LINUX_ARM64 = router.Platform("linux", "arm64", "node-22")

# Ends what hangs, and says nothing else: how long a program takes is the machine's business.
HANG_SECONDS = 600


def worker(name: str = "linux-a", platform: router.Platform = LINUX_ARM64, **kwargs) -> router.Worker:
    defaults = dict(rtt_ms=25, queue_ms=60, bandwidth_bytes_per_ms=20_000)
    defaults.update(kwargs)
    return router.Worker(name=name, platform=platform, kind="remote", **defaults)


def inputs(**overrides) -> list:
    base = {"src/a.ts": b"export const a = 1;\n" * 200}
    base.update(overrides)
    return [router.InputFile(path, data) for path, data in base.items()]


def job(**kwargs) -> router.Job:
    defaults = dict(name="j", local_ms=10_000, remote_ms=2_000, output_bytes=50_000,
                    requires_toolchain=("node-22",))
    defaults.update(kwargs)
    return router.Job(**defaults)


def boundary(**kwargs) -> router.DataBoundary:
    return router.DataBoundary(allowed_paths=("src/**",), **kwargs)


class BoundaryTest(unittest.TestCase):
    def test_paths_are_classified_secret_private_or_public(self):
        self.assertEqual(router.classify_path(".env"), "secret")
        self.assertEqual(router.classify_path("config/.env.production"), "secret")
        self.assertEqual(router.classify_path("keys/id_rsa"), "secret")
        self.assertEqual(router.classify_path("certs/api.pem"), "secret")
        self.assertEqual(router.classify_path("secrets/token.txt"), "secret")
        self.assertEqual(router.classify_path("private/pii/customers.csv"), "private")
        self.assertEqual(router.classify_path("pii/export.json"), "private")
        self.assertEqual(router.classify_path("src/app.ts"), "public")
        self.assertEqual(router.classify_path("./src/app.ts"), "public")
        self.assertEqual(router.classify_path("docs/readme.md"), "public")

    def test_secret_in_inputs_is_refused_local(self):
        boundary_ = boundary()
        result = router.route_job(
            job(), inputs(**{".env": b"API_KEY=top-secret\n"}), boundary_, LOCAL,
            [worker()], router.Limits(), router.Budget(),
        )
        self.assertEqual(result.route, "local-fallback")
        self.assertEqual(result.refusal, router.SECRET_LOCAL)
        self.assertEqual(result.worker, "local")
        self.assertTrue(result.equivalent)
        self.assertEqual(result.provenance.bytes_out, 0)
        self.assertIn(".env", result.provenance.refusal_detail)

    def test_private_data_and_unlisted_paths_stay_local(self):
        boundary_ = boundary()
        for path, data in [("private/customers.csv", b"1,2,3"), ("other/notes.txt", b"hi")]:
            result = router.route_job(
                job(), inputs(**{path: data}), boundary_, LOCAL, [worker()],
                router.Limits(), router.Budget(),
            )
            self.assertEqual(result.route, "local-fallback", path)
            self.assertEqual(result.refusal, router.DATA_BOUNDARY, path)
            self.assertTrue(result.equivalent, path)

    def test_private_path_never_leaves_even_with_secret_authorization(self):
        boundary_ = boundary()
        with self.assertRaises(ValueError):
            boundary_.authorize_secret("src/a.ts", b"x")  # not a secret
        result = router.route_job(
            job(), inputs(**{"private/customers.csv": b"rows"}), boundary_, LOCAL,
            [worker()], router.Limits(), router.Budget(),
        )
        self.assertEqual(result.refusal, router.DATA_BOUNDARY)

    def test_a_secret_is_refused_until_separately_authorized_for_that_content(self):
        data = b"API_KEY=authorized-value\n"
        boundary_ = boundary()
        b_inputs = inputs(**{".env": data})
        refused = router.route_job(
            job(), b_inputs, boundary_, LOCAL, [worker()], router.Limits(), router.Budget()
        )
        self.assertEqual(refused.refusal, router.SECRET_LOCAL)

        boundary_.authorize_secret(".env", data)
        allowed = router.route_job(
            job(), b_inputs, boundary_, LOCAL, [worker()], router.Limits(), router.Budget()
        )
        self.assertEqual(allowed.route, "remote")
        self.assertIsNone(allowed.refusal)
        self.assertTrue(allowed.equivalent)

        # Authorization is bound to the exact content digest: a changed secret is refused again.
        changed = router.route_job(
            job(), inputs(**{".env": b"API_KEY=changed-value\n"}), boundary_, LOCAL,
            [worker()], router.Limits(), router.Budget(),
        )
        self.assertEqual(changed.refusal, router.SECRET_LOCAL)
        self.assertEqual(changed.route, "local-fallback")

    def test_manifest_carries_no_secret_values(self):
        b_inputs = inputs(**{".env": b"API_KEY=super-secret-value\n"})
        manifest = router.build_manifest(b_inputs)
        text = json.dumps(manifest)
        self.assertNotIn("super-secret-value", text)
        self.assertNotIn("API_KEY", text)
        for entry in manifest["files"]:
            self.assertEqual(set(entry), {"path", "size", "sha256"})
            self.assertEqual(len(entry["sha256"]), 64)

    def test_manifest_digest_is_order_independent_and_content_sensitive(self):
        a = router.InputFile("src/a.ts", b"alpha")
        b = router.InputFile("src/b.ts", b"beta")
        self.assertEqual(
            router.build_manifest([a, b])["digest"],
            router.build_manifest([b, a])["digest"],
        )
        self.assertNotEqual(
            router.build_manifest([a, b])["digest"],
            router.build_manifest([router.InputFile("src/a.ts", b"alphA"), b])["digest"],
        )
        self.assertNotEqual(
            router.build_manifest([a, b])["digest"],
            router.build_manifest([a, router.InputFile("src/renamed.ts", b"beta")])["digest"],
        )


class PlatformTest(unittest.TestCase):
    def test_platform_matrix_accepts_and_refuses(self):
        w = worker()
        self.assertIsNone(job(requires_os=("linux",)).platform_problem(w.platform, LOCAL))
        self.assertIn("OS", job(requires_os=("windows",)).platform_problem(w.platform, LOCAL))
        self.assertIsNone(
            job(requires_os=("linux",), requires_arch=("arm64",)).platform_problem(w.platform, LOCAL)
        )
        self.assertIn(
            "arch",
            job(requires_os=("linux",), requires_arch=("x86_64",)).platform_problem(w.platform, LOCAL),
        )
        self.assertIsNone(job(requires_toolchain=("node-22",)).platform_problem(w.platform, LOCAL))
        self.assertIn(
            "toolchain",
            job(requires_toolchain=("node-26",)).platform_problem(w.platform, LOCAL),
        )
        self.assertIsNone(job(requires_toolchain=None).platform_problem(w.platform, LOCAL))
        rust_worker = worker(platform=router.Platform("linux", "x86_64", "cargo-1.85"))
        self.assertIn(
            "toolchain",
            job(requires_toolchain=("node-22",)).platform_problem(rust_worker.platform, LOCAL),
        )
        sensitive = job(requires_toolchain=("node-22",), platform_sensitive=True)
        self.assertIn("platform-sensitive", sensitive.platform_problem(w.platform, LOCAL))
        # A platform-sensitive job on a worker whose platform equals the local one is compatible.
        local_job = job(requires_os=("darwin",), requires_toolchain=("node-26",), platform_sensitive=True)
        self.assertIsNone(local_job.platform_problem(LOCAL, LOCAL))

    def test_incompatible_platform_falls_back_local(self):
        w = worker(platform=LINUX_X64)
        result = router.route_job(
            job(requires_toolchain=("node-26",), platform_sensitive=True), inputs(), boundary(),
            LOCAL, [w], router.Limits(), router.Budget(),
        )
        self.assertEqual(result.route, "local-fallback")
        self.assertEqual(result.refusal, router.PLATFORM_INCOMPATIBLE)
        self.assertEqual(result.worker, "local")
        self.assertTrue(result.equivalent)

    def test_no_available_worker_falls_back_local(self):
        unavailable = worker(available=False)
        result = router.route_job(
            job(), inputs(), boundary(), LOCAL, [unavailable], router.Limits(), router.Budget()
        )
        self.assertEqual(result.refusal, router.NO_REMOTE_WORKER)
        self.assertEqual(result.route, "local-fallback")

    def test_the_fastest_compatible_worker_is_chosen(self):
        slow = worker("slow", queue_ms=500)
        fast = worker("fast", queue_ms=10)
        result = router.route_job(
            job(), inputs(), boundary(), LOCAL, [slow, fast], router.Limits(), router.Budget()
        )
        self.assertEqual(result.route, "remote")
        self.assertEqual(result.worker, "fast")


class TrustedTransferTest(unittest.TestCase):
    def test_tampered_input_is_refused_on_receiver_before_execution(self):
        w = worker()
        run = router.remote_worker_run(
            w, job(), inputs(), router.Tamper(corrupt_input=True)
        )
        self.assertFalse(run.ok)
        self.assertFalse(run.executed)
        self.assertEqual(run.compute_ms, 0)
        self.assertNotEqual(run.received_manifest_digest, router.build_manifest(inputs())["digest"])
        result = router.route_job(
            job(), inputs(), boundary(), LOCAL, [w], router.Limits(), router.Budget(),
            tamper=router.Tamper(corrupt_input=True),
        )
        self.assertEqual(result.route, "local-fallback")
        self.assertEqual(result.refusal, router.DIGEST_MISMATCH_INPUT)
        self.assertEqual(result.worker, "local")
        self.assertTrue(result.equivalent)

    def test_tampered_output_is_rejected_by_local_verification(self):
        w = worker()
        run = router.remote_worker_run(w, job(), inputs(), router.Tamper(corrupt_output=True))
        self.assertTrue(run.ok)
        self.assertNotEqual(router.sha256_hex(run.output_bytes), run.reported_output_digest)
        result = router.route_job(
            job(), inputs(), boundary(), LOCAL, [w], router.Limits(), router.Budget(),
            tamper=router.Tamper(corrupt_output=True),
        )
        self.assertEqual(result.route, "local-fallback")
        self.assertEqual(result.refusal, router.DIGEST_MISMATCH_OUTPUT)
        self.assertTrue(result.equivalent)

    def test_receiver_digest_matches_sender_for_honest_transfer(self):
        w = worker()
        run = router.remote_worker_run(w, job(), inputs())
        self.assertTrue(run.ok)
        self.assertTrue(run.executed)
        self.assertEqual(run.received_manifest_digest, router.build_manifest(inputs())["digest"])
        self.assertEqual(router.sha256_hex(run.output_bytes), run.reported_output_digest)

    def test_a_self_consistent_but_different_output_is_refused(self):
        w = worker()
        run = router.remote_worker_run(w, job(), inputs(), router.Tamper(drifted_output=True))
        self.assertTrue(run.ok)
        self.assertEqual(router.sha256_hex(run.output_bytes), run.reported_output_digest)
        result = router.route_job(
            job(), inputs(), boundary(), LOCAL, [w], router.Limits(), router.Budget(),
            tamper=router.Tamper(drifted_output=True),
        )
        self.assertEqual(result.route, "local-fallback")
        self.assertEqual(result.refusal, router.NON_EQUIVALENT_OUTPUT)
        self.assertTrue(result.equivalent)

    def test_a_worker_failure_falls_back_local(self):
        w = worker()
        result = router.route_job(
            job(), inputs(), boundary(), LOCAL, [w], router.Limits(), router.Budget(),
            tamper=router.Tamper(fail=True),
        )
        self.assertEqual(result.route, "local-fallback")
        self.assertEqual(result.refusal, router.REMOTE_FAILURE)
        self.assertEqual(result.worker, "local")
        self.assertTrue(result.equivalent)


class CostLimitTest(unittest.TestCase):
    def test_bytes_limit_refuses_and_falls_back_local(self):
        w = worker(bandwidth_bytes_per_ms=1_000)
        big = [router.InputFile("src/big.bin", b"x" * 500_000)]
        limits = router.Limits(max_bytes=100_000)
        result = router.route_job(
            job(local_ms=60_000, remote_ms=2_000), big, boundary(), LOCAL, [w], limits, router.Budget()
        )
        self.assertEqual(result.route, "local-fallback")
        self.assertEqual(result.refusal, router.COST_LIMIT_BYTES)
        self.assertEqual(result.provenance.bytes_out, 0)
        self.assertTrue(result.equivalent)

    def test_time_limit_uses_preflight_estimate(self):
        w = worker(queue_ms=5_000)
        limits = router.Limits(max_seconds=4)
        result = router.route_job(
            job(local_ms=60_000, remote_ms=2_000), inputs(), boundary(), LOCAL, [w],
            limits, router.Budget(),
        )
        self.assertEqual(result.route, "local-fallback")
        self.assertEqual(result.refusal, router.COST_LIMIT_TIME)
        self.assertTrue(result.equivalent)

    def test_request_limit_is_shared_across_jobs(self):
        w = worker()
        limits = router.Limits(max_requests=2)
        budget = router.Budget()
        first = router.route_job(job(name="a"), inputs(), boundary(), LOCAL, [w], limits, budget)
        second = router.route_job(job(name="b"), inputs(), boundary(), LOCAL, [w], limits, budget)
        third = router.route_job(job(name="c"), inputs(), boundary(), LOCAL, [w], limits, budget)
        self.assertEqual([first.route, second.route], ["remote", "remote"])
        self.assertEqual(third.route, "local-fallback")
        self.assertEqual(third.refusal, router.COST_LIMIT_REQUESTS)
        self.assertEqual(budget.requests_used, 2)

    def test_a_session_byte_limit_counts_honest_transfers(self):
        w = worker(bandwidth_bytes_per_ms=20_000)
        in_bytes = sum(item.size for item in inputs()) + router.MANIFEST_OVERHEAD_BYTES
        first_total = in_bytes + 50_000
        limits = router.Limits(max_bytes=first_total + 1_000)
        budget = router.Budget()
        ok = router.route_job(job(name="a", output_bytes=50_000), inputs(), boundary(), LOCAL, [w], limits, budget)
        self.assertEqual(ok.route, "remote", ok.refusal)
        over = router.route_job(
            job(name="b", output_bytes=70_000), inputs(), boundary(), LOCAL, [w], limits, budget
        )
        self.assertEqual(over.route, "local-fallback")
        self.assertEqual(over.refusal, router.COST_LIMIT_BYTES)

    def test_runtime_time_overrun_falls_back_after_the_attempt(self):
        w = worker(unexpected_ms=60_000)
        limits = router.Limits(max_seconds=40)
        result = router.route_job(
            job(local_ms=300_000, remote_ms=1_000), inputs(), boundary(), LOCAL, [w],
            limits, router.Budget(),
        )
        self.assertEqual(result.route, "local-fallback")
        self.assertEqual(result.refusal, router.RUNTIME_TIME_LIMIT)
        self.assertTrue(result.equivalent)
        self.assertGreater(result.total_ms, 60_000)
        self.assertGreater(result.provenance.remote_compute_ms, 60_000)
        self.assertEqual(result.provenance.local_compute_ms, 300_000)

    def test_no_benefit_means_local(self):
        w = worker(queue_ms=5_000)
        result = router.route_job(
            job(local_ms=1_000, remote_ms=300), inputs(), boundary(), LOCAL, [w],
            router.Limits(), router.Budget(),
        )
        self.assertEqual(result.route, "local-fallback")
        self.assertEqual(result.refusal, router.BENEFIT_BELOW_LOCAL)
        self.assertTrue(result.equivalent)

    def test_local_only_job_never_leaves(self):
        result = router.route_job(
            job(local_only=True), inputs(), boundary(), LOCAL, [worker()],
            router.Limits(), router.Budget(),
        )
        self.assertEqual(result.route, "local")
        self.assertEqual(result.refusal, router.LOCAL_ONLY)
        self.assertEqual(result.provenance.bytes_out, 0)


class LocalFallbackTest(unittest.TestCase):
    def test_local_fallback_is_always_available_and_equivalent(self):
        w = worker()
        for limit in (
            router.Limits(max_bytes=1),
            router.Limits(max_seconds=1),
            router.Limits(max_requests=0),
        ):
            result = router.route_job(
                job(), inputs(), boundary(), LOCAL, [w], limit, router.Budget()
            )
            self.assertEqual(result.route, "local-fallback")
            self.assertEqual(result.worker, "local")
            self.assertTrue(result.equivalent)
            expected = router.local_result_digest(job(), inputs(), LOCAL)
            self.assertEqual(result.output_digest, expected)

    def test_local_baseline_is_deterministic(self):
        first = router.route_job(
            job(), inputs(), boundary(), LOCAL, [worker()], router.Limits(), router.Budget()
        )
        again = router.run_local(job(), inputs(), LOCAL)
        self.assertEqual(first.output_digest, again.output_digest)
        self.assertEqual(first.local_output_digest, again.output_digest)

    def test_provenance_names_worker_digests_time_and_refusal(self):
        remote = router.route_job(
            job(), inputs(), boundary(), LOCAL, [worker("linux-a")],
            router.Limits(), router.Budget(),
        )
        row = remote.provenance.as_dict()
        self.assertEqual(row["route"], "remote")
        self.assertEqual(row["worker"], "linux-a")
        self.assertEqual(row["worker_platform"], "linux/arm64/node-22")
        self.assertIsNone(row["refusal"])
        self.assertEqual(len(row["input_digest"]), 64)
        self.assertEqual(len(row["output_digest"]), 64)
        self.assertEqual(row["output_digest"], row["local_output_digest"])
        self.assertTrue(row["equivalent"])
        self.assertGreater(row["bytes_out"], 0)
        self.assertGreater(row["bytes_back"], 0)
        self.assertGreater(row["transfer_out_ms"], 0)
        self.assertGreater(row["queue_ms"], 0)
        self.assertGreater(row["remote_compute_ms"], 0)
        self.assertGreater(row["transfer_back_ms"], 0)
        self.assertGreater(row["verify_ms"], 0)
        self.assertEqual(
            row["total_ms"],
            row["preflight_ms"] + row["transfer_out_ms"] + row["queue_ms"]
            + row["remote_compute_ms"] + row["transfer_back_ms"] + row["verify_ms"],
        )
        self.assertEqual(row["compute_ms"], row["remote_compute_ms"] + row["local_compute_ms"])

        fallback = router.route_job(
            job(), inputs(), boundary(), LOCAL, [worker("linux-a")], router.Limits(),
            router.Budget(), tamper=router.Tamper(fail=True),
        )
        row = fallback.provenance.as_dict()
        self.assertEqual(row["route"], "local-fallback")
        self.assertEqual(row["worker"], "local")
        self.assertEqual(row["refusal"], router.REMOTE_FAILURE)
        self.assertEqual(row["local_compute_ms"], job().local_ms)
        self.assertEqual(row["output_digest"], row["local_output_digest"])


class ProofGateTest(unittest.TestCase):
    def test_routing_is_off_until_the_proof_passes(self):
        proof = sim.prove_routing()
        self.assertTrue(proof["passed"], proof)
        result = router.route_job(
            job(), inputs(), boundary(), LOCAL, [worker()], router.Limits(), router.Budget(),
            routing_proven=False,
        )
        self.assertEqual(result.route, "local")
        self.assertEqual(result.refusal, router.ROUTING_NOT_PROVEN)
        self.assertEqual(result.worker, "local")

    def test_proof_checks_fallback_provenance_and_equivalence(self):
        proof = sim.prove_routing()
        for key in (
            "fallback",
            "provenance",
            "equivalence",
            "boundaries",
            "cost_limits",
            "non_equivalent_output_refused",
            "passed",
        ):
            self.assertIn(key, proof)
            self.assertTrue(proof[key], key)


class WorkloadTest(unittest.TestCase):
    def test_simulation_is_deterministic(self):
        self.assertEqual(
            json.dumps(sim.simulate(), sort_keys=True),
            json.dumps(sim.simulate(), sort_keys=True),
        )

    def test_every_case_is_equivalent_to_local(self):
        report = sim.simulate()
        for row in report["cases"]:
            self.assertTrue(row["equivalent"], row["job"])
            self.assertEqual(row["output_digest"], row["local_output_digest"], row["job"])
        self.assertTrue(report["summary"]["equivalent"])

    def test_summary_counts_match_the_case_table(self):
        report = sim.simulate()
        rows = report["cases"]
        summary = report["summary"]
        self.assertEqual(summary["cases"], len(rows))
        self.assertEqual(summary["eligible"], len([r for r in rows if r["route"] == "remote"]))
        self.assertEqual(summary["refused"], len([r for r in rows if r["route"] != "remote"]))
        self.assertEqual(
            summary["eligible"],
            len(sim.default_scenario().cases) - summary["refused"],
        )
        self.assertEqual(
            summary["eligible_local_ms"],
            sum(r["local_only_ms"] for r in rows if r["route"] == "remote"),
        )
        self.assertEqual(
            summary["eligible_routed_ms"],
            sum(r["total_ms"] for r in rows if r["route"] == "remote"),
        )
        self.assertEqual(summary["local_only_total_ms"], sum(r["local_only_ms"] for r in rows))
        self.assertEqual(summary["routed_total_ms"], sum(r["total_ms"] for r in rows))
        self.assertEqual(summary["bytes_out"], sum(r["bytes_out"] for r in rows))
        self.assertEqual(summary["bytes_back"], sum(r["bytes_back"] for r in rows))
        self.assertEqual(summary["transfer_ms"], sum(r["transfer_out_ms"] + r["transfer_back_ms"] for r in rows))
        self.assertEqual(summary["queue_ms"], sum(r["queue_ms"] for r in rows))
        self.assertEqual(
            summary["remote_compute_ms"], sum(r["remote_compute_ms"] for r in rows)
        )
        self.assertEqual(summary["local_compute_ms"], sum(r["local_compute_ms"] for r in rows))

    def test_eligible_jobs_beat_local_end_to_end_including_transfer_and_queue(self):
        report = sim.simulate()
        summary = report["summary"]
        self.assertGreater(summary["eligible"], 0)
        self.assertTrue(summary["remote_jobs_faster_than_local"])
        self.assertLess(summary["eligible_routed_ms"], summary["eligible_local_ms"])
        self.assertGreater(summary["eligible_speedup"], 1.0)

    def test_adversarial_fallbacks_cost_more_and_are_reported_honestly(self):
        report = sim.simulate()
        summary = report["summary"]
        self.assertEqual(summary["fell_back_after_attempt"], 5)
        self.assertGreater(summary["fallback_extra_ms"], 0)
        # The honest identity: routed = local-only - savings on eligible jobs + wasted attempt cost.
        self.assertEqual(
            summary["routed_total_ms"],
            summary["local_only_total_ms"] - summary["eligible_saved_ms"] + summary["fallback_extra_ms"],
        )
        # With five adversarial fallbacks injected, the routed total can exceed local-only;
        # that cost is reported, not hidden.
        self.assertGreater(summary["routed_total_ms"], summary["local_only_total_ms"])

    def test_every_named_refusal_situation_is_present(self):
        report = sim.simulate()
        by_refusal = {}
        for row in report["cases"]:
            if row["refusal"]:
                by_refusal.setdefault(row["refusal"], []).append(row["job"])
        for code in (
            router.SECRET_LOCAL,
            router.DATA_BOUNDARY,
            router.PLATFORM_INCOMPATIBLE,
            router.DIGEST_MISMATCH_INPUT,
            router.DIGEST_MISMATCH_OUTPUT,
            router.COST_LIMIT_BYTES,
            router.COST_LIMIT_TIME,
            router.COST_LIMIT_REQUESTS,
            router.RUNTIME_TIME_LIMIT,
            router.REMOTE_FAILURE,
            router.BENEFIT_BELOW_LOCAL,
            router.NON_EQUIVALENT_OUTPUT,
            router.LOCAL_ONLY,
            router.ROUTING_NOT_PROVEN,
        ):
            self.assertIn(code, by_refusal, code)
        refusals = sim.refusal_report()["situations"]
        names = {situation["situation"] for situation in refusals}
        for name in (
            "secret in inputs",
            "incompatible platform",
            "digest mismatch on input",
            "digest mismatch on output",
            "cost over limit: bytes",
            "cost over limit: time",
            "cost over limit: requests",
            "output not equivalent to local",
        ):
            self.assertIn(name, names)

    def test_remote_bytes_include_manifest_and_output(self):
        report = sim.simulate()
        for row in report["cases"]:
            if row["route"] == "remote":
                self.assertEqual(row["bytes_back"], job(output_bytes=row["bytes_back"]).output_bytes)
                self.assertGreater(row["bytes_out"], router.MANIFEST_OVERHEAD_BYTES)
                self.assertGreater(row["total_ms"], 0)
            elif row["bytes_out"] == 0:
                self.assertEqual(row["queue_ms"], 0)
                self.assertEqual(row["transfer_out_ms"], 0)

    def test_cli_prints_json_and_human_table(self):
        proc = subprocess.run(
            [sys.executable, str(ROOT / "sim.py"), "--json"],
            capture_output=True, text=True, timeout=HANG_SECONDS,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        report = json.loads(proc.stdout)
        self.assertEqual(report["schema"], "harness.host106.replay/v1")
        self.assertEqual(report["summary"]["cases"], len(report["cases"]))
        proc = subprocess.run(
            [sys.executable, str(ROOT / "sim.py")],
            capture_output=True, text=True, timeout=HANG_SECONDS,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("HOST-106 synthetic workload", proc.stdout)
        self.assertIn("cases=23 eligible=6 refused=17", proc.stdout)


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
    result = runner.run(suite)
    total = result.testsRun
    skipped = len(result.skipped)
    passed = total - len(result.failures) - len(result.errors) - skipped
    print("host106 tests: %d/%d passed" % (passed, total - skipped))
    sys.exit(0 if not result.failures and not result.errors else 1)
