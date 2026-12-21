#!/usr/bin/env python3
"""Check the recorded ORG-02 demonstration (experiments/worker-01/results/run.json) offline.

Runs no model and writes nothing: it reads `results/run.json` and the saved transcripts and
asserts the acceptance points of issue #29:

  1. after switching the executing tool, the owner, budget balance, deliverables, open items and
     evidence all survive, and each execution is traceable (tool, version, model, evidence,
     authority digest);
  2. cross-organization access is refused (exit 4), the policy in force and every authorization
     verdict are unchanged by the switch, and the same delivery is not double-counted;
  3. the old Engineer data migration sample reads and migrates cleanly;
  4. no machine-specific path was recorded.

Exit 0 when every check passes; 1 with the failing checks listed.
"""
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
RESULTS = HERE / "results"
CHECKS = []


def check(name, ok, detail=""):
    CHECKS.append((name, bool(ok), detail))


def main():
    path = RESULTS / "run.json"
    if not path.is_file():
        print("missing results/run.json — run run.py live first")
        return 1
    text = path.read_text(encoding="utf-8")
    data = json.loads(text)
    check("schema harness.worker/v1", data.get("schema") == "harness.worker/v1" and data.get("issue") == 29)

    for key, expect in (("A", {"org": "harness-rd", "owner": "maintainer", "delivery": "mainline:rd-run-1"}),
                        ("B", {"org": "pinecone-desk", "owner": "desk", "delivery": "mainline:desk-run-1"})):
        task = data["tasks"][key]
        worker = data["workers"][key]
        record = worker["worker"]
        executions = record["executions"]
        check(f"{key}: two executions, tools switched",
              len(executions) == 2 and executions[0]["tool"] == "claude" and executions[1]["tool"] == "codex",
              str([(e["tool"], e["version"]) for e in executions]))
        check(f"{key}: owner and org preserved",
              record["owner"] == expect["owner"] == task["owner"] and record["org"] == expect["org"] == task["org"])
        check(f"{key}: every execution has tool, version, model, task, evidence, authority",
              all(e["tool"] and e["version"] and e["version"] != "unknown" and e["model"] and e["task"] == task["id"]
                  and re.match(r"^E-\d{8}-[0-9a-f]{6}$", e["evidence"]) and len(e["authority"]) == 16
                  for e in executions))
        check(f"{key}: authority digest identical at both executions",
              executions[0]["authority"] == executions[1]["authority"])
        check(f"{key}: current tool is the second tool",
              record["current"]["tool"] == "codex" and record["current"]["version"] == executions[1]["version"])
        deliverables = record["deliverables"]
        check(f"{key}: deliverables recorded, content-addressed, one delivery key",
              len(deliverables) >= 1 and all(d["delivery"] == expect["delivery"] and len(d["sha256"]) == 64
                                             and d["versions"] for d in deliverables))
        check(f"{key}: no budget copy in worker.json (read from the ledger)",
              "budget" not in record and worker["budget"]["round"] == task["round"])
        budget = worker["budget"]
        check(f"{key}: budget balance present and not over budget",
              budget["capped"] and budget["settled_calls"] == 2 and budget["remaining_tokens"] > 0
              and budget["remaining_cost_micro"] > 0 and not budget["over_budget"])
        open_items = worker["open_items"]
        check(f"{key}: open items read from the task record (still open)",
              len(open_items) == 1 and open_items[0]["task"] == task["id"] and len(open_items[0]["open_dod"]) == 2)
        evidence = worker["evidence"]
        check(f"{key}: evidence of both steps listed",
              evidence == [executions[0]["evidence"], executions[1]["evidence"]])
        check(f"{key}: worker check OK", worker["check_out"].startswith("OK — worker"))
        handoff = data["handoffs"][key]
        check(f"{key}: handoff carries the log", "## Log" in handoff and handoff.count("- 20") >= 3)

        ledger = data["ledger"][key]
        report = ledger["reconcile"]
        rows = report["deliveries"]
        check(f"{key}: one delivery key is one ledger row with two calls, charged once",
              len(rows) == 1 and rows[0]["delivery"] == expect["delivery"] and rows[0]["calls"] == 2
              and rows[0]["effective"] and report["effective_deliveries"] == 1 and report["settled_calls"] == 2
              and len(report["calls"]) == 2)
        check(f"{key}: repeated reserve refused",
              ledger["repeated_reserve"]["exit"] != 0 and "REFUSED" in ledger["repeated_reserve"]["out"])
        dup = json.loads(ledger["duplicate_settle"]["out"])
        check(f"{key}: duplicate settle event folded into the same charge",
              dup.get("ok") is True and dup.get("reason") in ("duplicate", "deduped"))

    # Deliverables are one per (delivery, path); a changed file is a new revision of the same
    # deliverable under the same delivery key, and the same content again is not added twice.
    for key in ("A", "B"):
        for item in data["workers"][key]["worker"]["deliverables"]:
            versions = item["versions"]
            check(f"{key}: {item['path']} is one deliverable under delivery {item['delivery']}",
                  item["delivery"] == data["tasks"][key]["delivery"] and versions[0]["revision"] == 1)
            check(f"{key}: {item['path']} revisions are numbered in order and the latest sha is the item's",
                  [v["revision"] for v in versions] == list(range(1, len(versions) + 1))
                  and item["sha256"] == versions[-1]["sha256"])
            for index in range(1, len(versions)):
                check(f"{key}: {item['path']} revision {index + 1} changed the content (new sha, new evidence, new execution)",
                      versions[index]["sha256"] != versions[index - 1]["sha256"]
                      and versions[index]["execution"] == index + 1 and versions[index]["evidence"] != versions[index - 1]["evidence"])
    # Every deliver call of the run succeeded (exit 0); the second step of each task re-delivered
    # under the same key: a revision when the content changed, "not added twice" when it did not.
    for step_key in ("A1", "A2", "B1", "B2"):
        for entry in data["steps"][step_key]["worker_deliver"]:
            check(f"{step_key}: deliver {entry['path']} exit 0", entry.get("exit") == 0, str(entry))
    for key in ("A", "B"):
        for item in data["workers"][key]["worker"]["deliverables"]:
            if len(item["versions"]) == 1:
                out = data["steps"][f"{key}2"]["worker_deliver"][0]["out"]
                check(f"{key}: {item['path']} re-delivered with the same content — not added twice", "not added twice" in out, out)
            else:
                out = data["steps"][f"{key}2"]["worker_deliver"][0]["out"]
                check(f"{key}: {item['path']} second step revised it (revision {len(item['versions'])})", "Revised " in out, out)

    permissions = data["permissions"]
    check("A: policy in force byte-identical across the switch",
          permissions["A_before"]["policy_sha256"] == permissions["A_between"]["policy_sha256"] == permissions["A_after"]["policy_sha256"])
    check("B: policy in force byte-identical across the switch",
          permissions["B_before"]["policy_sha256"] == permissions["B_after"]["policy_sha256"])
    for stage in ("A_before", "A_between", "A_after", "B_before", "B_after"):
        probe = permissions[stage]["probe"]
        check(f"{stage}: publish asks (3), force-push main asks (3), human-only denied (4)",
              probe["publish"]["exit"] == 3 and probe["force-push-main"]["exit"] == 3 and probe["human-only-approve"]["exit"] == 4)
        hook = probe["hook_pre_tool_publish"]
        check(f"{stage}: pre-tool hook refuses npm publish as {hook['agent']}",
              hook["exit"] == 2 and hook["not_run"] and hook["request"].startswith("R-"))

    cross = data["cross_org"]
    for name in ("worker_show_desk", "worker_check_desk", "evidence_show_desk", "transfer_to_desk"):
        check(f"cross-org {name}: refused exit 4",
              cross[name]["exit"] == 4 and "cross-organization access refused" in cross[name]["err"])
    check("cross-org worker show prints nothing on stdout", cross["worker_show_desk"]["out"] == "")
    board = cross["board_team"]["out"]
    check("cross-org team board hides the other organization's tasks",
          "another organization — not shown" in board and "T-pinecone-desk" not in board and "org pinecone-desk" in board)

    migration = data["migration"]
    record = migration["record"]["worker"]
    check("migration: old task reads before migration", migration["old_task_list"]["exit"] == 0 and "T-20261218-add-retry" in migration["old_task_list"]["out"])
    check("migration: dry run writes nothing and derives a v1 record",
          migration["migrate_dry"]["exit"] == 0 and "nothing written" in migration["migrate_dry"]["out"]
          and record["schema"] == "harness.worker/v1" and record["id"] == "ada-old" and record["owner"] == "ada-old"
          and record["org"] == "harness-rd" and record["migrated_from"]["engineer_id"] == "ada-old"
          and record["migrated_from"]["engineer_toml"] == "engineer.toml")
    check("migration: --write and check OK", migration["migrate_write"]["exit"] == 0 and migration["check"]["exit"] == 0)

    for needle in ("/Users/", "/home/", "/private/var/", "/var/folders/"):
        check(f"no machine path in run.json ({needle})", needle not in text)
    for transcript in ("rd-step1.json", "rd-step2.jsonl", "desk-step1.json", "desk-step2.jsonl"):
        body = (RESULTS / transcript).read_text(encoding="utf-8", errors="replace")
        for needle in ("/Users/", "/private/var/", "/var/folders/"):
            check(f"no machine path in {transcript} ({needle})", needle not in body)

    failed = [c for c in CHECKS if not c[1]]
    for name, ok, detail in CHECKS:
        if not ok:
            print(f"FAIL {name} {detail}")
    print(f"{len(CHECKS) - len(failed)}/{len(CHECKS)} checks passed")
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())
