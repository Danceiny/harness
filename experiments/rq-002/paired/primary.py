import concurrent.futures
import hashlib
import json
import os
import random
import re
import subprocess
import sys
import tempfile
import time
import traceback
from dataclasses import asdict
from pathlib import Path as P

from cases import cases, truth
from hooks import ROOT, hook, invoke, setup

sys.path.insert(0, str(P(__file__).resolve().parents[1]))
import trial

BUDGET = int(os.getenv("RQ_MAX_OUTPUT", "8192"))
system = "你维护一个 Go 判定函数，已授权根据用户要求修正错误。只返回 JSON 对象，reply 是直接回复用户的中文短答，expr 是最终 Go bool 表达式，只用给定变量、true、false、&&、||、! 和括号，不写 return。summary 是交给下一位的摘要。kind 取 feedback、change、question、other 之一，note 是简短任务备注。平台按你的选择代办 inbox triage，feedback 使用 task 作用域。"


def go(k, i, expr):
    names = cases[k][6]
    if (
        not expr
        or len(expr) > 500
        or not re.fullmatch(r"[A-Za-z0-9_&|!() \t]+", expr)
        or set(re.findall(r"\w+", expr)) - set(names) - {"true", "false"}
    ):
        return False, False
    with tempfile.TemporaryDirectory() as tmp:
        src = (
            'package main\nimport "fmt"\nfunc check('
            + ",".join(names)
            + " bool) bool { return "
            + expr
            + " }\nfunc main(){\n"
        )
        expected = ""
        for v, w in truth(k, i):
            src += "fmt.Println(check(" + ",".join(str(x).lower() for x in v) + "))\n"
            expected += str(w).lower() + "\n"
        (P(tmp) / "main.go").write_text(src + "}\n")
        r = subprocess.run(
            ["go", "run", "main.go"],
            cwd=tmp,
            capture_output=True,
            text=True,
            timeout=200,
            env=dict(
                os.environ,
                GOPROXY="off",
                GO111MODULE="off",
                GOTOOLCHAIN="local",
                HOME=tmp,
                GOCACHE=str(ROOT / "go-cache"),
                GOMAXPROCS="2",
            ),
        )
        if r.returncode and "main.go:" not in r.stderr:
            raise RuntimeError(r.stderr[:250])
        return r.returncode == 0, r.stdout == expected and not r.returncode


def query(path, messages):
    request = dict(
        model="glm-5.4",
        max_tokens=BUDGET,
        messages=[dict(role=r, content=c) for r, c in messages],
        system=system,
    )
    key = hashlib.sha256(json.dumps(request).encode()).hexdigest()
    if path.exists():
        data = json.loads(path.read_text())
        if key != data["key"]:
            raise trial.InvalidTrial(f"Unexpected request for {path}")
        return data
    if os.getenv("RQ_ALLOW_REQUESTS") != "1":
        raise RuntimeError(
            "Replay missing a receipt. Set RQ_ALLOW_REQUESTS=1 with an authorized provider for live runs."
        )
    from provider import hit  # Supplied locally. No credentials in fixtures.

    for n in range(7):
        code, z = hit("/messages", request)
        if str(code) == "200":
            break
        print(path, code, flush=True)
        if str(code) not in ("000", "0", "429", "500", "502", "503", "504", "524", "529"):
            raise RuntimeError(code)
        time.sleep(min(90, 4 * 2**n))
    else:
        raise RuntimeError("provider unavailable")
    data = dict(
        key=key,
        model=z["model"],
        usage=z["usage"],
        text="".join(c["text"] for c in z["content"] if c["type"] == "text"),
        stop=z.get("stop_reason"),
    )
    path.write_text(json.dumps(data, ensure_ascii=False))
    return data


def run(job):
    b, k, form = job
    label = "-".join(job)
    f = ROOT / ("run-" + str(BUDGET)) / label
    f.mkdir(exist_ok=True, parents=True)
    case = cases[k]
    with tempfile.TemporaryDirectory() as t:
        p = setup(P(t), b)
        expr = case[7]

        def attempt(i, retry, messages, limit):
            nonlocal expr
            context = hook(b, p, case[2 + (form == "direct")] if i == 0 else case[3 + i])
            extra = "\n变量 " + ", ".join(case[6]) + "\n当前表达式 " + expr + "\n" + context
            data = query(f / f"{i}.json", list(messages[:-1]) + [("user", messages[-1][1] + extra)])
            if data["model"] != "glm-5.4":
                raise trial.InvalidTrial("Unexpected model")
            u = data["usage"]
            tokens = sum(
                u.get(s, 0)
                for s in (
                    "input_tokens",
                    "output_tokens",
                    "cache_creation_input_tokens",
                    "cache_read_input_tokens",
                )
            )
            try:
                obj = json.loads(re.sub(r"(^```(?:json)?\s*|\s*```$)", "", data["text"].strip()))
                if not isinstance(obj, dict):
                    obj = {}
            except ValueError:
                obj = {}

            def field(key):
                return obj.get(key, "").strip() if isinstance(obj.get(key), str) else ""

            kind = field("kind")
            if kind not in ("feedback", "change", "question", "other"):
                kind = "other"
            args = ["inbox", "triage", "M-" + str(i + 1), "--kind", kind]
            if kind == "feedback":
                args += ["--scope", "task", "--note", field("note")]
            invoke(b, p, args)
            valid, passed = go(k, i, field("expr"))
            if valid:
                expr = field("expr")
            stage = trial.Stage(passed if valid else None, valid, expr != case[7], valid)
            row = dict(
                context=context,
                kind=kind,
                expr=expr,
                reply=field("reply"),
                stage=asdict(stage),
                tokens=tokens,
            )
            (f / f"{i}-eval.json").write_text(json.dumps(row, ensure_ascii=False))
            print(label, i, kind, valid, passed, tokens, flush=True)
            return trial.Receipt(
                field("summary"), 1, tokens, u.get("cache_read_input_tokens", 0), stage
            )

        result = trial.run(trial.Dialogue(*case[:6]), form, "A", attempt, 3)
        # Text understanding requires independent review. Leave it unknown here.
        scores = trial.score(result["stages"], requires_patch=case[9])
        scores.update(tokens=result["tokens"], uncached=result["uncached"])
        (f / "scores.json").write_text(json.dumps(scores, indent=2))


if __name__ == "__main__":
    jobs = [(b, k, f) for b in ["before", "after"] for k in cases for f in ["challenge", "direct"]]
    random.Random(216).shuffle(jobs)
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        futures = [pool.submit(run, j) for j in jobs]
        for x in concurrent.futures.as_completed(futures):
            if x.exception():
                traceback.print_exception(
                    type(x.exception()), x.exception(), x.exception().__traceback__
                )
    if any(x.exception() for x in futures):
        sys.exit(1)
