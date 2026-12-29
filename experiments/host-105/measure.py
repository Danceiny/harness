#!/usr/bin/env python3
"""HOST-105 (#105) measurement: count real misses, hits and joins, and read the learned p95 and
avoided seconds from `harness resource costs --json`.

Runs the real binary in a scratch `HARNESS_HOME`; no network; never the real `~/.harness`.
The p95 sample list is a hand-checked fixture written into the checkout's cost record (20 samples
1..20 → nearest-rank rank ceil(0.95 × 20) = 19 → 19.0s), so the replay is deterministic and quick;
the samples that the product records on its own (one per real execution) are shown separately.
"""

from __future__ import annotations

import json
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

from fixture import HANG_SECONDS, Sandbox, count_runs, evidence_of, project_toml  # noqa: E402


def costs_of(box: Sandbox, repo: Path) -> list:
    result = box.run(["resource", "costs", "--json"], cwd=repo, check=True)
    return json.loads(result.stdout)["costs"]


def main() -> int:
    box = Sandbox("host105-measure-")
    try:
        counter = box.root / "runs"
        release = box.root / "release"
        verify = "sh -c 'echo run >> %s'" % counter
        extra = '\n[[gates.input]]\nkind = "file"\nvalue = "Cargo.lock"\n'
        repo = box.repo("measure", project_toml("h105-measure", verify, extra), files={"Cargo.lock": "lock-1\n"})

        first = box.run(["verify"], cwd=repo, check=True)
        second = box.run(["verify"], cwd=repo, check=True)
        assert "cached: unchanged since" in second.stdout, second.stdout
        assert evidence_of(first.stdout) == evidence_of(second.stdout)
        (repo / "Cargo.lock").write_text("lock-2\n", encoding="utf-8")
        third = box.run(["verify"], cwd=repo, check=True)
        assert "cached" not in third.stdout, third.stdout
        fourth = box.run(["verify"], cwd=repo, check=True)
        assert "cached: unchanged since" in fourth.stdout, fourth.stdout

        # A changed input and two concurrent checks: one execution, the second joins in flight.
        (repo / "Cargo.lock").write_text("lock-3\n", encoding="utf-8")
        body = "i=0; while [ ! -f %s ]; do i=$((i+1)); [ $i -gt 12000 ] && exit 7; sleep 0.05; done" % release
        (repo / ".harness" / "project.toml").write_text(
            project_toml("h105-measure", "sh -c 'echo run >> %s; %s'" % (counter, body), extra),
            encoding="utf-8",
        )
        box.commit(repo, "gated check")
        producer = box.spawn(["verify"], cwd=repo)
        deadline = time.monotonic() + HANG_SECONDS
        while time.monotonic() < deadline:
            claims = list((box.home / "engineers").rglob("inflight/*.json"))
            if any(json.loads(p.read_text(encoding="utf-8")).get("pid") for p in claims):
                break
            time.sleep(0.05)
        waiter = box.spawn(["verify"], cwd=repo)
        deadline = time.monotonic() + HANG_SECONDS
        while time.monotonic() < deadline:
            claims = list((box.home / "engineers").rglob("inflight/*.json"))
            if any(json.loads(p.read_text(encoding="utf-8")).get("waiters") for p in claims):
                break
            time.sleep(0.05)
        release.write_text("go\n", encoding="utf-8")
        out_producer, err_producer = producer.communicate(timeout=HANG_SECONDS)
        out_waiter, err_waiter = waiter.communicate(timeout=HANG_SECONDS)
        assert producer.returncode == 0, out_producer + err_producer
        assert waiter.returncode == 0, out_waiter + err_waiter
        assert "joined in flight" in out_waiter, out_waiter
        assert evidence_of(out_producer) == evidence_of(out_waiter)

        # The hand-checked p95 fixture on the current key: 20 samples 1..20 → p95 19.0s.
        state = next((box.home / "engineers").rglob("dod-costs.json"))
        book = json.loads(state.read_text(encoding="utf-8"))
        joined_evidence = evidence_of(out_producer)
        smaples_key = [key for key, entry in book.items() if entry.get("last_evidence") == joined_evidence][0]
        record = book[smaples_key]
        real_samples = list(record.get("samples", []))
        record["samples"] = list(range(1, 21))
        state.write_text(json.dumps(book), encoding="utf-8")
        hit = box.run(["verify"], cwd=repo, check=True)
        assert "(p95 19.0s, n=20;" in hit.stdout, hit.stdout

        rows = costs_of(box, repo)
        row = [r for r in rows if r["key"] == smaples_key][0]
        report = {
            "schema": "harness.host105.replay/v1",
            "misses": count_runs(counter),
            "hits": sum(r["hits"] for r in rows),
            "joined": sum(r.get("joined", 0) for r in rows),
            "avoided_runs": sum(r["avoided_runs"] for r in rows),
            "p95_s": row["p95_s"],
            "n": row["n"],
            "avoided_s": row["avoided_s"],
            "real_samples_before_fixture": len(real_samples),
            "costs": rows,
        }
        print(json.dumps(report, indent=2))
        return 0
    finally:
        box.close()


if __name__ == "__main__":
    sys.exit(main())
