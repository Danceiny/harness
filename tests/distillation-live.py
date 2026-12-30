#!/usr/bin/env python3
"""Exercise real Claude Code input hooks with synthetic text and a loopback-only model on macOS."""
import argparse
import hashlib
import http.server
import json
import os
from pathlib import Path
import runpy
import shlex
import subprocess
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
HOST = runpy.run_path(str(ROOT / "tests/followup-live.py"))
BINARY = HOST["BINARY"]


def private(path, value):
    path.write_bytes(json.dumps(value).encode())
    path.chmod(0o600)


def interval(hits, total):
    """Wilson score interval. A slice with no positives has no recall estimate."""
    if not total:
        return {"hits": hits, "total": 0, "estimate": None, "interval95": None}
    p = hits / total
    z = 1.96
    scale = 1 + z * z / total
    center = (p + z * z / (2 * total)) / scale
    width = z * ((p * (1 - p) + z * z / (4 * total)) / total) ** 0.5 / scale
    return {"hits": hits, "total": total, "estimate": p,
            "interval95": [round(max(0, center - width), 4), round(min(1, center + width), 4)]}


def quality(read):
    # The labels are fixed before calling the binary. No annotations are
    # sent into the archive. Offsets, not normalized strings, are compared.
    cases = [
        ("zh", "prompt", "为什么只查第二次？", ["为什么只查第二次？"]),
        ("zh", "prompt", "确定吗？ 确定吗？", ["确定吗？", "确定吗？"]),
        ("zh", "prompt", "这只能说明第二次成功。", ["这只能说明第二次成功。"]),
        ("zh", "prompt", "第一项呢", ["第一项呢"]),
        ("zh", "prompt", "📝" + "原" * 4100 + "。\n  还有遗漏吗？", ["还有遗漏吗？"]),
        ("zh", "prompt", "对方说「确定吗？」", []),
        ("zh", "prompt", "请继续。", []),
        ("zh", "question", "你希望如何处理？", []),
        ("zh", "selection", "只查第二次？", []),
        ("zh", "free_text", "那第一次呢？", ["那第一次呢？"]),
        ("en", "prompt", "Why only B?\nWhat about A?", ["Why only B?", "What about A?"]),
        ("en", "prompt", "That only shows B succeeded.", ["That only shows B succeeded."]),
        ("en", "prompt", "Check the receipt.", []),
        ("en", "prompt", "> Can we close?\nWhy?", ["Why?"]),
        ("en", "prompt", "```\nreturn ok ? a : b;\n```", []),
        ("en", "answer", "Could you confirm?", []),
        ("en", "selection", "Why not?", []),
        ("en", "free_text", "Where is A?", ["Where is A?"]),
    ]
    for i, (_, kind, body, _) in enumerate(cases):
        actor = {"question": "assistant", "answer": "assistant", "selection": "selection"}.get(kind, "user")
        read("ingest", event=dict(message_id=str(i), root=f"sample-{i}", decision="audit",
             revision="1", kind=kind, actor=actor, body=body, source_seq=i, observed_at=100))
    rows = read("snapshot", decision="audit", cutoff=100)["events"]
    assert len(rows) == len(cases)
    counts = {}
    differences = []
    for row in rows:
        index = int(row["message_id"])
        lang, kind, body, labels = cases[index]
        assert row["body"] == body
        raw = body.encode()
        wanted = set()
        end = 0
        for label in labels:
            start = raw.index(label.encode(), end)
            end = start + len(label.encode())
            wanted.add((start, end))
        got = {(q["start_byte"], q["end_byte"]) for q in row["questions"]}
        assert len(got) == len(row["questions"])
        if got != wanted:
            differences.append(index)
        for group in ("all", lang, "long" if len(body) > 4000 else "short",
                      "punctuated" if "?" in body or "？" in body else "unpunctuated",
                      "structured" if kind in ("question", "selection", "free_text") else "ordinary"):
            c = counts.setdefault(group, [0, 0, 0])
            c[0] += len(got & wanted)
            c[1] += len(got)
            c[2] += len(wanted)
    report = {key: dict(precision=interval(hit, n), recall=interval(hit, gold))
              for key, (hit, n, gold) in counts.items()}
    print(json.dumps(dict(synthetic=True, cases=len(cases), slices=report, differences=differences)))
    assert not differences, differences



def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--quality", action="store_true", help="run only the synthetic labeled corpus")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="question-live-") as temp:
        base = Path(temp).resolve()
        repo = base / "project"
        machine = base / "machine"
        local = machine / "engineers/default/distillation"
        vault = base / "vault"
        settings = base / ".claude"
        for path in (repo / ".harness", local, vault, settings):
            path.mkdir(mode=0o700, parents=True)
        (repo / ".harness/project.toml").write_text('[project]\nid="demo"\nname="demo"\n')
        env = dict(HOME=str(base), PATH=os.environ["PATH"], TMPDIR=str(base),
                   HARNESS_HOME=str(machine), HARNESS_UPDATE="off",
                   CLAUDE_CONFIG_DIR=str(settings), CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1",
                   ANTHROPIC_API_KEY="fake", DISABLE_AUTOUPDATER="1", DISABLE_TELEMETRY="1",
                   GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1", NO_PROXY="127.0.0.1")
        expires = int(time.time()) + 1800
        config = dict(org="org", project="demo", checkout=str(repo), host="claude", auto_tick=True,
                      principal="test", device="fixture", revision="1", expires_at=expires,
                      vault=str(vault), capture=["prompt", "answer", "question", "selection", "free_text"])
        private(local / "client.json", config)
        key = hashlib.sha256((local / "client.json").read_bytes()).hexdigest()
        private(vault / "withdrawn.json", [])
        private(vault / "access.json", dict(org="org", project="demo", revision="1",
                expires_at=expires, grants={key: dict(roles=["upload", "review", "import"])}))
        post = json.loads((ROOT / "hooks/hooks.json").read_text())["hooks"]["PostToolUse"]
        assert {"AskUserQuestion", "AskQuestion"} <= set(post[0]["matcher"].split("|"))
        post[0]["hooks"][0]["command"] = shlex.join([str(BINARY), "hook", "post-tool", "--agent", "claude"])
        hooks = {"PostToolUse": post}
        env["PATH"] = os.pathsep.join([str(BINARY.parent), env["PATH"]])
        for native, kind in (("UserPromptSubmit", "prompt"), ("Stop", "stop")):
            cmd = shlex.join([str(BINARY), "hook", kind, "--agent", "claude"])
            hooks[native] = [dict(hooks=[dict(type="command", command=cmd, timeout=120)])]
        private(settings / "settings.json", dict(hooks=hooks))

        def read(op, **kwargs):
            result = subprocess.run([str(BINARY), "distill"], env=env, cwd=repo, check=True,
                                    text=True, input=json.dumps(dict(op=op, **kwargs)), stdout=subprocess.PIPE)
            return json.loads(result.stdout)

        if args.quality:
            return quality(read)
        prompts = ["确定吗？", "第二项呢？\n怎么确认没有遗漏？"]
        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), HOST["Model"]) as server:
            server.sizes = []
            threading.Thread(target=server.serve_forever, daemon=True).start()
            client = HOST["Client"]("claude", repo, env, server.server_port)
            try:
                client.start()
                replies = [client.answer(prompt) for prompt in prompts]
            finally:
                client.close()
                server.shutdown()
        assert len(server.sizes) >= 2
        deadline = time.monotonic() + 60
        while list(local.glob("pending-*.json")) and time.monotonic() < deadline:
            time.sleep(0.2)
        assert not list(local.glob("pending-*.json")), "unacknowledged deliveries"
        decisions = read("decisions")["decisions"]
        assert len(decisions) == 1, f"expected one test session, saw {len(decisions)}"
        snapshot = read("snapshot", decision=decisions[0], cutoff=int(time.time()))
        rows = snapshot["events"]
        actual = [(r["actor"], r["body"]) for r in rows]
        expected = [pair for p, a in zip(prompts, replies) for pair in (("user", p), ("assistant", a))]
        assert actual == expected, [(r["kind"], r["stable"], len(r["body"])) for r in rows]
        assert [len(row["questions"]) for row in rows] == [1, 0, 2, 0]
        assert rows[0]["visible_refs"] == []
        assert rows[2]["visible_refs"] == [row["key"] for row in rows[:2]]
        assert all(row["session"] == client.sid for row in rows)
        for i in (0, 2):
            as_of = read("snapshot", decision=decisions[0], through=rows[i]["key"], cutoff=int(time.time()))
            assert [e["key"] for e in as_of["events"]] == [e["key"] for e in rows[:i+1]]
        print(json.dumps(dict(host="claude", model="scripted", matched=len(rows), expected=len(expected),
                              questions=3, stable=snapshot["exact_messages"], gaps=snapshot["gaps"])))


if __name__ == "__main__":
    main()
