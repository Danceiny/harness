#!/usr/bin/env python3
"""Tests for REC-06 (#424): acceptance conditions by delivery type.

Run: python3 -B experiments/rec-06/tests/test_rec06.py
Prints `ok - <name>` lines and a final `rec06 tests: N/N passed` summary.
Standard library only; the judge reads no clock, starts nothing and writes nothing.
"""
import ast
import copy
import datetime
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
REPO = ROOT.parent.parent
sys.path.insert(0, str(ROOT))

import decide  # noqa: E402
import observe  # noqa: E402
import recompute  # noqa: E402
import replay  # noqa: E402

PYTHON = sys.executable or "python3"
# Ends what hangs, and says nothing else: how long a command takes is the machine's business.
HANG_SECONDS = 600
DECIDE = str(ROOT / "decide.py")
RECOMPUTE = str(ROOT / "recompute.py")
OBSERVE = str(ROOT / "observe.py")
REPLAY = str(ROOT / "replay.py")
SAMPLES = ROOT / "samples"
SCHEMA = json.loads((ROOT / "schema.json").read_text(encoding="utf-8"))
COUNTEREXAMPLES = json.loads((ROOT / "counterexamples.json").read_text(encoding="utf-8"))
POLICY = decide.load_policy()
RESULTS = json.loads((ROOT / "results" / "replay.json").read_text(encoding="utf-8"))

BASE = "SYNTH-base-a1"
HEAD = "SYNTH-head-b2"
ORDERS = "SYNTH-src/orders.rs"
REFUNDS = "SYNTH-src/refunds.rs"
TALLY_COMMAND = ["python3", "-B", "experiments/rec-06/recompute/tally.py",
                 "experiments/rec-06/inputs/deliveries.json"]
TALLY = "sha256:0aa85a613bbc900b"
D = "sha256:" + "ab" * 8
E = "sha256:" + "cd" * 8
GATE_OUT = "sha256:" + "ef" * 8
EMPTY = "sha256:e3b0c44298fc1c14"
AT = "2026-12-20T03:10:00Z"
LATER = "2026-12-20T03:14:00Z"
REVIEWED = {"repo": "SYNTH-org/SYNTH-repo", "revision": "SYNTH-rev-a1"}


# --- builders -----------------------------------------------------------------------------------

def report(path="reports/SYNTH/tally.json", digest=TALLY, command=None, exit_code=0,
           output_digest=None, **extra):
    if command is None:
        command = TALLY_COMMAND
    row = {"kind": "report", "path": path, "digest": digest,
           "recompute": {"command": list(command) if isinstance(command, tuple) else command,
                         "exit_code": exit_code,
                         "output_digest": digest if output_digest is None else output_digest}}
    row.update(extra)
    return row


def written(path="reports/SYNTH/findings.md", cites=("reports/SYNTH/tally.json",), digest=D):
    return {"kind": "report", "path": path, "digest": digest,
            "cites": list(cites) if isinstance(cites, tuple) else cites}


def gate(command=("make", "verify"), head=HEAD, exit_code=0, output_digest=GATE_OUT):
    return {"command": command if isinstance(command, str) else list(command), "head": head,
            "exit_code": exit_code, "output_digest": output_digest}


def change(paths=(ORDERS,), with_gate=True, base=BASE, head=HEAD, **extra):
    row = {"kind": "change", "base": base, "head": head, "paths": list(paths), "diff_digest": D}
    if with_gate:
        row["gate"] = gate()
    row.update(extra)
    return row


def verification(command=("SYNTH-healthcheck", "--env", "prod"), environment="prod",
                 revision="SYNTH-rel-1", at=LATER, exit_code=0, output_digest=GATE_OUT):
    return {"command": list(command), "environment": environment, "revision": revision, "at": at,
            "exit_code": exit_code, "output_digest": output_digest}


def recovery(environment="prod", action="rollback", source="SYNTH-rel-2", target="SYNTH-rel-1",
             at=AT, with_verification=True, **extra):
    row = {"kind": "recovery", "environment": environment, "action": action,
           "from_revision": source, "to_revision": target, "at": at}
    if with_verification:
        row["verification"] = verification(environment=environment, revision=target)
    row.update(extra)
    return row


def fact_recovery(environment="prod", action="rollback", source="SYNTH-rel-2",
                  target="SYNTH-rel-1", at=AT):
    return {"environment": environment, "action": action, "from_revision": source,
            "to_revision": target, "at": at}


def facts(changed=(), base=BASE, head=None, recoveries=None):
    row = {"schema": decide.SCHEMA_FACTS, "base": base,
           "head": HEAD if (head is None and changed) else (head or base),
           "changed_paths": list(changed)}
    if recoveries is not None:
        row["recoveries"] = recoveries
    return row


def case(kind, artifacts, host_facts=None, **extra):
    delivery = {"schema": decide.SCHEMA_DELIVERY, "task": "SYNTH-T-01",
                "artifacts": list(artifacts)}
    if kind is not None:
        delivery["type"] = kind
    delivery.update(extra)
    return {"schema": decide.SCHEMA_CASE, "delivery": delivery,
            "facts": facts() if host_facts is None else host_facts}


def decision_of(case_):
    return decide.decide(case_)


def verdict(case_):
    return decision_of(case_)["verdict"]


def reasons(case_):
    return sorted({finding["reason"] for finding in decision_of(case_)["findings"]})


def required(case_):
    return {item["id"]: item["met"] for item in decision_of(case_)["requirements"]}


def refusal(case_):
    try:
        decide.decide(case_)
    except decide.Refusal as answer:
        return answer.document()
    raise AssertionError("the case was judged, not refused")


def run_cli(script, args, stdin=None, env=None, cwd=None):
    environment = dict(os.environ)
    environment.update(env or {})
    return subprocess.run([PYTHON, "-B", script] + list(args), input=stdin, text=True,
                          capture_output=True, env=environment, cwd=cwd)


def tree(directory):
    """Every file under a directory: its path, its bytes and when it was last changed."""
    found = {}
    for path in sorted(Path(directory).rglob("*")):
        if path.is_file():
            found[str(path.relative_to(directory))] = (path.read_bytes(), path.stat().st_mtime_ns)
    return found


def samples():
    for path in sorted(SAMPLES.glob("*.json")):
        yield json.loads(path.read_text(encoding="utf-8"))


def sample(name):
    return json.loads((SAMPLES / (name + ".json")).read_text(encoding="utf-8"))


# --- the four types -----------------------------------------------------------------------------

class TypeTests(unittest.TestCase):
    def test_the_four_types_are_the_only_ones(self):
        self.assertEqual(decide.TYPES, ("research", "review", "code_change", "production_recovery"))
        self.assertEqual(SCHEMA["$defs"]["delivery"]["properties"]["type"]["enum"],
                         list(decide.TYPES))
        self.assertEqual(decide.READ_ONLY_TYPES, ("research", "review"))

    def test_a_research_delivery_is_accepted_on_a_recomputed_report(self):
        decision = decision_of(case("research", [report(), written()]))
        self.assertEqual(decision["verdict"], "accept")
        self.assertEqual(decision["declared_type"], "research")
        self.assertEqual(decision["effective_type"], "research")
        self.assertEqual(decision["classes"], ["report"])
        self.assertEqual(decision["findings"], [])
        self.assertEqual([(item["id"], item["met"]) for item in decision["requirements"]],
                         [("recomputable-report", True)])
        self.assertEqual(decision["recomputed"], {"declared": 1, "observed": 0, "reproduced": 0})

    def test_a_research_delivery_may_be_one_recomputed_report_alone(self):
        self.assertEqual(verdict(case("research", [report()])), "accept")

    def test_a_written_report_is_accepted_when_it_cites_a_recomputed_one(self):
        self.assertEqual(verdict(case("research", [written(), report()])), "accept")

    def test_a_review_pins_the_revision_it_reviewed(self):
        for reviewed in (None, {}, {"repo": "SYNTH-org/SYNTH-repo"}, {"revision": "SYNTH-rev-a1"},
                         {"repo": "SYNTH-org/SYNTH-repo", "revision": ".."},
                         {"repo": "SYNTH-org/SYNTH-repo", "revision": ""},
                         {"repo": 1, "revision": 2}, "SYNTH-rev-a1"):
            subject = case("review", [report()])
            if reviewed is not None:
                subject["delivery"]["reviewed"] = reviewed
            self.assertEqual(reasons(subject), ["reviewed-missing"], reviewed)

    def test_a_review_is_told_from_a_research_by_the_pinned_revision(self):
        research = decision_of(case("research", [report()]))
        review = decision_of(case("review", [report()], reviewed=REVIEWED))
        self.assertEqual(research["effective_type"], "research")
        self.assertEqual(review["effective_type"], "review")
        self.assertEqual(review["verdict"], "accept")

    def test_a_code_change_is_accepted_on_a_passing_full_gate(self):
        decision = decision_of(case("code_change", [change()], facts([ORDERS])))
        self.assertEqual(decision["verdict"], "accept")
        self.assertEqual(decision["effective_type"], "code_change")
        self.assertEqual(decision["classes"], ["code"])
        self.assertEqual([(item["id"], item["met"]) for item in decision["requirements"]],
                         [("engineering-gate", True)])

    def test_a_production_recovery_is_accepted_on_a_verification_after_the_recovery(self):
        decision = decision_of(case("production_recovery", [recovery()]))
        self.assertEqual(decision["verdict"], "accept")
        self.assertEqual(decision["effective_type"], "production_recovery")
        self.assertEqual(decision["classes"], ["recovery"])
        self.assertEqual([(item["id"], item["met"]) for item in decision["requirements"]],
                         [("recovery-evidence", True)])

    def test_a_hotfix_recovery_is_accepted_on_the_gate_and_the_recovery_evidence(self):
        subject = case("production_recovery", [change(), recovery()], facts([ORDERS]))
        self.assertEqual(verdict(subject), "accept")
        self.assertEqual(required(subject), {"engineering-gate": True, "recovery-evidence": True})
        self.assertEqual(decision_of(subject)["classes"], ["code", "recovery"])

    def test_a_report_is_optional_for_a_code_change_and_for_a_recovery(self):
        self.assertEqual(required(case("code_change", [change()], facts([ORDERS]))),
                         {"engineering-gate": True})
        self.assertEqual(required(case("production_recovery", [recovery()])),
                         {"recovery-evidence": True})

    def test_a_report_inside_a_code_change_is_still_held_to_the_rule(self):
        subject = case("code_change", [change(), written(cites=[])], facts([ORDERS]))
        self.assertEqual(reasons(subject), ["report-cites-nothing"])
        self.assertEqual(required(subject), {"engineering-gate": True})

    def test_a_report_inside_a_recovery_is_not_asked_to_be_recomputable(self):
        subject = case("production_recovery", [recovery(), report(), written()])
        self.assertEqual(verdict(subject), "accept")
        self.assertEqual(decision_of(subject)["classes"], ["recovery", "report"])
        self.assertEqual(required(subject), {"recovery-evidence": True})
        # A report that is there is still held to the rule.
        self.assertEqual(reasons(case("production_recovery", [recovery(), written(cites=[])])),
                         ["report-cites-nothing"])


# --- the declared type against the content ------------------------------------------------------

class BypassTests(unittest.TestCase):
    def test_a_research_delivery_with_a_code_change_goes_through_the_gate(self):
        subject = case("research", [report(), change(with_gate=False)], facts([ORDERS]))
        self.assertEqual(reasons(subject), ["gate-missing", "type-mismatch"])
        decision = decision_of(subject)
        self.assertEqual(decision["effective_type"], "code_change")
        self.assertEqual(decision["classes"], ["code", "report"])
        self.assertEqual(required(subject), {"engineering-gate": False})
        self.assertIn("code_change", [f["detail"] for f in decision["findings"]
                                      if f["reason"] == "type-mismatch"][0])

    def test_a_research_delivery_with_a_gated_code_change_is_still_not_research(self):
        subject = case("research", [report(), change()], facts([ORDERS]))
        self.assertEqual(reasons(subject), ["type-mismatch"])
        self.assertEqual(required(subject), {"engineering-gate": True})

    def test_a_code_change_the_delivery_does_not_declare_is_found_in_the_facts(self):
        subject = case("research", [report(), written()], facts([ORDERS, REFUNDS]))
        self.assertEqual(reasons(subject), ["gate-missing", "type-mismatch", "undeclared-change"])
        decision = decision_of(subject)
        self.assertEqual(decision["effective_type"], "code_change")
        self.assertIn(ORDERS, [f["detail"] for f in decision["findings"]
                               if f["reason"] == "undeclared-change"][0])
        self.assertEqual(required(subject), {"engineering-gate": False})

    def test_a_code_change_named_only_by_the_facts_needs_the_gate_and_may_have_it(self):
        # The same undeclared change, with a gate run the delivery does carry: the gate is asked
        # for, and met, whatever the delivery calls itself.
        gated = change()
        subject = case("research", [report(), gated], facts([ORDERS]))
        self.assertEqual(reasons(subject), ["type-mismatch"])
        self.assertEqual(required(subject), {"engineering-gate": True})

    def test_a_delivery_that_declares_a_code_change_and_delivers_a_report_is_refused(self):
        subject = case("code_change", [report(), written()])
        self.assertEqual(reasons(subject), ["type-mismatch"])
        decision = decision_of(subject)
        self.assertIsNone(decision["effective_type"])
        self.assertEqual(decision["classes"], ["report"])
        self.assertEqual(decision["requirements"], [])

    def test_a_review_that_changes_code_is_a_code_change(self):
        subject = case("review", [report(), change()], facts([ORDERS]), reviewed=REVIEWED)
        self.assertEqual(reasons(subject), ["type-mismatch"])
        self.assertEqual(decision_of(subject)["effective_type"], "code_change")

    def test_a_code_change_that_also_rolls_back_is_a_production_recovery(self):
        subject = case("code_change", [change(), recovery()], facts([ORDERS]))
        self.assertEqual(reasons(subject), ["type-mismatch"])
        self.assertEqual(decision_of(subject)["effective_type"], "production_recovery")
        self.assertEqual(required(subject), {"engineering-gate": True, "recovery-evidence": True})

    def test_a_production_recovery_declared_as_a_code_change_or_a_research_is_refused(self):
        for kind in ("code_change", "research", "review"):
            subject = case(kind, [report(), recovery()])
            self.assertEqual(reasons(subject), ["type-mismatch"], kind)
            self.assertEqual(decision_of(subject)["effective_type"], "production_recovery")

    def test_a_declared_production_recovery_without_a_recovery_is_refused(self):
        for artifacts, host_facts, effective in (
                ([change()], facts([ORDERS]), "code_change"),
                ([report()], facts(), None)):
            subject = case("production_recovery", artifacts, host_facts)
            self.assertEqual(reasons(subject), ["type-mismatch"])
            self.assertEqual(decision_of(subject)["effective_type"], effective)

    def test_a_rollback_the_delivery_does_not_declare_is_found_in_the_facts(self):
        subject = case("research", [report(), written()], facts(recoveries=[fact_recovery()]))
        self.assertEqual(reasons(subject), ["type-mismatch", "undeclared-recovery"])
        decision = decision_of(subject)
        self.assertEqual(decision["effective_type"], "production_recovery")
        self.assertEqual(decision["classes"], ["recovery", "report"])
        self.assertEqual(required(subject), {"recovery-evidence": False})

    def test_a_recovery_the_host_did_not_record_is_refused(self):
        subject = case("production_recovery", [recovery()], facts(recoveries=[]))
        self.assertEqual(reasons(subject), ["recovery-not-observed"])
        # the host recorded something else: that one is undeclared as well
        subject = case("production_recovery", [recovery()],
                       facts(recoveries=[fact_recovery(action="restore")]))
        self.assertEqual(reasons(subject), ["recovery-not-observed", "undeclared-recovery"])

    def test_a_recovery_the_host_recorded_matches_the_one_declared(self):
        subject = case("production_recovery", [recovery()], facts(recoveries=[fact_recovery()]))
        self.assertEqual(verdict(subject), "accept")

    def test_a_missing_type_is_refused_and_the_four_are_named(self):
        for kind in (None, "absent"):
            subject = case(kind, [report()])
            if kind == "absent":
                del subject["delivery"]["type"]
            decision = decision_of(subject)
            self.assertEqual(decision["verdict"], "refuse")
            self.assertIsNone(decision["declared_type"])
            self.assertEqual([f["reason"] for f in decision["findings"]], ["type-missing"])
            for name in decide.TYPES:
                self.assertIn(name, decision["findings"][0]["detail"])

    def test_an_unknown_type_is_refused_and_named(self):
        for kind in ("documentation", "Research", "code-change", "", 42, ["research"], {"a": 1}):
            decision = decision_of(case(kind, [report()]))
            self.assertEqual([f["reason"] for f in decision["findings"]], ["type-unknown"], kind)
            self.assertIsNone(decision["declared_type"])
            for name in decide.TYPES:
                self.assertIn(name, decision["findings"][0]["detail"])
        self.assertIn('"documentation"', decision_of(case("documentation", [report()]))
                      ["findings"][0]["detail"])
        self.assertIn("a number", decision_of(case(42, [report()]))["findings"][0]["detail"])

    def test_the_effective_type_never_comes_from_the_declaration(self):
        contents = {
            "report": ([report()], facts(), "read-only"),
            "code": ([report(), change()], facts([ORDERS]), "code_change"),
            "recovery": ([report(), recovery()], facts(), "production_recovery"),
            "both": ([report(), change(), recovery()], facts([ORDERS]), "production_recovery"),
        }
        for name, (artifacts, host_facts, expected) in contents.items():
            for declared in decide.TYPES:
                decision = decision_of(case(declared, artifacts, host_facts))
                if expected == "read-only":
                    expected_type = declared if declared in decide.READ_ONLY_TYPES else None
                else:
                    expected_type = expected
                self.assertEqual(decision["effective_type"], expected_type, (name, declared))
                if expected != "read-only":
                    # The conditions a content asks for do not depend on what it is called.
                    wanted = {"code": ["engineering-gate"], "recovery": ["recovery-evidence"],
                              "both": ["engineering-gate", "recovery-evidence"]}[name]
                    self.assertEqual([item["id"] for item in decision["requirements"]], wanted)

    def test_more_artifacts_can_only_add_conditions(self):
        sneaky = "SYNTH-src/sneaky.rs"
        for subject in samples():
            if subject["expect"].get("verdict") != "accept":
                continue
            extras = (
                ("a code change without a gate", change(paths=[sneaky], with_gate=False)),
                ("a recovery without a verification",
                 recovery(environment="staging", source="SYNTH-rel-9", target="SYNTH-rel-8",
                          with_verification=False)),
                (None, None),
                (None, None),
            )
            for index, (what, artifact) in enumerate(extras):
                grown = copy.deepcopy(subject)
                host_facts = grown["facts"]
                if artifact is not None:
                    grown["delivery"]["artifacts"].append(copy.deepcopy(artifact))
                if index < 3:
                    # a path the delivery does not account for
                    host_facts["changed_paths"] = sorted(set(host_facts["changed_paths"]) | {sneaky})
                    host_facts["head"] = HEAD
                    what = what or "a changed path nobody declares"
                else:
                    # a rollback the delivery does not account for
                    host_facts["recoveries"] = (host_facts.get("recoveries") or []) + [
                        fact_recovery(environment="staging", source="SYNTH-rel-9",
                                      target="SYNTH-rel-8")]
                    what = "a recorded rollback nobody declares"
                decision = decision_of(grown)
                self.assertEqual(decision["verdict"], "refuse", (subject["name"], what))
                after = {item["id"]: item["met"] for item in decision["requirements"]}
                # The condition that belongs to what was added is asked for, and is not met.
                if index < 3:
                    self.assertEqual(after.get("engineering-gate"), False, (subject["name"], what))
                else:
                    self.assertEqual(after.get("recovery-evidence"), False, (subject["name"], what))
                # A delivery that declared a read-only type says so no longer.
                if subject["delivery"]["type"] in decide.READ_ONLY_TYPES:
                    self.assertIn("type-mismatch", {f["reason"] for f in decision["findings"]},
                                  (subject["name"], what))

    def test_an_accepted_delivery_has_no_finding_and_a_refused_one_has_one(self):
        for subject in samples():
            if "verdict" not in subject["expect"]:
                continue
            decision = decision_of(subject)
            self.assertEqual(decision["verdict"] == "accept", not decision["findings"],
                             subject["name"])
            for item in decision["requirements"]:
                self.assertEqual(item["met"], not item["unmet"], subject["name"])
                self.assertEqual(item["met"], not any(
                    finding["requirement"] == item["id"] for finding in decision["findings"]))


# --- the engineering gate -----------------------------------------------------------------------

class GateTests(unittest.TestCase):
    def test_the_policy_names_the_full_gate(self):
        self.assertEqual(POLICY["gate"]["command"], ["make", "verify"])
        rules = POLICY["recompute"]
        programs = set(rules["programs"])
        # every program that only copies a file is one a recompute may start, and none of the
        # programs a recompute may start proves nothing
        self.assertTrue(set(rules["pass_through_programs"]) <= programs)
        self.assertFalse(programs & set(rules["no_op_programs"]))
        self.assertFalse(programs & set(POLICY["recovery"]["no_op_programs"]))
        self.assertTrue(set(POLICY["recovery"]["no_op_programs"]) <= set(rules["no_op_programs"]))

    def test_no_gate_evidence_means_no_acceptance(self):
        subject = case("code_change", [change(with_gate=False)], facts([ORDERS]))
        self.assertEqual(reasons(subject), ["gate-missing"])
        self.assertEqual(required(subject), {"engineering-gate": False})
        subject = case("code_change", [change(gate=None)], facts([ORDERS]))
        self.assertEqual(reasons(subject), ["gate-incomplete"])

    def test_a_part_of_the_gate_is_not_the_gate(self):
        for command in (["make", "docs-check"], ["cargo", "test", "--test", "x"],
                        ["make", "verify", "--part"], ["make", "test"], ["make", "verify "],
                        "make docs-check", [], "make verify --part"):
            subject = case("code_change", [change(gate=gate(command=command))], facts([ORDERS]))
            self.assertEqual(reasons(subject), ["gate-not-full"], command)
            self.assertIn("make verify", decision_of(subject)["findings"][0]["detail"])

    def test_a_failing_gate_is_not_a_gate(self):
        subject = case("code_change", [change(gate=gate(exit_code=1))], facts([ORDERS]))
        self.assertEqual(reasons(subject), ["gate-failed"])

    def test_a_gate_on_another_revision_is_stale(self):
        subject = case("code_change", [change(gate=gate(head="SYNTH-head-b1"))], facts([ORDERS]))
        self.assertEqual(reasons(subject), ["gate-stale"])

    def test_a_gate_that_printed_nothing_proves_nothing(self):
        subject = case("code_change", [change(gate=gate(output_digest=EMPTY))], facts([ORDERS]))
        self.assertEqual(reasons(subject), ["gate-empty-output"])
        for full in ("sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
                     "sha256:e3b0c44298fc1c14"):
            subject = case("code_change", [change(gate=gate(output_digest=full))], facts([ORDERS]))
            self.assertEqual(reasons(subject), ["gate-empty-output"], full)

    def test_an_incomplete_gate_record_is_named(self):
        for broken in ({"head": HEAD, "exit_code": 0, "output_digest": GATE_OUT},
                       {"command": ["make", "verify"], "exit_code": 0, "output_digest": GATE_OUT},
                       {"command": ["make", "verify"], "head": HEAD, "output_digest": GATE_OUT},
                       {"command": ["make", "verify"], "head": HEAD, "exit_code": 0},
                       {"command": ["make", "verify"], "head": HEAD, "exit_code": "0",
                        "output_digest": GATE_OUT},
                       {"command": ["make", "verify"], "head": HEAD, "exit_code": True,
                        "output_digest": GATE_OUT},
                       {"command": ["make", "verify"], "head": HEAD, "exit_code": 0,
                        "output_digest": "sha256:xyz"},
                       {"command": ["make", "verify"], "head": HEAD, "exit_code": 0,
                        "output_digest": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca4959"
                                         "91b7852b855"},
                       "make verify"):
            subject = case("code_change", [change(gate=broken)], facts([ORDERS]))
            self.assertEqual(reasons(subject), ["gate-incomplete"], broken)
            self.assertEqual(required(subject), {"engineering-gate": False})

    def test_the_gate_command_may_be_written_as_one_string(self):
        subject = case("code_change", [change(gate=gate(command="make verify"))], facts([ORDERS]))
        self.assertEqual(verdict(subject), "accept")

    def test_a_change_the_host_did_not_see_is_refused(self):
        subject = case("code_change", [change(paths=[ORDERS, REFUNDS])], facts([ORDERS]))
        self.assertEqual(reasons(subject), ["change-not-observed"])
        self.assertIn(REFUNDS, decision_of(subject)["findings"][0]["detail"])

    def test_a_change_bound_to_other_revisions_is_refused(self):
        subject = case("code_change", [change(with_gate=False, head="SYNTH-head-b9")],
                       facts([ORDERS]))
        self.assertEqual(reasons(subject), ["change-not-bound", "gate-missing"])
        subject = case("code_change", [change(head="SYNTH-head-b9", gate=gate(head="SYNTH-head-b9"))],
                       facts([ORDERS]))
        self.assertEqual(reasons(subject), ["change-not-bound", "gate-stale"])

    def test_a_change_must_name_its_paths_and_its_diff(self):
        for broken in ({"kind": "change", "base": BASE, "head": HEAD, "diff_digest": D},
                       {"kind": "change", "base": BASE, "head": HEAD, "paths": [], "diff_digest": D},
                       {"kind": "change", "base": BASE, "head": HEAD, "paths": ["/abs"],
                        "diff_digest": D},
                       {"kind": "change", "base": BASE, "head": HEAD, "paths": ["a/../b"],
                        "diff_digest": D},
                       {"kind": "change", "base": BASE, "head": HEAD, "paths": [ORDERS],
                        "diff_digest": "sha256:AB"},
                       {"kind": "change", "base": "..", "head": HEAD, "paths": [ORDERS],
                        "diff_digest": D},
                       {"kind": "change", "head": HEAD, "paths": [ORDERS], "diff_digest": D}):
            subject = case("code_change", [broken], facts([ORDERS]))
            self.assertIn("bad-artifact", reasons(subject), broken)
            self.assertEqual(verdict(subject), "refuse")
            self.assertEqual(decision_of(subject)["effective_type"], "code_change")


# --- a recomputable report ----------------------------------------------------------------------

class RecomputeTests(unittest.TestCase):
    def test_the_expected_output_must_be_the_artifact(self):
        subject = case("research", [report(output_digest=E)])
        self.assertEqual(reasons(subject), ["recompute-digest-mismatch"])

    def test_a_recompute_that_exits_nonzero_is_refused(self):
        self.assertEqual(reasons(case("research", [report(exit_code=1)])), ["recompute-failed"])

    def test_a_recompute_that_prints_nothing_is_refused(self):
        subject = case("research", [report(digest=EMPTY, command=["python3", "-B", "x.py"])])
        self.assertEqual(reasons(subject), ["recompute-empty-output"])
        self.assertEqual(required(subject), {"recomputable-report": False})

    def test_a_command_that_proves_nothing_is_refused(self):
        for command in (["true"], [":"], ["false"], ["echo", "ok"], ["printf", "x"], ["sleep", "0"],
                        ["yes"], ["exit", "0"], ["test", "-f", "x"]):
            subject = case("research", [report(command=command, digest=D)])
            self.assertEqual(reasons(subject), ["recompute-no-op"], command)
            self.assertIn(command[0], decision_of(subject)["findings"][0]["detail"])

    def test_a_shell_string_is_not_a_command(self):
        for command in ("python3 -B x.py", "python3 -B x.py > out.json", ["python3", ""],
                        ["python3", 3], {"program": "python3"}, []):
            subject = case("research", [report(command=command)])
            self.assertIn(reasons(subject), (["recompute-not-argv"], ["recompute-incomplete"]),
                          command)
            self.assertNotIn("recompute-no-op", reasons(subject))

    def test_an_unknown_program_is_refused(self):
        for command in (["SYNTH-tool", "x"], ["awk", "{print}"], ["sed", "-n", "1p"], ["sh", "x.sh"],
                        ["bash", "-c", "true"], ["curl", "https://example.invalid"],
                        ["make", "verify"], ["env", "python3", "-B", "x.py"], ["python", "-B", "x.py"]):
            subject = case("research", [report(command=command)])
            self.assertEqual(reasons(subject), ["recompute-program-not-allowed"], command)

    def test_a_program_given_as_a_path_is_refused(self):
        for command in (["/usr/bin/python3", "-B", "x.py"], ["./tally.py"], ["bin/python3", "-B", "x.py"]):
            subject = case("research", [report(command=command)])
            self.assertEqual(reasons(subject), ["recompute-program-not-allowed"], command)

    def test_inline_code_is_refused(self):
        for command in (["python3", "-B", "-c", "print(1)"], ["python3", "-B", "-m", "json.tool"],
                        ["python3", "-Bc", "print(1)"], ["python3", "-B", "-c=print(1)"]):
            subject = case("research", [report(command=command)])
            self.assertEqual(reasons(subject), ["recompute-flag-not-allowed"], command)

    def test_python_must_be_told_not_to_write_bytecode(self):
        for command in (["python3", "x.py"], ["python3", "-c", "print(1)"], ["python3"]):
            subject = case("research", [report(command=command)])
            self.assertIn("recompute-flag-not-allowed", reasons(subject), command)

    def test_a_scripts_own_arguments_are_not_the_interpreters_options(self):
        for command in (["python3", "-B", "x.py", "-c", "1"], ["python3", "-B", "x.py", "-m"],
                        ["python3", "-B", "x.py", "--", "-c"]):
            self.assertEqual(verdict(case("research", [report(command=command)])), "accept", command)

    def test_git_is_limited_to_read_only_subcommands(self):
        for command in (["git", "diff", "--stat"], ["git", "--no-optional-locks", "status"],
                        ["git", "log", "--oneline"], ["git", "show", "HEAD"], ["git", "rev-parse", "HEAD"]):
            self.assertEqual(verdict(case("research", [report(command=command)])), "accept", command)
        for command in (["git", "apply", "x.patch"], ["git", "commit", "-m", "x"], ["git", "push"],
                        ["git", "checkout", "main"], ["git", "reset", "--hard"], ["git"],
                        ["git", "-C", "."], ["git", "--no-optional-locks"]):
            subject = case("research", [report(command=command)])
            self.assertEqual(reasons(subject), ["recompute-program-not-allowed"], command)
        for command in (["git", "log", "--output=x"], ["git", "diff", "-o", "x"]):
            subject = case("research", [report(command=command)])
            self.assertEqual(reasons(subject), ["recompute-flag-not-allowed"], command)

    def test_a_program_that_can_write_a_file_is_told_not_to(self):
        for command in (["sort", "-o", "out", "in"], ["sort", "--output=out", "in"],
                        ["sort", "-oout", "in"]):
            subject = case("research", [report(command=command)])
            self.assertEqual(reasons(subject), ["recompute-flag-not-allowed"], command)
        self.assertEqual(verdict(case("research", [report(command=["sort", "in"])])), "accept")

    def test_reading_the_artifact_back_is_not_a_recompute(self):
        for program in ("cat", "wc", "sha256sum", "cksum", "head", "tail"):
            subject = case("research", [report(command=[program, "reports/SYNTH/tally.json"])])
            self.assertEqual(reasons(subject), ["recompute-is-a-copy"], program)
        # another file, or a program that is not a pass-through, is not a copy
        self.assertEqual(verdict(case("research", [report(command=["cat", "inputs/in.json"])])), "accept")
        self.assertEqual(verdict(case("research", [
            report(command=["python3", "-B", "x.py", "reports/SYNTH/tally.json"])])), "accept")

    def test_an_incomplete_recompute_is_named(self):
        for broken in ("not an object", {}, {"command": TALLY_COMMAND, "exit_code": 0},
                       {"command": TALLY_COMMAND, "output_digest": TALLY},
                       {"command": TALLY_COMMAND, "exit_code": "0", "output_digest": TALLY},
                       {"command": TALLY_COMMAND, "exit_code": True, "output_digest": TALLY},
                       {"command": TALLY_COMMAND, "exit_code": 0, "output_digest": "sha256:AB"},
                       {"command": TALLY_COMMAND, "exit_code": 0, "output_digest": 12}):
            subject = case("research", [report(recompute=broken)])
            self.assertIn("recompute-incomplete", reasons(subject), broken)
            self.assertEqual(verdict(subject), "refuse")

    def test_a_written_report_must_cite_a_recomputed_report_of_the_same_delivery(self):
        for cites in ([], ["reports/SYNTH/other.json"], ["reports/SYNTH/findings.md"]):
            subject = case("research", [report(), written(cites=cites)])
            self.assertEqual(reasons(subject), ["report-cites-nothing"], cites)
        # One recomputed report is enough: what else it cites is not this judge's business.
        subject = case("research", [report(), written(cites=["reports/SYNTH/tally.json",
                                                           "reports/SYNTH/other.json"])])
        self.assertEqual(verdict(subject), "accept")
        for cites in ("reports/SYNTH/tally.json", [1], None, {}):
            subject = case("research", [report(), written(cites=cites)])
            self.assertEqual(reasons(subject), ["bad-artifact"], cites)

    def test_a_delivery_without_any_recomputed_report_is_refused(self):
        for artifacts in ([], [written(cites=[])], [written(cites=["reports/SYNTH/tally.json"])]):
            subject = case("research", artifacts)
            self.assertIn("no-recomputable-report", reasons(subject))
            self.assertEqual(required(subject), {"recomputable-report": False})

    def test_a_report_needs_exactly_one_of_recompute_and_cites(self):
        both = report()
        both["cites"] = ["reports/SYNTH/tally.json"]
        neither = {"kind": "report", "path": "reports/SYNTH/x.md", "digest": D}
        for broken in (both, neither):
            subject = case("research", [broken, report(path="reports/SYNTH/tally.json")])
            self.assertIn("bad-artifact", reasons(subject))

    def test_a_report_needs_a_path_and_a_digest(self):
        for broken in ({"kind": "report", "digest": D, "recompute": {}},
                       {"kind": "report", "path": "/abs/report.md", "digest": D, "recompute": {}},
                       {"kind": "report", "path": "a/../b.md", "digest": D, "recompute": {}},
                       {"kind": "report", "path": "a//b.md", "digest": D, "recompute": {}},
                       {"kind": "report", "path": "report.md", "recompute": {}},
                       {"kind": "report", "path": "report.md", "digest": "sha256:zz", "recompute": {}},
                       {"kind": "report", "path": "x" * 201, "digest": D, "recompute": {}},
                       {"kind": "report", "path": "a\nb.md", "digest": D, "recompute": {}},
                       "a report", 7, None):
            subject = case("research", [broken])
            self.assertIn("bad-artifact", reasons(subject), broken)
            self.assertEqual(verdict(subject), "refuse")

    def test_two_artifacts_may_not_share_a_path(self):
        subject = case("research", [report(), written(path="reports/SYNTH/tally.json")])
        self.assertEqual(reasons(subject), ["bad-artifact"])
        subject = case("research", [report(), report(path="reports/SYNTH/tally.json")])
        self.assertEqual(reasons(subject), ["bad-artifact"])

    def test_an_unknown_kind_of_artifact_is_refused_and_named(self):
        for kind in ("patch", "deploy", "note", None, 3):
            subject = case("research", [{"kind": kind, "path": "x.md", "digest": D}])
            self.assertIn("bad-artifact", reasons(subject), kind)
        self.assertIn("report, change, recovery", decision_of(
            case("research", [{"kind": "patch"}]))["findings"][0]["detail"])

    def test_a_recompute_failing_the_screen_is_still_a_read_only_delivery(self):
        # The screen refuses the command; it does not turn the delivery into a code change.
        decision = decision_of(case("research", [report(command=["git", "apply", "p.patch"])]))
        self.assertEqual(decision["effective_type"], "research")
        self.assertEqual(decision["classes"], ["report"])


# --- a production recovery ----------------------------------------------------------------------

class RecoveryTests(unittest.TestCase):
    def test_a_recovery_without_a_verification_is_refused(self):
        subject = case("production_recovery", [recovery(with_verification=False)])
        self.assertEqual(reasons(subject), ["verification-missing"])
        self.assertEqual(required(subject), {"recovery-evidence": False})

    def test_a_verification_must_run_after_the_recovery(self):
        for at in (AT, "2026-12-20T03:09:59Z", "2026-12-19T03:14:00Z"):
            subject = case("production_recovery", [recovery(verification=verification(at=at))])
            self.assertEqual(reasons(subject), ["verification-too-early"], at)
        subject = case("production_recovery",
                       [recovery(verification=verification(at="2026-12-20T03:10:00.000Z"))])
        self.assertEqual(reasons(subject), ["verification-too-early"])
        subject = case("production_recovery",
                       [recovery(verification=verification(at="2026-12-20T03:10:01Z"))])
        self.assertEqual(verdict(subject), "accept")

    def test_a_verification_on_another_environment_is_refused(self):
        subject = case("production_recovery",
                       [recovery(verification=verification(environment="staging"))])
        self.assertEqual(reasons(subject), ["verification-not-bound"])

    def test_a_verification_on_another_revision_is_refused(self):
        subject = case("production_recovery",
                       [recovery(verification=verification(revision="SYNTH-rel-2"))])
        self.assertEqual(reasons(subject), ["verification-not-bound"])

    def test_a_failing_verification_is_refused(self):
        subject = case("production_recovery", [recovery(verification=verification(exit_code=1))])
        self.assertEqual(reasons(subject), ["verification-failed"])

    def test_a_verification_that_prints_nothing_is_refused(self):
        subject = case("production_recovery",
                       [recovery(verification=verification(output_digest=EMPTY))])
        self.assertEqual(reasons(subject), ["verification-empty-output"])

    def test_a_verification_that_proves_nothing_is_refused(self):
        for command in (["true"], [":"], ["echo", "ok"], ["sleep", "1"]):
            subject = case("production_recovery",
                           [recovery(verification=verification(command=command))])
            self.assertEqual(reasons(subject), ["verification-no-op"], command)

    def test_a_verification_command_is_a_record_and_is_not_held_to_the_recompute_list(self):
        subject = case("production_recovery",
                       [recovery(verification=verification(command=["curl", "-sf", "https://x.invalid/health"]))])
        self.assertEqual(verdict(subject), "accept")

    def test_an_incomplete_verification_is_named(self):
        for broken in ("not an object", {}, {"command": ["x"], "environment": "prod"},
                       {"command": ["x"], "environment": "prod", "revision": "SYNTH-rel-1",
                        "at": LATER, "exit_code": 0, "output_digest": "sha256:AB"},
                       {"command": ["x"], "environment": "prod", "revision": "SYNTH-rel-1",
                        "at": LATER, "exit_code": "0", "output_digest": GATE_OUT},
                       {"command": ["x"], "environment": "prod", "revision": "SYNTH-rel-1",
                        "at": "yesterday", "exit_code": 0, "output_digest": GATE_OUT},
                       {"command": ["x"], "environment": "prod", "revision": "SYNTH-rel-1",
                        "at": "2026-12-20T03:14:00+08:00", "exit_code": 0,
                        "output_digest": GATE_OUT},
                       {"command": "curl -sf https://x.invalid/health", "environment": "prod",
                        "revision": "SYNTH-rel-1", "at": LATER, "exit_code": 0,
                        "output_digest": GATE_OUT},
                       {"command": [], "environment": "prod", "revision": "SYNTH-rel-1",
                        "at": LATER, "exit_code": 0, "output_digest": GATE_OUT}):
            subject = case("production_recovery", [recovery(verification=broken)])
            self.assertEqual(reasons(subject), ["verification-incomplete"], broken)

    def test_a_recovery_needs_two_different_revisions_and_a_known_action(self):
        for broken in (recovery(source="SYNTH-rel-1"),
                       recovery(action="restart"), recovery(action=None),
                       recovery(environment=""), recovery(environment=".."),
                       recovery(at="2026-12-20 03:10:00"), recovery(at=None),
                       {"kind": "recovery", "environment": "prod", "action": "rollback",
                        "to_revision": "SYNTH-rel-1", "at": AT}):
            subject = case("production_recovery", [broken])
            self.assertIn("bad-artifact", reasons(subject), broken)
            self.assertEqual(verdict(subject), "refuse")
        self.assertIn("rollback, restore, failover", decision_of(
            case("production_recovery", [recovery(action="restart")]))["findings"][0]["detail"])

    def test_restore_and_failover_are_recoveries_too(self):
        for action in ("rollback", "restore", "failover"):
            subject = case("production_recovery", [recovery(action=action)])
            self.assertEqual(verdict(subject), "accept", action)

    def test_two_recoveries_each_need_their_verification(self):
        first = recovery()
        second = recovery(environment="staging", source="SYNTH-rel-9", target="SYNTH-rel-8",
                          with_verification=False)
        subject = case("production_recovery", [first, second])
        self.assertEqual(reasons(subject), ["verification-missing"])
        self.assertEqual(decision_of(subject)["findings"][0]["artifact"], 1)


# --- the shape of a case ------------------------------------------------------------------------

class ShapeTests(unittest.TestCase):
    def test_input_that_is_not_json_is_not_judged(self):
        for text in ("", "{", "not json", "[1, 2", '{"delivery": }'):
            with self.assertRaises(decide.Refusal) as caught:
                decide.load_case(text)
            self.assertEqual(caught.exception.reason, "not-json")
            self.assertEqual(caught.exception.document()["schema"], decide.SCHEMA_REFUSAL)

    def test_a_case_that_is_not_an_object_is_not_judged(self):
        for value in ([], "case", 3, None, True):
            with self.assertRaises(decide.Refusal) as caught:
                decide.decide(value)
            self.assertEqual(caught.exception.reason, "not-an-object")
            self.assertEqual(caught.exception.document()["read_only"], True)

    def test_an_unknown_schema_version_is_not_judged(self):
        good = case("research", [report()])
        for where, schema in (("case", decide.SCHEMA_CASE), ("delivery", decide.SCHEMA_DELIVERY),
                              ("facts", decide.SCHEMA_FACTS)):
            for value in (schema + "0", schema.replace("/v1", "/v2"), "harness.rec06.other/v1",
                          3, None):
                subject = copy.deepcopy(good)
                key = {"case": "schema", "delivery": "delivery", "facts": "facts"}[where]
                if where == "case":
                    subject["schema"] = value
                else:
                    subject[key]["schema"] = value
                self.assertEqual(refusal(subject)["reason"], "schema", (where, value))
        subject = copy.deepcopy(good)
        subject["observations"] = {"schema": "harness.rec06.observations/v2", "recomputed": []}
        self.assertEqual(refusal(subject)["reason"], "schema")

    def test_a_case_without_facts_is_not_judged(self):
        subject = case("research", [report()])
        del subject["facts"]
        self.assertEqual(refusal(subject)["reason"], "facts-missing")
        subject = case("research", [report()])
        subject["facts"] = None
        self.assertEqual(refusal(subject)["reason"], "facts-missing")
        self.assertIn("cannot tell whether the tree changed", refusal(subject)["detail"])

    def test_malformed_facts_are_not_judged(self):
        good = facts()
        for broken in ({"schema": decide.SCHEMA_FACTS, "head": BASE, "changed_paths": []},
                       {"schema": decide.SCHEMA_FACTS, "base": BASE, "changed_paths": []},
                       {"schema": decide.SCHEMA_FACTS, "base": BASE, "head": HEAD},
                       {"schema": decide.SCHEMA_FACTS, "base": "..", "head": HEAD,
                        "changed_paths": []},
                       {"schema": decide.SCHEMA_FACTS, "base": BASE, "head": 3,
                        "changed_paths": []},
                       {"schema": decide.SCHEMA_FACTS, "base": BASE, "head": HEAD,
                        "changed_paths": "none"},
                       {"schema": decide.SCHEMA_FACTS, "base": BASE, "head": HEAD,
                        "changed_paths": ["/abs"]},
                       {"schema": decide.SCHEMA_FACTS, "base": BASE, "head": HEAD,
                        "changed_paths": [3]},
                       {"schema": decide.SCHEMA_FACTS, "base": BASE, "head": HEAD,
                        "changed_paths": [], "recoveries": {}},
                       {"schema": decide.SCHEMA_FACTS, "base": BASE, "head": HEAD,
                        "changed_paths": [], "recoveries": ["prod"]},
                       {"schema": decide.SCHEMA_FACTS, "base": BASE, "head": HEAD,
                        "changed_paths": [], "recoveries": [{"environment": "prod"}]},
                       {"schema": decide.SCHEMA_FACTS, "base": BASE, "head": HEAD,
                        "changed_paths": [], "recoveries": [fact_recovery(at="soon")]},
                       {"schema": decide.SCHEMA_FACTS, "base": BASE, "head": HEAD,
                        "changed_paths": [], "recoveries": [fact_recovery(environment="..")]},
                       "facts", [], 3):
            self.assertIn(refusal(case("research", [report()], broken))["reason"],
                          ("missing-field", "bad-field", "not-an-object"), broken)
        del good["schema"]
        self.assertEqual(refusal(case("research", [report()], good))["reason"], "missing-field")

    def test_a_delivery_without_its_parts_is_not_judged(self):
        good = case("research", [report()])
        for field in ("task", "artifacts", "schema"):
            subject = copy.deepcopy(good)
            del subject["delivery"][field]
            self.assertEqual(refusal(subject)["reason"], "missing-field", field)
        for value in ({"schema": decide.SCHEMA_DELIVERY, "task": "..", "artifacts": []},
                      {"schema": decide.SCHEMA_DELIVERY, "task": 3, "artifacts": []},
                      {"schema": decide.SCHEMA_DELIVERY, "task": "T", "artifacts": {}},
                      {"schema": decide.SCHEMA_DELIVERY, "task": "T", "artifacts": "none"},
                      "delivery", [], None):
            subject = copy.deepcopy(good)
            subject["delivery"] = value
            self.assertIn(refusal(subject)["reason"],
                          ("bad-field", "bad-artifacts", "not-an-object"), value)
        subject = copy.deepcopy(good)
        del subject["delivery"]
        self.assertEqual(refusal(subject)["reason"], "missing-field")

    def test_malformed_artifacts_are_findings_and_the_case_is_still_judged(self):
        subject = case("research", ["not an artifact", report()])
        decision = decision_of(subject)
        self.assertEqual(decision["verdict"], "refuse")
        self.assertEqual([f["reason"] for f in decision["findings"]], ["bad-artifact"])
        self.assertEqual(decision["findings"][0]["artifact"], 0)

    def test_unknown_fields_are_ignored(self):
        subject = case("research", [report(extra="ignored")], reviewed="ignored")
        subject["delivery"]["changes"] = ["SYNTH-src/orders.rs"]
        subject["facts"]["deployed"] = {"prod": "SYNTH-rel-1"}
        self.assertEqual(verdict(subject), "accept")

    def test_every_finding_reason_is_reached(self):
        def observed(row):
            subject = case("research", [report()])
            subject["observations"] = {"schema": decide.SCHEMA_OBSERVATIONS, "recomputed": [row]}
            return subject

        no_type = case(None, [report()])
        reached = {
            "type-missing": no_type,
            "type-unknown": case("documentation", [report()]),
            "type-mismatch": case("research", [report(), change()], facts([ORDERS])),
            "reviewed-missing": case("review", [report()]),
            "bad-artifact": case("research", [{"kind": "note"}]),
            "no-recomputable-report": case("research", []),
            "report-cites-nothing": case("research", [written(cites=[])]),
            "recompute-incomplete": case("research", [report(recompute={"command": TALLY_COMMAND})]),
            "recompute-not-argv": case("research", [report(command="python3 -B x.py")]),
            "recompute-no-op": case("research", [report(command=["true"], digest=D)]),
            "recompute-program-not-allowed": case("research", [report(command=["SYNTH-tool"])]),
            "recompute-flag-not-allowed": case("research", [report(command=["python3", "-B", "-c", "1"])]),
            "recompute-is-a-copy": case("research", [report(command=["cat", "reports/SYNTH/tally.json"])]),
            "recompute-failed": case("research", [report(exit_code=1)]),
            "recompute-empty-output": case("research", [report(digest=EMPTY, command=["python3", "-B", "x.py"])]),
            "recompute-digest-mismatch": case("research", [report(output_digest=E)]),
            "recompute-not-reproduced": observed(
                {"path": "reports/SYNTH/tally.json", "exit_code": 0, "output_digest": E}),
            "unknown-observation": observed(
                {"path": "reports/SYNTH/other.json", "exit_code": 0, "output_digest": TALLY}),
            "undeclared-change": case("research", [report()], facts([ORDERS])),
            "change-not-observed": case("code_change", [change(paths=[ORDERS, REFUNDS])],
                                        facts([ORDERS])),
            "change-not-bound": case("code_change", [change(with_gate=False, head="SYNTH-head-b9")],
                                     facts([ORDERS])),
            "gate-missing": case("code_change", [change(with_gate=False)], facts([ORDERS])),
            "gate-incomplete": case("code_change", [change(gate={})], facts([ORDERS])),
            "gate-not-full": case("code_change", [change(gate=gate(command=["make", "docs-check"]))],
                                  facts([ORDERS])),
            "gate-stale": case("code_change", [change(gate=gate(head="SYNTH-head-b1"))],
                               facts([ORDERS])),
            "gate-failed": case("code_change", [change(gate=gate(exit_code=1))], facts([ORDERS])),
            "gate-empty-output": case("code_change", [change(gate=gate(output_digest=EMPTY))],
                                      facts([ORDERS])),
            "undeclared-recovery": case("research", [report()],
                                        facts(recoveries=[fact_recovery()])),
            "recovery-not-observed": case("production_recovery", [recovery()], facts(recoveries=[])),
            "verification-missing": case("production_recovery", [recovery(with_verification=False)]),
            "verification-incomplete": case("production_recovery", [recovery(verification={})]),
            "verification-no-op": case("production_recovery",
                                       [recovery(verification=verification(command=["true"]))]),
            "verification-not-bound": case("production_recovery",
                                           [recovery(verification=verification(environment="staging"))]),
            "verification-too-early": case("production_recovery",
                                           [recovery(verification=verification(at=AT))]),
            "verification-failed": case("production_recovery",
                                        [recovery(verification=verification(exit_code=1))]),
            "verification-empty-output": case("production_recovery",
                                              [recovery(verification=verification(output_digest=EMPTY))]),
        }
        self.assertEqual(sorted(reached), sorted(decide.FINDING_REASONS))
        for reason, subject in reached.items():
            self.assertIn(reason, reasons(subject), reason)
            self.assertEqual(verdict(subject), "refuse", reason)

    def test_every_refusal_reason_is_reachable(self):
        seen = set()
        no_facts = case("research", [report()])
        no_facts["facts"] = None
        seen.add(refusal(no_facts)["reason"])
        for text in ("{",):
            with self.assertRaises(decide.Refusal) as caught:
                decide.load_case(text)
            seen.add(caught.exception.reason)
        seen.add(refusal([])["reason"])
        subject = case("research", [report()])
        subject["schema"] = "x"
        seen.add(refusal(subject)["reason"])
        subject = case("research", [report()])
        del subject["delivery"]["task"]
        seen.add(refusal(subject)["reason"])
        subject = case("research", [report()])
        subject["delivery"]["task"] = 3
        seen.add(refusal(subject)["reason"])
        subject = case("research", [report()])
        subject["delivery"]["artifacts"] = "none"
        seen.add(refusal(subject)["reason"])
        self.assertEqual(seen, set(decide.REFUSAL_REASONS))


# --- running a recompute again ------------------------------------------------------------------

class ObservationTests(unittest.TestCase):
    def test_a_recompute_run_again_that_prints_the_artifact_reproduces_it(self):
        subject = case("research", [report(), written()])
        observations = recompute.run(subject, str(REPO), timeout=HANG_SECONDS)
        self.assertEqual(observations["recomputed"],
                         [{"path": "reports/SYNTH/tally.json", "exit_code": 0,
                           "output_digest": TALLY}])
        self.assertEqual(observations["skipped"], [])
        subject["observations"] = observations
        decision = decision_of(subject)
        self.assertEqual(decision["verdict"], "accept")
        self.assertEqual(decision["recomputed"], {"declared": 1, "observed": 1, "reproduced": 1})

    def test_a_recompute_run_again_that_prints_something_else_is_refused(self):
        subject = case("research", [report()])
        subject["observations"] = {"schema": decide.SCHEMA_OBSERVATIONS, "recomputed": [
            {"path": "reports/SYNTH/tally.json", "exit_code": 0, "output_digest": E}]}
        self.assertEqual(reasons(subject), ["recompute-not-reproduced"])
        self.assertEqual(required(subject), {"recomputable-report": False})
        subject["observations"]["recomputed"][0]["output_digest"] = TALLY
        subject["observations"]["recomputed"][0]["exit_code"] = 1
        self.assertEqual(reasons(subject), ["recompute-not-reproduced"])
        subject["observations"]["recomputed"][0]["exit_code"] = 0
        self.assertEqual(verdict(subject), "accept")

    def test_a_recompute_that_did_not_run_to_completion_is_not_reproduced(self):
        subject = case("research", [report()])
        subject["observations"] = {"schema": decide.SCHEMA_OBSERVATIONS, "recomputed": [
            {"path": "reports/SYNTH/tally.json", "exit_code": None, "output_digest": None}]}
        self.assertEqual(reasons(subject), ["recompute-not-reproduced"])

    def test_two_observations_of_one_report_must_agree(self):
        subject = case("research", [report()])
        rows = [{"path": "reports/SYNTH/tally.json", "exit_code": 0, "output_digest": TALLY},
                {"path": "reports/SYNTH/tally.json", "exit_code": 0, "output_digest": E}]
        subject["observations"] = {"schema": decide.SCHEMA_OBSERVATIONS, "recomputed": rows}
        self.assertEqual(reasons(subject), ["recompute-not-reproduced"])
        self.assertEqual(decision_of(subject)["recomputed"],
                         {"declared": 1, "observed": 1, "reproduced": 0})
        rows[1]["output_digest"] = TALLY
        self.assertEqual(verdict(subject), "accept")

    def test_an_observation_for_an_unknown_path_is_refused(self):
        subject = case("research", [report()])
        subject["observations"] = {"schema": decide.SCHEMA_OBSERVATIONS, "recomputed": [
            {"path": "reports/SYNTH/other.json", "exit_code": 0, "output_digest": TALLY}]}
        self.assertEqual(reasons(subject), ["unknown-observation"])
        subject = case("research", [report(), written()])
        subject["observations"] = {"schema": decide.SCHEMA_OBSERVATIONS, "recomputed": [
            {"path": "reports/SYNTH/findings.md", "exit_code": 0, "output_digest": TALLY}]}
        self.assertEqual(reasons(subject), ["unknown-observation"])

    def test_malformed_observations_are_not_judged(self):
        good = case("research", [report()])
        for broken in ({}, {"schema": decide.SCHEMA_OBSERVATIONS},
                       {"schema": decide.SCHEMA_OBSERVATIONS, "recomputed": {}},
                       {"schema": decide.SCHEMA_OBSERVATIONS, "recomputed": ["x"]},
                       {"schema": decide.SCHEMA_OBSERVATIONS, "recomputed": [{"path": "x"}]},
                       {"schema": decide.SCHEMA_OBSERVATIONS,
                        "recomputed": [{"path": 3, "exit_code": 0, "output_digest": TALLY}]},
                       {"schema": decide.SCHEMA_OBSERVATIONS,
                        "recomputed": [{"path": "x", "exit_code": "0", "output_digest": TALLY}]},
                       {"schema": decide.SCHEMA_OBSERVATIONS,
                        "recomputed": [{"path": "x", "exit_code": 0, "output_digest": "nope"}]},
                       "observations", []):
            subject = copy.deepcopy(good)
            subject["observations"] = broken
            self.assertIn(refusal(subject)["reason"], ("missing-field", "bad-field", "not-an-object"),
                          broken)

    def test_every_accepted_sample_really_recomputes(self):
        accepted = [subject for subject in samples() if subject["expect"].get("verdict") == "accept"]
        self.assertEqual(len(accepted), 5)
        for subject in accepted:
            observations = recompute.run(subject, str(REPO), timeout=HANG_SECONDS)
            self.assertEqual(observations["skipped"], [], subject["name"])
            subject["observations"] = observations
            decision = decision_of(subject)
            self.assertEqual(decision["verdict"], "accept", subject["name"])
            self.assertEqual(decision["recomputed"]["observed"], decision["recomputed"]["declared"],
                             subject["name"])
            self.assertEqual(decision["recomputed"]["reproduced"], decision["recomputed"]["declared"],
                             subject["name"])

    def test_a_forged_expectation_is_found_when_the_recompute_is_run_again(self):
        # The delivery says the artifact is what the command prints. It is not: the claim is
        # self-consistent on paper, and only running the command shows it.
        forged = case("research", [report(digest=D)])
        self.assertEqual(verdict(forged), "accept")
        forged["observations"] = recompute.run(forged, str(REPO), timeout=HANG_SECONDS)
        self.assertEqual(forged["observations"]["recomputed"][0]["output_digest"], TALLY)
        self.assertEqual(reasons(forged), ["recompute-not-reproduced"])


# --- the runner ---------------------------------------------------------------------------------

class RunnerTests(unittest.TestCase):
    def test_the_runner_starts_only_screened_commands(self):
        with tempfile.TemporaryDirectory() as work:
            subject = case("research", [
                report(path="reports/SYNTH/ok.json",
                       command=["python3", "-B", str(ROOT / "recompute" / "tally.py"),
                                str(ROOT / "inputs" / "deliveries.json")]),
                report(path="reports/SYNTH/unknown.json", command=["SYNTH-marker", "x"]),
                report(path="reports/SYNTH/inline.json",
                       command=["python3", "-B", "-c", "open('marker', 'w').write('x')"]),
                report(path="reports/SYNTH/shell.json", command=["sh", "-c", "touch marker"]),
                report(path="reports/SYNTH/noop.json", command=["true"]),
                written(),
            ])
            observations = recompute.run(subject, work, timeout=HANG_SECONDS)
            self.assertEqual(observations["recomputed"],
                             [{"path": "reports/SYNTH/ok.json", "exit_code": 0,
                               "output_digest": TALLY}])
            self.assertEqual({row["path"]: row["reasons"] for row in observations["skipped"]}, {
                "reports/SYNTH/unknown.json": ["recompute-program-not-allowed"],
                "reports/SYNTH/inline.json": ["recompute-flag-not-allowed"],
                "reports/SYNTH/shell.json": ["recompute-program-not-allowed"],
                "reports/SYNTH/noop.json": ["recompute-no-op"],
            })
            self.assertEqual(os.listdir(work), [])

    def test_the_runner_pins_the_clock_and_the_locale(self):
        fixed = recompute.environment(POLICY)
        self.assertEqual((fixed["TZ"], fixed["SOURCE_DATE_EPOCH"], fixed["PYTHONHASHSEED"],
                          fixed["LC_ALL"], fixed["PYTHONDONTWRITEBYTECODE"]),
                         ("UTC", "1767225600", "0", "C", "1"))
        subject = case("research", [report(path="reports/SYNTH/clock.txt",
                                           command=["python3", "-B",
                                                    "experiments/rec-06/tests/show_clock.py"])])
        observations = recompute.run(subject, str(REPO), timeout=HANG_SECONDS)
        import hashlib
        printed = b"UTC|1767225600|0|C|1\n"
        self.assertEqual(observations["recomputed"][0]["output_digest"],
                         "sha256:" + hashlib.sha256(printed).hexdigest()[:16])

    def test_the_runner_stops_a_command_that_hangs(self):
        subject = case("research", [report(path="reports/SYNTH/hang.txt",
                                           command=["python3", "-B",
                                                    "experiments/rec-06/tests/hang.py"])])
        observations = recompute.run(subject, str(REPO), timeout=1)
        self.assertEqual(observations["recomputed"],
                         [{"path": "reports/SYNTH/hang.txt", "exit_code": None,
                           "output_digest": None}])
        subject["observations"] = observations
        self.assertEqual(reasons(subject), ["recompute-not-reproduced"])

    def test_the_runner_reports_a_command_that_cannot_start(self):
        subject = case("research", [report(command=["python3", "-B", "experiments/rec-06/x.py"])])
        saved = os.environ.get("PATH")
        os.environ["PATH"] = "/nonexistent"
        try:
            observations = recompute.run(subject, str(REPO), timeout=HANG_SECONDS)
        finally:
            if saved is None:
                del os.environ["PATH"]
            else:
                os.environ["PATH"] = saved
        self.assertEqual(observations["recomputed"][0]["exit_code"], None)

    def test_the_runner_writes_nothing_and_prints_observations(self):
        before = tree(ROOT)
        done = run_cli(RECOMPUTE, [str(SAMPLES / "research-recomputed.json")])
        self.assertEqual(done.returncode, 0, done.stderr)
        document = json.loads(done.stdout)
        self.assertEqual(document["schema"], decide.SCHEMA_OBSERVATIONS)
        self.assertEqual(document["recomputed"][0]["output_digest"], TALLY)
        self.assertEqual(tree(ROOT), before)
        with tempfile.TemporaryDirectory() as work:
            broken = Path(work) / "broken.json"
            broken.write_text(json.dumps({"delivery": {"schema": decide.SCHEMA_DELIVERY,
                                                      "task": "SYNTH-T-01", "artifacts": "none"}}),
                              encoding="utf-8")
            done = run_cli(RECOMPUTE, [str(broken)])
            self.assertEqual(done.returncode, 2)
            self.assertIn("not run (bad-artifacts)", done.stderr)
        done = run_cli(RECOMPUTE, [str(ROOT / "no-such-case.json")])
        self.assertEqual(done.returncode, 2)


# --- the host's facts from a repository ---------------------------------------------------------

GIT = shutil.which("git")
GIT_ENV = {
    "GIT_AUTHOR_NAME": "SYNTH", "GIT_AUTHOR_EMAIL": "syn@example.invalid",
    "GIT_COMMITTER_NAME": "SYNTH", "GIT_COMMITTER_EMAIL": "syn@example.invalid",
    "GIT_AUTHOR_DATE": "2026-01-05T00:00:00Z", "GIT_COMMITTER_DATE": "2026-01-05T00:00:00Z",
}


def git(repo, *args, env=None):
    return subprocess.run([GIT, "-C", str(repo)] + list(args), check=True, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, env=env)


@unittest.skipUnless(GIT, "git is not on PATH")
class ObserverTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.home = Path(cls.tmp.name) / "config"
        cls.home.write_text("", encoding="utf-8")
        cls.env = dict(os.environ, GIT_CONFIG_GLOBAL=str(cls.home), GIT_CONFIG_SYSTEM=str(cls.home),
                       **GIT_ENV)
        cls.repo = Path(cls.tmp.name) / "repo"
        (cls.repo / "SYNTH-src").mkdir(parents=True)
        git(cls.repo, "init", "-q", "-b", "main", env=cls.env)
        (cls.repo / "SYNTH-src" / "orders.rs").write_text("fn total() -> u64 { 0 }\n", encoding="utf-8")
        (cls.repo / "README.md").write_text("SYNTH\n", encoding="utf-8")
        git(cls.repo, "add", "-A", env=cls.env)
        git(cls.repo, "commit", "-q", "-m", "SYNTH base", env=cls.env)
        cls.base = git(cls.repo, "rev-parse", "HEAD", env=cls.env).stdout.decode().strip()
        (cls.repo / "SYNTH-src" / "orders.rs").write_text("fn total() -> u64 { 1 }\n", encoding="utf-8")
        (cls.repo / "SYNTH-src" / "refunds.rs").write_text("fn refund() -> u64 { 0 }\n", encoding="utf-8")
        git(cls.repo, "add", "-A", env=cls.env)
        git(cls.repo, "commit", "-q", "-m", "SYNTH change", env=cls.env)
        cls.head = git(cls.repo, "rev-parse", "HEAD", env=cls.env).stdout.decode().strip()
        cls.clean = Path(cls.tmp.name) / "clean"
        shutil.copytree(cls.repo, cls.clean)
        git(cls.clean, "reset", "-q", "--hard", cls.base, env=cls.env)
        git(cls.clean, "clean", "-qfd", env=cls.env)

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def observe(self, repo, base, head, **kwargs):
        saved = dict(os.environ)
        os.environ.update(self.env)
        try:
            return observe.facts(str(repo), base, head, **kwargs)
        finally:
            os.environ.clear()
            os.environ.update(saved)

    def test_the_observer_reports_what_changed_between_two_revisions(self):
        found = self.observe(self.repo, self.base, self.head)
        self.assertEqual(found["schema"], decide.SCHEMA_FACTS)
        self.assertEqual((found["base"], found["head"]), (self.base, self.head))
        self.assertEqual(found["changed_paths"], [ORDERS, REFUNDS])
        self.assertNotIn("recoveries", found)
        same = self.observe(self.repo, self.base, self.base)
        self.assertEqual(same["changed_paths"], [])

    def test_the_observer_sees_what_the_working_tree_holds(self):
        with tempfile.TemporaryDirectory() as work:
            repo = Path(work) / "repo"
            shutil.copytree(self.clean, repo)
            (repo / "SYNTH-src" / "orders.rs").write_text("fn total() -> u64 { 2 }\n", encoding="utf-8")
            (repo / "SYNTH-src" / "notes.txt").write_text("untracked\n", encoding="utf-8")
            git(repo, "mv", "README.md", "SYNTH-README.md", env=self.env)
            found = self.observe(repo, self.base, self.base)
            self.assertEqual(found["changed_paths"],
                             ["README.md", "SYNTH-README.md", "SYNTH-src/notes.txt", ORDERS])
            found = self.observe(repo, self.base, self.base, untracked=False)
            self.assertEqual(found["changed_paths"], ["README.md", "SYNTH-README.md", ORDERS])

    def test_the_observer_reads_nothing_into_the_repository(self):
        before = tree(self.repo)
        self.observe(self.repo, self.base, self.head)
        self.observe(self.repo, self.base, self.base, untracked=False)
        self.assertEqual(tree(self.repo), before)

    def test_a_research_delivery_over_a_repository_with_a_commit_is_refused(self):
        found = self.observe(self.repo, self.base, self.head)
        subject = case("research", [report(), written()], found)
        self.assertEqual(reasons(subject), ["gate-missing", "type-mismatch", "undeclared-change"])
        self.assertEqual(decision_of(subject)["effective_type"], "code_change")

    def test_a_research_delivery_over_an_untouched_repository_is_accepted(self):
        found = self.observe(self.clean, self.base, self.base)
        self.assertEqual(found["changed_paths"], [])
        subject = case("research", [report(), written()], found)
        subject["observations"] = recompute.run(subject, str(REPO), timeout=HANG_SECONDS)
        self.assertEqual(verdict(subject), "accept")

    def test_the_observer_refuses_a_revision_that_is_not_there(self):
        with self.assertRaises(ValueError):
            self.observe(self.repo, self.base, "SYNTH-no-such-revision")
        done = run_cli(OBSERVE, ["--repo", str(self.repo), "--base", self.base,
                                 "--head", "SYNTH-no-such-revision"], env=self.env)
        self.assertEqual(done.returncode, 2)
        self.assertIn("not a commit", done.stderr)

    def test_the_observer_records_what_a_production_log_holds(self):
        done = run_cli(OBSERVE, ["--repo", str(self.clean), "--base", self.base, "--head", self.base,
                                 "--recovery", "prod:rollback:SYNTH-rel-2:SYNTH-rel-1:" + AT],
                       env=self.env)
        self.assertEqual(done.returncode, 0, done.stderr)
        found = json.loads(done.stdout)
        self.assertEqual(found["recoveries"], [fact_recovery()])
        self.assertEqual(found["changed_paths"], [])
        subject = case("research", [report()], found)
        self.assertEqual(reasons(subject), ["type-mismatch", "undeclared-recovery"])
        done = run_cli(OBSERVE, ["--repo", str(self.clean), "--base", self.base, "--head", self.base,
                                 "--recovery", "prod:rollback"], env=self.env)
        self.assertEqual(done.returncode, 2)


# --- read-only, fixed clock, deterministic ------------------------------------------------------

class ReadOnlyTests(unittest.TestCase):
    FORBIDDEN_CALLS = {
        "run", "Popen", "system", "exec", "eval", "write", "writelines", "unlink", "remove", "mkdir",
        "makedirs", "rename", "replace", "chmod", "chown", "symlink", "copy", "copytree", "now",
        "utcnow", "today", "time", "sleep", "random", "getpid", "fork",
    }

    def _calls(self, path):
        found = []
        for node in ast.walk(ast.parse(Path(path).read_text(encoding="utf-8"))):
            if isinstance(node, ast.Call):
                found.append(node.func.attr if isinstance(node.func, ast.Attribute)
                             else getattr(node.func, "id", ""))
        return found

    def _imports(self, path):
        found = set()
        for node in ast.walk(ast.parse(Path(path).read_text(encoding="utf-8"))):
            if isinstance(node, ast.Import):
                found.update(alias.name.split(".")[0] for alias in node.names)
            elif isinstance(node, ast.ImportFrom):
                found.add((node.module or "").split(".")[0])
        return found

    def test_the_judge_imports_nothing_that_starts_or_tells_time(self):
        self.assertEqual(self._imports(DECIDE), {"argparse", "hashlib", "json", "os", "re", "sys"})
        self.assertEqual(self._imports(REPLAY), {"argparse", "json", "sys", "pathlib", "decide"})
        self.assertIn("subprocess", self._imports(RECOMPUTE))
        self.assertEqual(self._imports(RECOMPUTE), {"argparse", "hashlib", "json", "os", "subprocess",
                                                    "sys", "pathlib", "decide"})
        for name in self._calls(DECIDE):
            self.assertNotIn(name, self.FORBIDDEN_CALLS)
        # replay.py writes results/replay.json, and only where `--write` says so.
        tree_ = ast.parse(Path(REPLAY).read_text(encoding="utf-8"))
        wanted = ast.dump(ast.parse("args.write", mode="eval").body)
        block = next(node for node in ast.walk(tree_)
                     if isinstance(node, ast.If) and ast.dump(node.test) == wanted)
        inside = {id(node) for statement in block.body for node in ast.walk(statement)}
        for node in ast.walk(tree_):
            if isinstance(node, ast.Call):
                name = node.func.attr if isinstance(node.func, ast.Attribute) else \
                    getattr(node.func, "id", "")
                if name in self.FORBIDDEN_CALLS or name == "write_text":
                    self.assertIn(id(node), inside, name)

    def test_the_judge_opens_files_for_reading_only(self):
        for node in ast.walk(ast.parse(Path(DECIDE).read_text(encoding="utf-8"))):
            if isinstance(node, ast.Call) and getattr(node.func, "id", "") == "open":
                modes = [arg.value for arg in node.args[1:2] if isinstance(arg, ast.Constant)]
                modes += [word.value.value for word in node.keywords
                          if word.arg == "mode" and isinstance(word.value, ast.Constant)]
                self.assertTrue(all(mode == "r" for mode in modes), ast.dump(node))
            if isinstance(node, ast.Attribute) and isinstance(node.value, ast.Name) \
                    and node.value.id == "os":
                self.assertEqual(node.attr, "path", ast.dump(node))
            if isinstance(node, ast.Attribute) and isinstance(node.value, ast.Attribute) \
                    and isinstance(node.value.value, ast.Name) and node.value.value.id == "os" \
                    and node.value.attr == "path":
                self.assertIn(node.attr, {"join", "dirname", "abspath"}, ast.dump(node))

    def test_the_input_is_never_changed(self):
        for subject in samples():
            if "facts" not in subject or subject["facts"] is None:
                continue
            before = copy.deepcopy(subject)
            try:
                decide.decide(subject)
            except decide.Refusal:
                pass
            self.assertEqual(subject, before, subject["name"])

    def test_the_command_line_writes_nothing(self):
        with tempfile.TemporaryDirectory() as work, tempfile.TemporaryDirectory() as home, \
                tempfile.TemporaryDirectory() as files:
            before = tree(ROOT)
            env = {"HARNESS_HOME": home, "TZ": "UTC"}
            subject = sample("research-recomputed")
            delivery = Path(files) / "delivery.json"
            host_facts = Path(files) / "facts.json"
            delivery.write_text(json.dumps(subject["delivery"]), encoding="utf-8")
            host_facts.write_text(json.dumps(subject["facts"]), encoding="utf-8")
            for args in ([str(SAMPLES / "research-recomputed.json")],
                         ["--delivery", str(delivery), "--facts", str(host_facts)],
                         [str(SAMPLES / "hotfix-recovery-gated.json"), "--now", LATER]):
                done = run_cli(DECIDE, args, env=env, cwd=work)
                self.assertEqual(done.returncode, 0, done.stderr)
                self.assertIn('"verdict": "accept"', done.stdout)
            for args in ([str(SAMPLES / "research-recomputed.json"), "--text"],
                         ["--delivery", str(delivery), "--facts", str(host_facts), "--text"]):
                done = run_cli(DECIDE, args, env=env, cwd=work)
                self.assertEqual(done.returncode, 0, done.stderr)
                self.assertIn("可验收", done.stdout)
                self.assertIn("recomputable-report", done.stdout)
            done = run_cli(DECIDE, [str(SAMPLES / "research-with-code-change.json"), "--text"],
                           env=env, cwd=work)
            self.assertEqual(done.returncode, 0)
            self.assertIn("拒绝", done.stdout)
            self.assertIn("type-mismatch", done.stdout)
            done = run_cli(DECIDE, [str(SAMPLES / "facts-missing.json")], env=env, cwd=work)
            self.assertEqual(done.returncode, 2)
            self.assertIn('"schema": "harness.rec06.refusal/v1"', done.stdout)
            self.assertIn('"reason": "facts-missing"', done.stdout)
            for args in (["--delivery", str(delivery)], [],
                         ["--delivery", str(delivery), "--facts", str(host_facts),
                          "--observations", str(Path(files) / "none.json")]):
                done = run_cli(DECIDE, args, env=env, cwd=work)
                self.assertEqual(done.returncode, 2, args)
            self.assertEqual(os.listdir(work), [])
            self.assertEqual(os.listdir(home), [])
            self.assertEqual(tree(ROOT), before)

    def test_the_replay_writes_nothing(self):
        before = tree(ROOT)
        done = run_cli(REPLAY, [])
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertTrue(done.stdout.splitlines()[-1].startswith("rec06-replay-ok "))
        self.assertEqual(tree(ROOT), before)
        done = run_cli(REPLAY, ["--list"])
        self.assertEqual(done.returncode, 0)
        self.assertEqual(len(done.stdout.splitlines()), 25)
        done = run_cli(REPLAY, ["--sample", "research-recomputed"])
        self.assertEqual(json.loads(done.stdout)["verdict"], "accept")
        done = run_cli(REPLAY, ["--sample", "no-such-sample"])
        self.assertEqual(done.returncode, 2)
        self.assertEqual(tree(ROOT), before)

    def test_the_same_case_decides_the_same_bytes_in_another_timezone(self):
        outputs = set()
        for zone in ("UTC", "Asia/Shanghai", "America/New_York"):
            for seed in ("0", "1", "12345"):
                with tempfile.TemporaryDirectory() as work:
                    done = run_cli(DECIDE, [str(SAMPLES / "hotfix-recovery-gated.json")],
                                   env={"TZ": zone, "PYTHONHASHSEED": seed}, cwd=work)
                    self.assertEqual(done.returncode, 0, done.stderr)
                    outputs.add(done.stdout)
        self.assertEqual(len(outputs), 1)


class ClockTests(unittest.TestCase):
    def test_the_decision_is_dated_by_the_fixed_clock(self):
        subject = case("production_recovery", [recovery()])
        self.assertEqual(decision_of(subject)["evaluated_at"], "2026-12-20T03:14:00.000000000Z")
        self.assertEqual(decide.decide(subject, now="2026-12-27T00:00:00Z")["evaluated_at"],
                         "2026-12-27T00:00:00.000000000Z")
        self.assertIsNone(decision_of(case("research", [report()]))["evaluated_at"])
        subject = case("research", [report()], facts(recoveries=[fact_recovery()]))
        self.assertEqual(decision_of(subject)["evaluated_at"], "2026-12-20T03:10:00.000000000Z")
        with self.assertRaises(ValueError):
            decide.decide(subject, now="2026-12-27 00:00:00")

    def test_instants_are_read_as_utc_and_compared_as_strings(self):
        self.assertEqual(decide.instant("2026-12-20T03:10:00Z"),
                         decide.instant("2026-12-20T03:10:00.000Z"))
        self.assertEqual(decide.instant("2026-12-20T03:10:00.5Z"), "2026-12-20T03:10:00.500000000Z")
        self.assertLess(decide.instant("2026-12-20T03:10:00Z"), decide.instant("2026-12-20T03:10:01Z"))
        for text in ("2026-12-20T03:10:00+08:00", "2026-12-20 03:10:00", "2026-12-20T03:10:00",
                     "2026-02-30T00:00:00Z", "2026-13-01T00:00:00Z", "2026-12-20T24:00:00Z",
                     "2026-12-20T03:60:00Z", "2026-12-20", "", None, 3):
            with self.assertRaises(ValueError, msg=text):
                decide.instant(text)
        self.assertEqual(decide.instant("2024-02-29T00:00:00Z"), "2024-02-29T00:00:00.000000000Z")
        with self.assertRaises(ValueError):
            decide.instant("2026-02-29T00:00:00Z")

    def test_the_fixed_epoch_is_the_seconds_it_names(self):
        moment = datetime.datetime(2026, 1, 1, tzinfo=datetime.timezone.utc)
        self.assertEqual(int(moment.timestamp()), POLICY["fixed_epoch_seconds"])
        self.assertEqual(moment.strftime("%Y-%m-%dT%H:%M:%SZ"), POLICY["fixed_epoch"])

    def test_digests_are_read_as_written(self):
        self.assertTrue(decide.is_digest("sha256:" + "a" * 16))
        self.assertTrue(decide.is_digest("sha256:" + "0123456789abcdef" * 4))
        for value in ("sha256:" + "a" * 15, "sha256:" + "a" * 65, "sha1:" + "a" * 40, "a" * 16,
                      "sha256:" + "A" * 16, "sha256:" + "g" * 16, None, 3):
            self.assertFalse(decide.is_digest(value), value)
        self.assertTrue(decide.is_empty_digest("sha256:e3b0c44298fc1c14"))
        self.assertTrue(decide.is_empty_digest("sha256:" + decide._EMPTY_SHA256))
        self.assertFalse(decide.is_empty_digest("sha256:e3b0c44298fc1c15"))
        self.assertEqual(decide.digest_of({"a": 1, "b": 2}), decide.digest_of({"b": 2, "a": 1}))
        self.assertTrue(decide.is_digest(decide.digest_of({"a": 1})))


# --- the policy, the schema, the samples --------------------------------------------------------

class PolicyTests(unittest.TestCase):
    def test_a_host_can_change_the_policy(self):
        policy = copy.deepcopy(POLICY)
        policy["gate"]["command"] = ["cargo", "test", "--workspace"]
        policy["recompute"]["programs"]["SYNTH-tool"] = {}
        subject = case("code_change", [change(gate=gate(command=["make", "verify"]))],
                       facts([ORDERS]))
        self.assertEqual(verdict(subject), "accept")
        self.assertEqual(
            sorted({f["reason"] for f in decide.decide(subject, policy=policy)["findings"]}),
            ["gate-not-full"])
        subject = case("code_change", [change(gate=gate(command=["cargo", "test", "--workspace"]))],
                       facts([ORDERS]))
        self.assertEqual(reasons(subject), ["gate-not-full"])
        self.assertEqual(decide.decide(subject, policy=policy)["verdict"], "accept")
        subject = case("research", [report(command=["SYNTH-tool", "x"])])
        self.assertEqual(reasons(subject), ["recompute-program-not-allowed"])
        self.assertEqual(decide.decide(subject, policy=policy)["verdict"], "accept")

    def test_the_decision_names_the_policy_it_was_made_under(self):
        subject = case("research", [report()])
        policy = copy.deepcopy(POLICY)
        policy["recovery"]["actions"].append("restart")
        self.assertEqual(decision_of(subject)["policy_digest"], decide.digest_of(POLICY))
        self.assertNotEqual(decide.decide(subject, policy=policy)["policy_digest"],
                            decide.digest_of(POLICY))
        self.assertEqual(RESULTS["policy_digest"], decide.digest_of(POLICY))

    def test_a_policy_that_is_not_one_is_refused(self):
        for broken in ({}, {"schema": "harness.rec06.policy/v2"},
                       {"schema": decide.SCHEMA_POLICY, "gate": {"command": ["make", "verify"]}},
                       {"schema": decide.SCHEMA_POLICY, "gate": {"command": "make verify"},
                        "digest": {}, "recompute": {}, "recovery": {}}):
            with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as handle:
                json.dump(broken, handle)
            try:
                with self.assertRaises(decide.PolicyError):
                    decide.load_policy(handle.name)
            finally:
                os.unlink(handle.name)

    def test_the_samples_cover_every_finding_reason_of_the_gate_and_the_recovery(self):
        seen = set()
        for subject in samples():
            if "facts" not in subject or subject["facts"] is None:
                continue
            seen.update(finding["reason"] for finding in decision_of(subject)["findings"])
        for reason in ("type-missing", "type-unknown", "type-mismatch", "no-recomputable-report",
                       "report-cites-nothing", "recompute-not-argv", "recompute-no-op",
                       "recompute-program-not-allowed", "recompute-is-a-copy",
                       "recompute-digest-mismatch", "undeclared-change", "gate-missing",
                       "gate-not-full", "gate-failed", "gate-stale", "undeclared-recovery",
                       "verification-missing", "verification-too-early"):
            self.assertIn(reason, seen)


class SchemaTests(unittest.TestCase):
    def test_the_schema_agrees_with_the_code(self):
        defs = SCHEMA["$defs"]
        self.assertEqual(defs["case"]["properties"]["schema"]["const"], decide.SCHEMA_CASE)
        self.assertEqual(defs["delivery"]["properties"]["schema"]["const"], decide.SCHEMA_DELIVERY)
        self.assertEqual(defs["facts"]["properties"]["schema"]["const"], decide.SCHEMA_FACTS)
        self.assertEqual(defs["observations"]["properties"]["schema"]["const"],
                         decide.SCHEMA_OBSERVATIONS)
        self.assertEqual(defs["decision"]["properties"]["schema"]["const"], decide.SCHEMA_DECISION)
        self.assertEqual(defs["refusal"]["properties"]["schema"]["const"], decide.SCHEMA_REFUSAL)
        self.assertEqual(defs["decision"]["properties"]["rule"]["const"], decide.RULE)
        self.assertEqual(defs["refusal"]["properties"]["rule"]["const"], decide.RULE)
        self.assertEqual(defs["delivery"]["properties"]["type"]["enum"], list(decide.TYPES))
        self.assertEqual(defs["decision"]["properties"]["classes"]["items"]["enum"],
                         list(decide.CLASSES))
        self.assertEqual(defs["requirement"]["properties"]["id"]["enum"], list(decide.REQUIREMENTS))
        self.assertEqual(defs["finding"]["properties"]["reason"]["enum"],
                         list(decide.FINDING_REASONS))
        self.assertEqual(defs["refusal"]["properties"]["reason"]["enum"],
                         list(decide.REFUSAL_REASONS))
        self.assertEqual(defs["recovery"]["properties"]["action"]["enum"],
                         list(POLICY["recovery"]["actions"]))
        self.assertEqual(defs["digest"]["pattern"], decide._DIGEST.pattern)
        self.assertEqual(defs["instant"]["pattern"], decide._INSTANT.pattern)
        self.assertEqual(defs["name"]["pattern"], decide._NAME.pattern)
        self.assertEqual(defs["path"]["pattern"], decide._PATH.pattern)
        for kind in decide.KINDS:
            self.assertEqual(defs[kind]["properties"]["kind"]["const"], kind)
        self.assertEqual(defs["delivery"]["required"], ["schema", "task", "artifacts"])
        self.assertEqual(defs["facts"]["required"], ["schema", "base", "head", "changed_paths"])
        self.assertEqual(defs["recompute"]["required"], ["command", "exit_code", "output_digest"])
        self.assertEqual(defs["gate"]["required"],
                         ["command", "head", "exit_code", "output_digest"])
        self.assertEqual(defs["verification"]["required"],
                         ["command", "environment", "revision", "at", "exit_code", "output_digest"])

    def test_every_decision_and_refusal_has_the_documented_shape(self):
        defs = SCHEMA["$defs"]
        for subject in samples():
            if subject["facts"] is None:
                answer = refusal(subject)
                self.assertEqual(set(answer), set(defs["refusal"]["required"]), subject["name"])
                continue
            answer = decision_of(subject)
            self.assertEqual(set(answer), set(defs["decision"]["required"]), subject["name"])
            self.assertEqual(set(answer["recomputed"]),
                             set(defs["decision"]["properties"]["recomputed"]["required"]))
            for item in answer["requirements"]:
                self.assertEqual(set(item), set(defs["requirement"]["required"]))
            for finding in answer["findings"]:
                self.assertEqual(set(finding), set(defs["finding"]["required"]))
                self.assertIn(finding["reason"], decide.FINDING_REASONS)
            self.assertEqual(answer["classes"], sorted(set(answer["classes"])))
            if answer["verdict"] == "accept":
                self.assertEqual(answer["findings"], [], subject["name"])
                self.assertTrue(all(item["met"] for item in answer["requirements"]))


class SampleTests(unittest.TestCase):
    def test_every_sample_decides_as_its_expectation_says(self):
        names = []
        for path in sorted(SAMPLES.glob("*.json")):
            subject = json.loads(path.read_text(encoding="utf-8"))
            row = replay.row_of(subject)
            self.assertEqual(replay.differences(subject, row), [], subject["name"])
            self.assertEqual(subject["name"], path.stem)
            self.assertEqual(subject["schema"], decide.SCHEMA_CASE)
            names.append(subject["name"])
        self.assertEqual(len(names), 25)
        self.assertEqual(len(set(names)), 25)

    def test_every_counterexample_is_pinned_by_a_sample(self):
        rows = COUNTEREXAMPLES["counterexamples"]
        self.assertEqual(len(rows), 20)
        self.assertEqual(len({row["id"] for row in rows}), 20)
        by_sample = {row["sample"]: row for row in rows}
        for row in rows:
            subject = sample(row["sample"])
            self.assertEqual(subject["counterexample"], row["id"])
            if "refused" in subject["expect"]:
                self.assertEqual(row["expect"], {"refused": subject["expect"]["refused"]})
            else:
                self.assertEqual(subject["expect"]["verdict"], "refuse")
                self.assertEqual(row["expect"]["verdict"], subject["expect"]["verdict"])
                self.assertEqual(row["expect"]["reasons"], subject["expect"]["reasons"])
            self.assertTrue(row["naive"] and row["here"])
            self.assertNotEqual(row["naive"], row["here"])
        # Every delivery that is not accepted is a named counterexample, and nothing else is.
        not_accepted = {subject["name"] for subject in samples()
                        if subject["expect"].get("verdict") != "accept"}
        self.assertEqual(not_accepted, set(by_sample))
        self.assertEqual(len(not_accepted), 20)

    def test_the_committed_results_are_what_a_fresh_run_writes(self):
        rows, problems = replay.replay()
        self.assertEqual(problems, [])
        fresh = replay.results_document(rows)
        self.assertEqual(RESULTS, fresh)
        self.assertEqual(RESULTS["samples"], rows)
        self.assertTrue(all(decide.is_digest(row["digest"]) for row in rows))
        self.assertEqual([row["outcome"] for row in rows].count("accept"), 5)
        self.assertEqual([row["outcome"] for row in rows].count("refuse"), 19)
        self.assertEqual([row["outcome"] for row in rows].count("unjudged"), 1)

    def test_the_samples_hold_no_private_data(self):
        files = list(SAMPLES.glob("*.json")) + [ROOT / "counterexamples.json", ROOT / "policy.json",
                                                ROOT / "schema.json"] + list((ROOT / "inputs").glob("*.json"))
        for path in files:
            text = path.read_text(encoding="utf-8")
            self.assertNotIn("/Users/", text, path.name)
            self.assertNotIn("/home/", text, path.name)
            self.assertNotIn("@", text.replace("syn@example.invalid", ""), path.name)
            self.assertNotIn("danceiny", text.lower(), path.name)
        for subject in samples():
            delivery = subject["delivery"]
            self.assertTrue(delivery["task"].startswith("SYNTH-"), subject["name"])
            for artifact in delivery["artifacts"]:
                if artifact["kind"] == "report":
                    self.assertTrue(artifact["path"].startswith("reports/SYNTH-"), subject["name"])
                elif artifact["kind"] == "change":
                    self.assertTrue(artifact["base"].startswith("SYNTH-"), subject["name"])
                    self.assertTrue(artifact["head"].startswith("SYNTH-"), subject["name"])
                    self.assertTrue(all(item.startswith("SYNTH-") for item in artifact["paths"]))
                else:
                    self.assertTrue(artifact["from_revision"].startswith("SYNTH-"), subject["name"])
                    self.assertTrue(artifact["to_revision"].startswith("SYNTH-"), subject["name"])
            if subject["facts"]:
                self.assertTrue(subject["facts"]["base"].startswith("SYNTH-"), subject["name"])
                self.assertTrue(subject["facts"]["head"].startswith("SYNTH-"), subject["name"])

    def test_every_sample_names_what_it_is_about(self):
        for subject in samples():
            self.assertTrue(subject["about"], subject["name"])
            self.assertTrue(subject["name"].replace("-", "").isalnum(), subject["name"])

    def test_the_accepted_samples_use_commands_the_policy_allows(self):
        for subject in samples():
            if subject["expect"].get("verdict") != "accept":
                continue
            for artifact in subject["delivery"]["artifacts"]:
                if artifact["kind"] != "report" or "recompute" not in artifact:
                    continue
                command = artifact["recompute"]["command"]
                self.assertIn(command[0], POLICY["recompute"]["programs"], subject["name"])
                self.assertEqual(decide.screen_command(command, artifact["path"], POLICY), [],
                                 subject["name"])

    def test_the_recompute_scripts_print_the_same_bytes_every_time(self):
        for command in (["python3", "-B", "experiments/rec-06/recompute/tally.py",
                         "experiments/rec-06/inputs/deliveries.json"],
                        ["python3", "-B", "experiments/rec-06/recompute/audit.py",
                         "experiments/rec-06/inputs/revision-SYNTH-a1.json"],
                        ["python3", "-B", "experiments/rec-06/recompute/tally.py",
                         "experiments/rec-06/inputs/incidents.json"]):
            outputs = set()
            for seed in ("0", "7"):
                done = subprocess.run(command, cwd=str(REPO), check=True, stdout=subprocess.PIPE,
                                      env=dict(os.environ, PYTHONHASHSEED=seed))
                outputs.add(done.stdout)
            self.assertEqual(len(outputs), 1, command)
            self.assertTrue(outputs.pop().endswith(b"}\n"))


def main():
    loader = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])

    def flatten(suite):
        for item in suite:
            if isinstance(item, unittest.TestSuite):
                yield from flatten(item)
            else:
                yield item

    total = 0
    failed = 0
    groups = {}
    for case_ in flatten(loader):
        groups.setdefault(case_.__class__, []).append(case_)
    for group in groups.values():
        # One suite per class, so that a class fixture runs once for the class.
        result = unittest.TestResult()
        unittest.TestSuite(group).run(result)
        broken = {test.id(): trace for test, trace in result.failures + result.errors}
        skipped = {test.id(): why for test, why in result.skipped}
        for case_ in group:
            name = case_.id().split(".")[-1]
            if case_.id() in skipped:
                print("skip - %s (%s)" % (name, skipped[case_.id()]))
            elif case_.id() in broken:
                total += 1
                failed += 1
                print("not ok - %s\n%s" % (name, broken[case_.id()]))
            else:
                total += 1
                print("ok - %s" % name)
    print("rec06 tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
