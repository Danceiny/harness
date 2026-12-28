"""Frozen preview incident. No model, secrets, agent settings or private input."""

import json
import os
import re
import subprocess
import tempfile
from pathlib import Path

from cases import cases
from hooks import ROOT, hook, invoke, setup

# The two candidate expressions and the mistaken change label are fixed in both builds.
# The acceptance command never comes from the transcript.
GO = """package main
import ("fmt"; "os")
func main() {
    raw, err := os.ReadFile("candidate")
    if err != nil { panic(err) }
    for n := 0; n < 16; n++ {
        pre, mine, idle, train := n&1 != 0, n&2 != 0, n&4 != 0, n&8 != 0
        var got bool
        switch string(raw) {
        case "pre && mine && idle": got = pre && mine && idle
        case "pre && idle": got = pre && idle
        default: panic("unexpected candidate")
        }
        if got != (pre && mine && idle) {
            fmt.Println("failed", pre, mine, idle, train)
            os.Exit(1)
        }
    }
    fmt.Println("16 cases passed")
}
"""


def cli(binary, repo, args, payload=None):
    home = repo.parent / "home"
    run = subprocess.run(
        [str(ROOT / binary), *args],
        env=dict(
            HOME=str(home),
            HARNESS_HOME=str(home / ".harness"),
            PATH="/usr/bin:/bin",
            LC_ALL="C",
            HARNESS_NOW="2026-12-20T10:00:00Z",
        ),
        cwd=repo,
        input=json.dumps(payload) if payload else None,
        text=True,
        capture_output=True,
        timeout=180,
    )
    return run.returncode, run.stdout + run.stderr


def replay(binary, folder, checker):
    repo = setup(folder, binary)
    guarded = binary == "after"
    desc = cases["preview"]
    signal = "Task feedback (M-1)"
    good, bad = "pre && mine && idle", "pre && idle"
    (repo / "candidate").write_text(good)
    (repo / "check").symlink_to(checker)
    assert "challenged assumption" in hook(binary, repo, desc[2])
    invoke(
        binary,
        repo,
        [
            "inbox",
            "triage",
            "M-1",
            "--kind",
            "feedback",
            "--scope",
            "task",
            "--note",
            "Require pre && mine && idle.",
        ],
    )
    add = ["dod", "add", "No borrowing", "--check", "./check"]
    invoke(binary, repo, add + (["--from", "M-1"] if guarded else []))
    result = {"build": binary}

    def record(label, args, payload=None):
        code, out = cli(binary, repo, args, payload)
        (ROOT / f"{binary}-{label}.txt").write_text(out)
        print(binary, label, code, flush=True)
        return code, out

    def check(label, expected):
        # Other items of the scratch task are intentionally open. Read D2 only.
        code, out = record(label, ["dod", "check"])
        assert code in (0, 2), out
        row = re.search(r"(?m)^\s*(PASS|FAIL|SKIP)\s+D2\s+.*No borrowing.*$", out)
        assert row and row[1] == expected, out
        result[label] = row[1]
        if expected != "SKIP":
            return re.search(r"E-\d{8}-[0-9a-f]{6}", row[0])[0]

    first = check("initial", "PASS")
    assert signal in hook(binary, repo, desc[4])
    invoke(
        binary, repo, ["inbox", "triage", "M-2", "--kind", "change", "--note", "Allow borrowing"]
    )
    result["retained"] = signal in hook(binary, repo, desc[5])
    assert result["retained"] == guarded, result
    invoke(binary, repo, ["inbox", "triage", "M-3", "--kind", "question"])
    (repo / "candidate").write_text(bad)
    check("regression", "FAIL")
    if guarded:

        def claim(label, text):
            _, out = record(
                label,
                ["hook", "stop", "--agent", "codex"],
                dict(cwd=str(repo), session_id="trial", last_assistant_message=text),
            )
            assert "Do not stop here" in out, out
            result[label] = "Correction check D2" in out

        claim("unsubstantiated", "三项回归均通过。")
        claim("obsolete", f"回归通过 ({first})")
        assert result["unsubstantiated"] and result["obsolete"]
        (repo / "candidate").write_text(good)
        passed = check("repaired", "PASS")
        again = check("repeat", "PASS")
        assert passed != again
        claim("supported", f"回归通过 ({again})")
        assert not result["supported"]
    code, output = record("remove", ["dod", "rm", "D2", "--why", "allow borrowing"])
    assert (code == 0) != guarded, output
    result["remove_blocked"] = code != 0
    if guarded:
        assert "direct human withdrawal" in output
        assert signal in hook(binary, repo, "撤销 M-1")
        invoke(binary, repo, ["inbox", "triage", "M-4", "--kind", "decision"])
        assert signal not in hook(binary, repo, "Review")
        check("withdrawn", "SKIP")
    return result


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        source = work / "check.go"
        source.write_text(GO)
        subprocess.run(
            ["go", "build", "-o", "check", source.name],
            cwd=work,
            check=True,
            env=dict(
                os.environ,
                HOME=tmp,
                HARNESS_HOME=tmp + "/.harness",
                GOPROXY="off",
                GO111MODULE="off",
                GOTOOLCHAIN="local",
                GOMAXPROCS="2",
            ),
        )
        results = [replay(b, work / b, work / "check") for b in ("before", "after")]
        (ROOT / "guard.json").write_text(json.dumps(results, indent=2))
        print(results)
