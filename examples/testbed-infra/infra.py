#!/usr/bin/env python3
"""Read a scoped inventory from a trusted local adapter. No write operations."""
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

# Each public alias has exactly one authority and one disclosure policy.
POLICY = {
    "code.workload": ("runtime", ("current", "mixed", "old")),
    "route.origin": ("gateway", ("primary", "secondary", "split")),
    "config.flag": ("consumer", ("on", "off")),
    "data.replica_lag_s": ("database", 86400),
    "data.queue_depth": ("broker", 10**12),
    "data.restore": ("backup", ("verified", "failed", "untested")),
    "identity.binding": ("iam", ("scoped", "shared", "denied")),
    "client.device": ("fleet", ("current", "old", "offline")),
    "ext.endpoint": ("egress", ("sandbox", "live", "blocked")),
    "net.dns": ("resolver", ("primary", "secondary", "mixed")),
    "net.tls": ("probe", ("valid", "expired", "untrusted")),
    "time.skew_ms": ("clock", 86400000),
    "traffic.secondary_pct": ("mesh", 100),
    "observe.error_ppm": ("metrics", 1000000),
    "observe.service": ("scheduler", ("ready", "rolling", "degraded")),
}
PROFILES = {
    "full": set(POLICY),
    "network": {"net.dns", "net.tls", "route.origin", "traffic.secondary_pct"},
    "state": {"data.replica_lag_s", "data.queue_depth", "data.restore"},
    "runtime": {"code.workload", "config.flag", "observe.service", "observe.error_ppm"},
    "edge": {"client.device", "identity.binding", "ext.endpoint", "time.skew_ms"},
}
MAX_AGE = 60


def failure(code, message):
    return {"ok": False, "code": code, "error": message}


def read(scope, reader, profile, end):
    required = PROFILES[profile]
    facts = {}
    snapshot = None
    for page in range(1, 101):
        remaining = end - time.monotonic()
        if remaining <= 0:
            raise TimeoutError
        query = dict(scope=scope, page=page, profile=profile)
        if reader:
            proc = subprocess.run([reader], input=json.dumps(query).encode(),
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                  timeout=remaining, check=True)
            data = json.loads(proc.stdout)
        else:
            data = json.loads(Path(__file__).with_name("sample.json").read_text())[scope]
            data = dict(data, at=int(time.time()), rows=[r for r in data["rows"] if r["key"] in required])
        if (data["scope"] != scope or type(data["page"]) is not int or data["page"] != page
                or type(data["pages"]) is not int or not page <= data["pages"] <= 100
                or type(data["at"]) is not int or type(data["generation"]) is not int
                or data["generation"] < 0 or not isinstance(data["rows"], list) or not data["rows"]):
            raise ValueError
        stamp = (data["generation"], data["pages"], data["at"])
        if snapshot is not None and snapshot != stamp:
            raise ValueError
        snapshot = stamp
        for row in data["rows"]:
            key, value = row["key"], row["value"]
            source, allowed = POLICY[key]
            if key in facts or row["source"] != source:
                raise ValueError
            if isinstance(allowed, int):
                if type(value) is not int or not 0 <= value <= allowed:
                    raise ValueError
            elif value not in allowed:
                raise ValueError
            fact = {"value": str(value)}
            if "revision" in row:
                rev = row["revision"]
                if type(rev) is not int or not 0 <= rev < 2**63:
                    raise ValueError
                fact["version"] = str(rev)
            facts[key] = fact
        if page == data["pages"]:
            if not 0 <= int(time.time()) - data["at"] <= MAX_AGE or facts.keys() != required:
                raise ValueError
            return facts
    raise ValueError


def answer(req):
    op = req.get("op")
    if req.get("v") != 1 or op not in ("discover", "identify", "health"):
        return failure("unsupported", "Only protocol 1 inventory reads")
    reader = os.getenv("INFRA_READER")
    if reader:
        scopes = os.getenv("INFRA_SCOPES", "").split(",")
        if (not Path(reader).is_absolute() or len(set(scopes)) != len(scopes)
                or not all(re.fullmatch(r"scope-[0-9]{2}", s) for s in scopes)):
            return failure("invalid", "Configure an absolute reader and unique scope aliases")
    elif os.getenv("INFRA_DEMO") == "1" and not os.getenv("INFRA_SCOPES"):
        scopes = ["demo-cloud", "demo-site"]
    else:
        return failure("invalid", "Configure a reader or explicitly enable the offline demo")
    profile = os.getenv("INFRA_PROFILE", "full")
    if profile not in PROFILES:
        return failure("invalid", "Unknown inventory profile")
    if op == "discover":
        return dict(ok=True, instances=scopes)
    scope = req.get("instance") or (scopes[0] if len(scopes) == 1 or op == "health" else "")
    if scope not in scopes:
        return failure("refused", "Choose an allowed scope")
    keys = req.get("keys") or []
    if not isinstance(keys, list) or not all(isinstance(k, str) for k in keys):
        return failure("invalid", "Expected a list of keys")
    facts = read(scope, reader, profile, time.monotonic() + min(45, req["deadline_s"]) - 0.5)
    if op == "health":
        return dict(ok=True)
    selected = {k: fact for k, fact in facts.items() if not keys or any(
        k == pat or (pat.endswith(".*") and k.startswith(pat[:-1])) for pat in keys)}
    if any(not any(k == pat or (pat.endswith(".*") and k.startswith(pat[:-1]))
                   for k in selected) for pat in keys):
        return failure("not_found", "Requested fact not available")
    return dict(ok=True, instances=[scope], facts=selected)


if __name__ == "__main__":
    try:
        reply = answer(json.load(sys.stdin))
    except (OSError, ValueError, KeyError, TypeError, AttributeError, subprocess.SubprocessError):
        reply = failure("unavailable", "Missing, stale or inconsistent infrastructure evidence")
    print(json.dumps(reply))
