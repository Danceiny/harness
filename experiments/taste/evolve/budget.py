"""Budgets per RSI-003 (#17) for Taste RSI T13.

Hard caps per round: max_tokens_total, max_cost_usd, max_model_calls, max_human_minutes,
max_network_calls. Every simulated call reserves before dispatch and settles after; unused
reservation is released. Parallel-safe (reserve first, settle actual), dedupe on retry and
duplicate events, split accounting main 50% / explore 10% / reserve 40%, unknown consumption
listed separately and never filled as zero, cost per effective delivery and zero-delivery case.
Offline: all model calls are deterministic simulated stubs with a declared price table;
real_model_calls is always 0 and real_cost_usd is always 0.0.
"""

import copy
import math

from .common import canonical_sha256, is_unknown, refuse, unknown

CAP_FIELDS = ("max_tokens_total", "max_cost_usd", "max_model_calls", "max_human_minutes", "max_network_calls")
ACTUAL_FIELDS = ("tokens", "cost_usd", "model_calls", "human_minutes", "network_calls")
DEFAULT_SPLIT = {"main": 0.5, "explore": 0.1, "reserve": 0.4}
DEFAULT_PRICE = {"model": "stub-model-v1", "usd_per_1k_tokens": 0.006, "simulated": True}


def validate_caps(caps):
    for field in CAP_FIELDS:
        if field not in caps:
            refuse("invalid_caps", "missing %s" % field)
        value = caps[field]
        if not isinstance(value, (int, float)) or isinstance(value, bool) or value < 0:
            refuse("invalid_caps", "%s must be a non-negative number" % field)
    if caps["max_network_calls"] != 0:
        refuse("network_not_allowed", "offline rounds require max_network_calls == 0")
    return True


def validate_split(split):
    if abs(sum(split.values()) - 1.0) > 1e-9:
        refuse("invalid_split", "split must sum to 1.0")
    for line in ("main", "explore", "reserve"):
        if line not in split or split[line] < 0:
            refuse("invalid_split", "split needs non-negative main/explore/reserve")
    return True


def simulate_usage(prompt_tokens, output_tokens, price=None):
    """Deterministic simulated call usage from declared sizes (not a measured bill)."""
    price = price or DEFAULT_PRICE
    tokens = int(prompt_tokens) + int(output_tokens)
    cost = round(tokens / 1000.0 * float(price["usd_per_1k_tokens"]), 6)
    return {"tokens": tokens, "cost_usd": cost, "model_calls": 1, "human_minutes": 0.0,
            "network_calls": 0, "simulated": True, "real_model_calls": 0, "real_cost_usd": 0.0}


def estimate_tokens(prompt_text_len, output_text_len, retrieved_items=0):
    """Declared estimation rule: ceil(prompt bytes/4) + 80*retrieved + ceil(output bytes/4)."""
    return int(math.ceil(prompt_text_len / 4.0)) + 80 * int(retrieved_items) + int(math.ceil(output_text_len / 4.0))


class BudgetLedger:
    """Reserve/settle ledger with hard caps, split lines, dedupe and unknown tracking."""

    def __init__(self, caps, split=None, price=None):
        validate_caps(caps)
        self.caps = dict(caps)
        self.split = dict(split or DEFAULT_SPLIT)
        validate_split(self.split)
        self.price = dict(price or DEFAULT_PRICE)
        self.reservations = {}   # key -> {line, estimate, attempts_seen, finalized, seq}
        self.events_seen = []    # ordered event ids (dedupe)
        self.spent = {line: self._zero() for line in ("main", "explore", "reserve")}
        self.reserved = {line: self._zero() for line in ("main", "explore", "reserve")}
        self.unknown = []        # [{key, field, reason, charged_estimate}]
        self.settled = []        # [{key, line, actual, effective, attempts}]
        self.seq = 0
        self.real_model_calls = 0
        self.real_cost_usd = 0.0
        self.orphaned = []

    def _zero(self):
        return {"tokens": 0.0, "cost_usd": 0.0, "model_calls": 0.0, "human_minutes": 0.0, "network_calls": 0.0}

    # -- caps per line -------------------------------------------------------------------
    def allocation(self, line=None):
        if line is not None:
            return {cap: round(self.caps[cap] * self.split[line], 6) for cap in CAP_FIELDS}
        return {ln: {cap: round(self.caps[cap] * self.split[ln], 6) for cap in CAP_FIELDS} for ln in ("main", "explore", "reserve")}

    @staticmethod
    def _cap_name(field):
        return {"tokens": "max_tokens_total", "cost_usd": "max_cost_usd", "model_calls": "max_model_calls",
                "human_minutes": "max_human_minutes", "network_calls": "max_network_calls"}[field]

    def available(self, line):
        alloc = self.allocation(line)
        out = {}
        for field in ACTUAL_FIELDS:
            out[field] = round(alloc[self._cap_name(field)] - self.spent[line][field] - self.reserved[line][field], 6)
        return out

    # -- reserve ---------------------------------------------------------------------------
    def reserve(self, key, line, estimate, allow_reserve=False):
        if line not in ("main", "explore", "reserve"):
            refuse("invalid_line", "unknown line %r" % line)
        if line == "reserve" and not allow_reserve:
            refuse("reserve_line_requires_approval", "the 40% reserve line is not dispatched without explicit approval")
        if key in self.reservations:
            existing = self.reservations[key]
            if existing["finalized"]:
                refuse("already_settled", "key %s already settled" % key)
            return {"status": "already_reserved", "key": key, "line": existing["line"], "estimate": dict(existing["estimate"])}
        if not isinstance(estimate, dict):
            refuse("invalid_estimate", "estimate must be a dict")
        for field in ("tokens", "cost_usd", "model_calls"):
            value = estimate.get(field)
            if value is None or is_unknown(value) or not isinstance(value, (int, float)) or isinstance(value, bool):
                refuse("usage_unknown", "reserve %s: %s estimate is unknown; unknown is never filled as zero" % (key, field))
            if value < 0:
                refuse("invalid_estimate", "reserve %s: negative %s" % (key, field))
        full_est = {f: float(estimate.get(f, 0.0)) for f in ACTUAL_FIELDS}
        avail = self.available(line)
        for field in ACTUAL_FIELDS:
            if full_est[field] > avail[field] + 1e-9:
                refuse("insufficient_budget", "reserve %s on %s: needs %s=%.6f, available %.6f"
                       % (key, line, field, full_est[field], avail[field]))
        self.seq += 1
        self.reservations[key] = {"line": line, "estimate": full_est, "attempts_seen": [],
                                  "accumulated": self._zero(), "finalized": False, "seq": self.seq}
        for field in ACTUAL_FIELDS:
            self.reserved[line][field] += full_est[field]
        return {"status": "reserved", "key": key, "line": line, "estimate": full_est}

    # -- settle ----------------------------------------------------------------------------
    def settle(self, key, actual, event_id=None, final=True):
        if event_id is not None:
            if event_id in self.events_seen:
                return {"status": "duplicate_ignored", "key": key, "event_id": event_id}
            self.events_seen.append(event_id)
        if key not in self.reservations:
            refuse("not_reserved", "settle %s without a prior reservation" % key)
        res = self.reservations[key]
        line = res["line"]
        if res["finalized"]:
            if event_id is not None:
                return {"status": "duplicate_ignored", "key": key, "event_id": event_id}
            refuse("already_settled", "key %s already settled" % key)
        attempt = int(actual.get("attempt", 1)) if isinstance(actual, dict) else 1
        if attempt in res["attempts_seen"]:
            return {"status": "duplicate_ignored", "key": key, "attempt": attempt}
        if not isinstance(actual, dict):
            refuse("invalid_actual", "actual must be a dict")
        effective = {}
        for field in ACTUAL_FIELDS:
            value = actual.get(field, 0.0)
            if is_unknown(value):
                reason = value["unknown"]
                self.unknown.append({"key": key, "field": field, "reason": reason,
                                     "charged_estimate": res["estimate"][field], "filled_zero": False})
                # Never zero: charge the reservation estimate for an unknown component.
                effective[field] = res["estimate"][field]
            elif value is None or not isinstance(value, (int, float)) or isinstance(value, bool):
                refuse("invalid_actual", "settle %s: %s must be a number or {unknown: reason}" % (key, field))
            else:
                if value < 0:
                    refuse("invalid_actual", "settle %s: negative %s" % (key, field))
                effective[field] = float(value)
        if effective["network_calls"] != 0:
            refuse("network_not_allowed", "offline round made %s network calls" % effective["network_calls"])
        res["attempts_seen"].append(attempt)
        first = len(res["attempts_seen"]) == 1
        if first:
            # count the logical model call once; retries add tokens/cost only
            for field in ACTUAL_FIELDS:
                self.spent[line][field] = round(self.spent[line][field] + effective[field], 6)
        else:
            for field in ("tokens", "cost_usd", "human_minutes"):
                self.spent[line][field] = round(self.spent[line][field] + effective[field], 6)
        res.setdefault("accumulated", self._zero())
        for field in ACTUAL_FIELDS:
            res["accumulated"][field] = round(res["accumulated"][field] + effective[field], 6)
        if final:
            for field in ACTUAL_FIELDS:
                self.reserved[line][field] = max(0.0, self.reserved[line][field] - res["estimate"][field])
            res["finalized"] = True
            released = {f: round(res["estimate"][f] - res["accumulated"][f], 6) for f in ACTUAL_FIELDS}
        else:
            released = None
        row = {"key": key, "line": line, "attempt": attempt, "effective": effective, "final": bool(final),
               "released": released, "simulated": True, "real_model_calls": 0}
        self.settled.append(row)
        return {"status": "settled", "key": key, "line": line, "effective": effective, "released": released,
                "attempts": len(res["attempts_seen"])}

    def simulate_call(self, key, line, prompt_text_len, output_text_len, retrieved_items=0, allow_reserve=False):
        """Reserve an estimate, compute deterministic simulated usage, settle it."""
        est_tokens = estimate_tokens(prompt_text_len, output_text_len, retrieved_items)
        est = {"tokens": est_tokens, "cost_usd": round(est_tokens / 1000.0 * float(self.price["usd_per_1k_tokens"]), 6),
               "model_calls": 1, "human_minutes": 0.0, "network_calls": 0}
        self.reserve(key, line, est, allow_reserve=allow_reserve)
        usage = simulate_usage(prompt_text_len + 80 * retrieved_items, output_text_len, self.price)
        return self.settle(key, usage)

    # -- restart safety --------------------------------------------------------------------
    def to_dict(self):
        return copy.deepcopy({
            "caps": self.caps, "split": self.split, "price": self.price,
            "reservations": self.reservations, "events_seen": self.events_seen,
            "spent": self.spent, "reserved": self.reserved, "unknown": self.unknown,
            "settled": self.settled, "seq": self.seq, "real_model_calls": self.real_model_calls,
            "real_cost_usd": self.real_cost_usd, "orphaned": self.orphaned,
        })

    @classmethod
    def from_dict(cls, data):
        ledger = cls(data["caps"], data.get("split"), data.get("price"))
        for key in ("reservations", "events_seen", "spent", "reserved", "unknown", "settled", "orphaned"):
            setattr(ledger, key, copy.deepcopy(data[key]))
        ledger.seq = data.get("seq", 0)
        ledger.real_model_calls = data.get("real_model_calls", 0)
        ledger.real_cost_usd = data.get("real_cost_usd", 0.0)
        return ledger

    def recover(self):
        """After a restart, pending reservations stay reserved (no over-dispatch) and are
        listed; nothing is silently released or filled as zero."""
        pending = sorted(k for k, r in self.reservations.items() if not r["finalized"])
        self.orphaned = sorted(set(self.orphaned) | set(pending))
        return {"pending_reservations": pending, "reserved": copy.deepcopy(self.reserved),
                "available": {ln: self.available(ln) for ln in ("main", "explore", "reserve")}}

    # -- reporting -------------------------------------------------------------------------
    def totals(self):
        total_spent = {f: round(sum(self.spent[ln][f] for ln in self.spent), 6) for f in ACTUAL_FIELDS}
        total_reserved = {f: round(sum(self.reserved[ln][f] for ln in self.reserved), 6) for f in ACTUAL_FIELDS}
        return {
            "schema": "harness.taste.evolve.budget_report/v1",
            "synthetic": True,
            "simulated": True,
            "caps": self.caps,
            "split": self.split,
            "allocation": self.allocation(),
            "per_line": {
                ln: {"spent": {k: round(v, 6) for k, v in self.spent[ln].items()},
                     "reserved_pending": {k: round(v, 6) for k, v in self.reserved[ln].items()},
                     "available": self.available(ln)} for ln in ("main", "explore", "reserve")
            },
            "spent": total_spent,
            "reserved_pending": total_reserved,
            "unknown": list(self.unknown),
            "real_model_calls": self.real_model_calls,
            "real_cost_usd": self.real_cost_usd,
            "model_calls_real": self.real_model_calls,
            "network_calls": 0,
            "reservations": len(self.reservations),
            "settled_events": len(self.settled),
            "orphaned_pending": list(self.orphaned),
        }

    def cost_per_delivery(self, effective_deliveries):
        """USD per effective delivery; zero deliveries -> not_computable (never 0 or infinity)."""
        total_cost = round(sum(self.spent[ln]["cost_usd"] for ln in self.spent), 6)
        total_tokens = sum(self.spent[ln]["tokens"] for ln in self.spent)
        if not effective_deliveries or effective_deliveries <= 0:
            return {"status": "not_computable", "reason": "zero_delivery", "effective_deliveries": 0,
                    "cost_usd": total_cost, "tokens": total_tokens}
        return {"status": "ok", "effective_deliveries": int(effective_deliveries),
                "cost_usd": total_cost, "tokens": total_tokens,
                "usd_per_delivery": round(total_cost / effective_deliveries, 6),
                "tokens_per_delivery": round(total_tokens / float(effective_deliveries), 3)}


def split_settlement(caps, split=None):
    """50/10/40 example settlement: main 50%, explore 10%, reserve 40% of every cap."""
    split = split or DEFAULT_SPLIT
    validate_caps(caps)
    validate_split(split)
    return {ln: {cap: round(caps[cap] * split[ln], 6) for cap in CAP_FIELDS} for ln in ("main", "explore", "reserve")}


def ledger_digest(ledger):
    return canonical_sha256(ledger.to_dict())


def offline_caps(caps):
    return {"max_tokens_total": caps["max_tokens_total"], "max_cost_usd": caps["max_cost_usd"],
            "max_model_calls": caps["max_model_calls"], "max_human_minutes": caps["max_human_minutes"],
            "max_network_calls": 0}


__all__ = [
    "CAP_FIELDS", "ACTUAL_FIELDS", "DEFAULT_SPLIT", "DEFAULT_PRICE", "BudgetLedger",
    "validate_caps", "validate_split", "simulate_usage", "estimate_tokens", "split_settlement",
    "ledger_digest", "offline_caps", "unknown",
]
