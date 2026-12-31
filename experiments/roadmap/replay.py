"""Replay the same wrong API revision through IDV, attention, verifier and transfer."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "idv"))
import pilot


def run(script, *args):
    return json.loads(subprocess.check_output([sys.executable, "-B", script, *args], text=True))


def attention(tmp):
    wrong, fixed = pilot.sample(False), pilot.sample(True)
    manifest = pilot.build_manifest(fixed["task"], fixed["environment"], fixed["targets"], 900)
    pins = tmp / "manifest.json"
    pins.write_text(json.dumps(manifest))
    claim = tmp / "claim.json"
    reminders = []

    def step(sample, now, clock, result, pending):
        claim.write_text(json.dumps(sample))
        row = run(HERE.parent / "att-02/idv_bridge.py", "step", "--claim", claim,
                  "--manifest", pins, "--state", tmp / "state.json",
                  "--now", str(now), "--clock", str(clock))
        reminders.extend(row["reminders"])
        if (row["result"], row["pending"]) != (result, pending):
            raise ValueError(f"unexpected IDV/ATT result at {now}: {row}")

    request = "delivery:" + wrong["task"]
    pending = [[request, 1, ["api", "quote"]]]
    step(wrong, 1000, 10, "fail", pending)
    step(wrong, 1010, 120, "fail", pending)
    # A valid but pre-failure observation cannot resolve the outstanding incident.
    for row in fixed["observations"]:
        row["at"] = 990
    step(fixed, 1020, 240, "pass", pending)
    for row in fixed["observations"]:
        row["at"] = 1100
    step(fixed, 1100, 250, "pass", [])
    if reminders != [[request, 1]]:
        raise ValueError(f"expected one reminder across restarts: {reminders}")
    seen = {row["id"]: row["value"] for row in wrong["observations"]}
    if seen["quote"] != 200 or seen["api"] == manifest["targets"]["api"]:
        raise ValueError("fixture must show a correct price from the wrong API")
    return dict(case_id=wrong["task"], expected=manifest["targets"]["api"],
                observed=seen["api"], quote=seen["quote"], reminders=reminders)


def main():
    with tempfile.TemporaryDirectory() as scratch:
        tmp = Path(scratch)
        case = attention(tmp)
        for stage in ("ver_stage.py", "org_stage.py"):
            path = tmp / "case.json"
            path.write_text(json.dumps(case))
            result = run(HERE / stage, path)
            if any(result.get(k) != v for k, v in case.items()):
                raise ValueError(f"{stage} changed the case")
            case = result
        org = case["org"]
        if (org["wrong_exit"], org["correct_exit"], org["missing_exit"]) != (1, 0, 2):
            raise ValueError("receiver lost the distinction between failure and missing evidence")
        if not org["incompatible_refused"] or not org["default_disabled"]:
            raise ValueError("receiver applied a rule without local consent")
        del case["candidate"]  # the report keeps the digest, not the entire rule set
        print(json.dumps(case, sort_keys=True))


if __name__ == "__main__":
    main()
