"""VER-01 (#157): deterministic synthetic feedback stream with fixed seeds.

Every record is invented, not measured. Random choices come from SHA-256 of the seed and a counter
(`Dice`), so the stream is identical on every Python 3 version. The stream covers the four feedback
kinds (false accept, false reject, missing evidence, requirement change), repeated feedback with the
same item + version + content, unknown costs/escalations/rechecks, and feedback that cannot be
attributed.

`generate(seed)` returns a `ver01.stream/v1` document. Nothing here reads a wall clock, the network
or the real home.
"""
from __future__ import annotations

from datetime import datetime, timedelta, timezone
import hashlib

SCHEMA = "ver01.stream/v1"
VERSIONS = ("rules-v1", "rules-v2", "rules-v3")
BASE_TIME = datetime(2026, 12, 20, 0, 0, 0, tzinfo=timezone.utc)


class Dice(object):
    """Deterministic draws from SHA-256, independent of the Python version."""

    def __init__(self, seed):
        self.seed, self.count = int(seed), 0

    def below(self, bound):
        self.count += 1
        raw = hashlib.sha256(("ver01:%d:%d" % (self.seed, self.count)).encode("utf-8")).digest()
        return int.from_bytes(raw[:8], "big") % bound

    def between(self, low, high):
        return low + self.below(high - low + 1)

    def chance(self, percent):
        return self.below(100) < percent


def _stamp(minute):
    return (BASE_TIME + timedelta(minutes=minute)).strftime("%Y-%m-%dT%H:%M:%SZ")


# One scenario per acceptance item. Each scenario fixes the verifier verdict, whether the delivery
# was actually right (`truth_ok`), the contract version at verdict time and now, the recheck result
# and the feedback (if any). The Dice only fills in cost, escalation and extra duplicates.
#   scenario     -> expected feedback class
#   false_accept -> the verifier passed something wrong (a verifier error)
#   false_reject -> the verifier rejected something right (a verifier error)
#   missing_evidence -> no usable evidence to say either way (not a verifier error)
#   requirement_change -> the requirement changed after the verdict (not a verifier error)
#   clean / unknown -> no feedback class (clean has no feedback; unknown is kept explicit)
ITEM_PLAN = (
    # id,        version,    scenario,           truth_ok, verdict,        contract, recheck
    ("item-001", "rules-v1", "false_accept",     False, "pass",         "c1", "pass"),
    ("item-002", "rules-v1", "false_accept",     False, "pass",         "c1", "fail"),
    ("item-003", "rules-v1", "false_reject",     True,  "fail",         "c1", "pass"),
    ("item-004", "rules-v1", "missing_evidence", None,  "pass",         "c1", None),
    ("item-005", "rules-v1", "requirement_change", False, "pass",       "c1", "pass"),
    ("item-006", "rules-v1", "clean",            True,  "pass",         "c1", "pass"),
    ("item-007", "rules-v2", "false_accept",     False, "pass",         "c1", "pass"),
    ("item-008", "rules-v2", "false_reject",     True,  "fail",         "c1", "fail"),
    ("item-009", "rules-v2", "missing_evidence", None,  "pass",         "c1", None),
    ("item-010", "rules-v2", "missing_evidence", None,  "insufficient", "c1", "insufficient"),
    ("item-011", "rules-v2", "requirement_change", False, "fail",       "c1", "fail"),
    ("item-012", "rules-v2", "clean",            True,  "pass",         "c1", "pass"),
    ("item-013", "rules-v3", "missing_evidence", None,  "insufficient", "c1", "fail"),
    ("item-014", "rules-v3", "requirement_change", False, "pass",       "c1", "pass"),
    ("item-015", "rules-v3", "false_accept",     False, "pass",         "c1", "pass"),
    ("item-016", "rules-v3", "clean",            True,  "pass",         "c1", "pass"),
    ("item-017", "rules-v3", "clean",            True,  "pass",         "c1", None),
    ("item-018", "rules-v3", "missing_evidence", None,  "fail",         "c1", None),
)

# Items whose requirement changed after the verdict (current contract `c2`; verdict saw `c1`).
CHANGED_ITEMS = ("item-005", "item-011", "item-014")
# Items whose verification has no cost record and no escalation answer: kept unknown, never zero.
ALL_UNKNOWN_ITEMS = ("item-017",)

CONTENT = {
    "item-001": "Production incident: the quote API accepted at an old revision returned 180 CNY for two guests while the contract expects 200 CNY.",
    "item-002": "Independent re-verdict on item-002 failed: the quote check is incompatible because the api revision does not match the pinned manifest.",
    "item-003": "User correction: item-003 was rejected for a quote of 180 CNY, but the delivered page shows 200 CNY after the documented cache refresh.",
    "item-004": "Support reports item-004 looks wrong after deploy, but the request log was not retained and the probe reading is unavailable.",
    "item-005": "Requirement changed: the contract for item-005 now expects currency USD; the original CNY quote was correct under contract c1.",
    "item-007": "Customer report: item-007 passed, but production logs show the checkout total is 0 for an empty cart, while the contract expects 200 CNY.",
    "item-008": "Independent re-verdict on item-008 passed: the rejected delivery matches the frozen manifest and returns 200 CNY.",
    "item-009": "Someone believes item-009 was accepted wrongly, but the report has no trace, no screenshot and no reproduction.",
    "item-010": "A user says item-010 delivered the wrong quote, but the verifier abstained because the api observation was missing.",
    "item-011": "Requirement changed: operations now requires the invoice field on every quote; item-011 was judged against contract c1.",
    "item-012": "Not sure what happened on item-012, someone mentioned it in chat and nobody checked.",
    "item-013": "User reports item-013 was never fully observed: the browser probe could not reach the page.",
    "item-014": "Requirement changed: item-014 now has to support two currencies, a condition added after the original pass.",
    "item-015": "Production incident: item-015 was accepted, but the quote service returns the previous day's price after midnight.",
    "item-018": "item-018 was rejected and nobody kept the quote payload, so the claim cannot be checked.",
    "item-999": "Production alert mentions item-999 which is not in the acceptance list.",
    "rules-v0": "Legacy feedback filed against an unknown rule version.",
}

# The feedback skeleton: one entry per unique feedback (item, version, content), before duplicates.
#   direction: what the reporter claims; for an independent verdict it is derived from `reverdict`
#              and the original verdict, so `reported` is omitted there.
FEEDBACK_PLAN = (
    # item,       version,    source,               direction/reverdict, usable evidence kinds, duplicates
    ("item-001", "rules-v1", "production_feedback", "accepted_wrong", ("production_trace",), 1),
    ("item-002", "rules-v1", "independent_verdict", "fail", ("independent_probe",), 0),
    ("item-003", "rules-v1", "user_correction", "rejected_wrong", ("user_report",), 1),
    ("item-004", "rules-v1", "production_feedback", "needs_evidence", (), 0),
    ("item-005", "rules-v1", "user_correction", "accepted_wrong", ("contract_amendment",), 0),
    ("item-007", "rules-v2", "production_feedback", "accepted_wrong", ("production_trace",), 2),
    ("item-008", "rules-v2", "independent_verdict", "pass", ("independent_probe",), 1),
    ("item-009", "rules-v2", "production_feedback", "accepted_wrong", (), 0),
    ("item-010", "rules-v2", "user_correction", "accepted_wrong", ("user_report",), 0),
    ("item-011", "rules-v2", "production_feedback", "requirement_changed", ("contract_amendment",), 0),
    ("item-012", "rules-v2", "user_correction", "unknown", (), 0),
    ("item-013", "rules-v3", "production_feedback", "needs_evidence", (), 1),
    ("item-014", "rules-v3", "user_correction", "requirement_changed", ("contract_amendment",), 1),
    ("item-015", "rules-v3", "production_feedback", "accepted_wrong", ("production_trace",), 0),
    ("item-018", "rules-v3", "production_feedback", "needs_evidence", (), 0),
    ("item-999", "rules-v3", "production_feedback", "accepted_wrong", ("production_trace",), 0),
    ("item-001", "rules-v0", "user_correction", "accepted_wrong", ("user_report",), 0),
)

# item-009's single piece of evidence exists but is not usable (a self-report with no trace).
UNUSABLE_EVIDENCE = {"item-009": ("self_report",)}


def _evidence(evidence_id, kinds, usable=True):
    return [{"evidence_id": evidence_id, "kind": kind, "usable": usable} for kind in kinds]


def _feedback(feedback_id, source, item_id, version, content, direction, evidence, at, as_duplicate=False):
    claim = {}
    if source == "independent_verdict":
        claim["reverdict"] = direction
    elif direction == "unknown":
        claim["reported"] = "unknown"
    else:
        claim["reported"] = direction
    row = {
        "feedback_id": feedback_id,
        "source": source,
        "item_id": item_id,
        "verifier_version": version,
        "at": at,
        "content": content,
        "claim": claim,
        "evidence": evidence,
    }
    if as_duplicate:
        row["duplicate_copy"] = True
    return row


def _verifications(dice):
    verifications = []
    for index, (item_id, version, _scenario, _truth, verdict, contract, recheck) in enumerate(ITEM_PLAN, 1):
        if item_id in ALL_UNKNOWN_ITEMS:
            cost, escalated = None, None
        else:
            tokens = dice.between(1200, 8000)
            usd = round(tokens * dice.between(3, 6) / 10000.0, 4) if dice.chance(85) else None
            human = round(dice.between(2, 25) / 2.0, 1) if dice.chance(85) else None
            cost = {"tokens": tokens, "usd": usd, "human_minutes": human}
            escalated = dice.chance(35) if dice.chance(90) else None
        verifications.append({
            "verification_id": "V-%03d" % index,
            "item_id": item_id,
            "verifier_version": version,
            "verdict": verdict,
            "contract_version": contract,
            "evidence": ["E-%03d-a" % index, "E-%03d-b" % index],
            "cost": cost,
            "escalated": escalated,
            "recheck": recheck,
        })
    return verifications


def _items():
    return [
        {"item_id": item_id, "contract_version": "c2" if item_id in CHANGED_ITEMS else "c1"}
        for item_id, *_rest in ITEM_PLAN
    ]


def _feedbacks(dice):
    minute = 0
    rows = []
    base = []
    counter = 0
    for item_id, version, source, direction, kinds, duplicates in FEEDBACK_PLAN:
        counter += 1
        feedback_id = "F-%03d" % counter
        extra = UNUSABLE_EVIDENCE.get(item_id)
        evidence = _evidence("EV-%03d" % counter, kinds if kinds else extra or (), usable=not extra)
        row = _feedback(feedback_id, source, item_id, version, CONTENT[item_id], direction, evidence, _stamp(minute))
        rows.append(row)
        base.append(row)
        minute += 7
        # Duplicates of the same item + version + content, from the same or another source. The
        # second copy of item-007 is a whitespace/case/punctuation variant to show normalization.
        for copy_index in range(duplicates):
            copy_id = "F-%03d-d%d" % (counter, copy_index + 1)
            copy_source = "user_correction" if copy_index == 0 and source != "user_correction" else source
            content = CONTENT[item_id]
            if item_id == "item-007" and copy_index == 1:
                content = "  customer   report: item-007 passed, but production logs show the checkout total is 0 for an empty cart, while the contract expects 200 cny。 "
            minute += 5
            copy = _feedback(copy_id, copy_source, item_id, version, content, direction, evidence, _stamp(minute), as_duplicate=True)
            rows.append(copy)
    # Seeded extra duplicates: 1 or 2 copies of an existing feedback, to show the seed moves the raw
    # count while the deduped count does not move.
    for extra_index in range(dice.between(1, 2)):
        picked = base[dice.below(len(base))]
        minute += 5
        rows.append(_feedback(
            "F-X%02d" % (extra_index + 1), picked["source"], picked["item_id"], picked["verifier_version"],
            picked["content"], picked["claim"].get("reported") or picked["claim"].get("reverdict"),
            picked["evidence"], _stamp(minute), as_duplicate=True,
        ))
    rows.sort(key=lambda row: (row["at"], row["feedback_id"]))
    return rows


def generate(seed):
    """The deterministic synthetic stream for one fixed seed."""
    dice = Dice(seed)
    return {
        "schema": SCHEMA,
        "seed": int(seed),
        "versions": list(VERSIONS),
        "items": _items(),
        "verifications": _verifications(dice),
        "feedbacks": _feedbacks(dice),
    }
