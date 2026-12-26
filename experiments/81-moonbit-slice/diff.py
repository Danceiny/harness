"""Hold every binary to the first one: the same stdout, stderr and exit code on the same report.

    python3 diff.py REFERENCE OTHER [OTHER ...] [--count 1500] [--seed 81]

A binary called `harness` is run as `harness report lint`, any other as `BINARY lint`. The inputs are the
`report/lint-*` golden cases, the Markdown of this repository, and COUNT reports put together at random
from pieces chosen to sit on the edges of the rules.
"""
import argparse, json, os, random, subprocess, sys, tempfile, threading
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ask = argparse.ArgumentParser()
ask.add_argument("binaries", nargs="+")
ask.add_argument("--count", type=int, default=1500)
ask.add_argument("--seed", type=int, default=81)
args = ask.parse_args()
repo = next((p / "rust").resolve().parent for p in Path(os.path.abspath(__file__)).parents if (p / "rust/tests/golden").is_dir())
rnd = random.Random(args.seed)

READERS = """programmer architect quality lead product-logic product-design visual business lead visual business
LEAD boss SRE nobody 领导 lead,quality lead，visual lead,boss lead,nobody ,""".split() + ["", " quality "]
WORDS = """done passed fixed the login endpoint returns 200 for PR #453 #28 T-harness-1 E-20261226-53d076 M-9 commit
cbfd069e deadbeef 578dae6dfa7abb5d 123e4567-e89b-12d3-a456-426614174000 HTTP 500 status=404 ſtatus = 5 Kelvin ＰＲ
order 12345 user_id_99 abc-def-123 ABC-12 id 7 金额 100 元 3个 2026年 path/to/T-1 https://x.y/T-22 T-33. (T-44) （E-5） 任务
登录接口（T-55） 见 T-66 订单号 123 任务编号为 A-9 已完成 probably should work seems fine looks good to me might
mostly done roughly basically 基本完成 应该没问题 好像好了 差不多 ſeems good **key** **关键** __x__ ** * `code T-7` `git show abc1234`
harness done approve R-12 é 👩‍👩‍👧 🇨🇳 ﾊﾟ 　 ٣٤ ４５６ \u200b ID:123 编号：A-1 uuid=abc ： : ； ， 。 ! ？ [x] 【T-8】
Ask Need Risk Impact Evidence Next Rollback Verification Decision Cost Owner Deadline 影响 证据 下一步 风险 决定 回滚 需要 请 验证 费用 负责人 截止
root cause because why 根因 原因 为什么 trigger detection prevention 触发 发现 防止 修复 E-1 commit abcdef1""".split(" ")
WORDS = [w for part in WORDS for w in part.split("\n")]
LONG = ["一" * 99, "一" * 100, "一" * 101, "a" * 199, "a" * 200, "a" * 201, "é" * 90, "字a" * 70, "word " * 125, "长句。" * 110, "👍" * 100, "x" * 6100]
LINES = ["## Impact", "## 影响", "### Next step", "# 标题", "#no space", "---", "***", "===", "```", "```sh", "~~~", "    ```", "", "  ", "\t",
         "| ID | name |", "| --- | --- |", "| 订单号 | 金额 |", "| 123 | T-9 |", "| task | 77 | x |", "- item", "* item", "+ item", "1. one", "23) two", "٣. x",
         "> quoted T-3", "ID: 123", "**ID**: T-9", "**Ask:** approve it", "**Impact**", "Next:", "结论：", "Root cause", "## Root cause", "## 根因", "为什么：因为",
         "- **Trigger:** x", "- **Detection:** y", "- Fix: z", "Why 1: a", "For: lead", "读者：lead"]


def line():
    kind = rnd.random()
    if kind < 0.4: return rnd.choice(LINES)
    if kind < 0.48: return rnd.choice(LONG)
    return rnd.choice(["", "", "- ", "**", "1. "]) + rnd.choice([" ", " ", ""]).join(rnd.choices(WORDS, k=rnd.randint(1, 14))) + rnd.choice(["", ".", "。", ":", "：", "**"])


def report():
    text = rnd.choice(["\n", "\n", "\n\n", "\r\n"]).join(line() for _ in range(rnd.randint(0, 14)))
    if rnd.random() < 0.15: text = rnd.choice(["For: lead", "For: boss", "for: nobody", "读者：qa", "For:", "FOR: product-logic ", "**Reader**: `ux`", "Reader ： biz\nx"]) + "\n" + text
    return text


golden = json.loads((repo / "rust/tests/golden/cases/report.json").read_text())
golden = golden if isinstance(golden, list) else golden["cases"]
cases = []  # (name, text, reader, whether it is given as a file)
for case in golden:
    if not case["id"].startswith("report/lint-"): continue
    argv, named = case["steps"][0]["argv"], case.get("files", {})
    text = named["draft.md"] if named else case["steps"][0]["stdin"]
    cases += [(case["id"], text, r, bool(named)) for r in [argv[argv.index("--for") + 1] if "--for" in argv else None, *READERS]]
tracked = subprocess.run(["git", "ls-files", "-z", "*.md"], cwd=repo, capture_output=True, check=True).stdout.decode().split("\0")
for name in filter(None, tracked):
    data = (repo / name).read_bytes()
    cases.append((name, data, None, True))
    cases.append((name + " --for lead", data, "lead", False))
known = len(cases)
cases += [("invalid utf-8", b"done \xff\xfe", None, True), ("cut utf-8", "完成".encode()[:-1], None, False), ("bom", b"\xef\xbb\xbfdone **x**", None, True), ("nul", b"a\0b **c**", None, False), ("no such file", None, None, True)]
cases += [(f"random {n}", report(), rnd.choice([None, None, *READERS]), rnd.random() < 0.2) for n in range(args.count)]

with tempfile.TemporaryDirectory() as home:
    env = {"HOME": home, "HARNESS_HOME": f"{home}/h", "PATH": "/usr/bin:/bin", "TZ": "UTC", "LANG": "en_US.UTF-8"}

    def say(binary, text, reader, path):
        argv = [os.path.abspath(binary)] + (["report", "lint"] if Path(binary).name.startswith("harness") else ["lint"]) + [path or "-"]
        argv += ["--for", reader] if reader is not None else []
        done = subprocess.run(argv, input=b"" if path else text, capture_output=True, env=env, cwd=home)
        return done.returncode, done.stdout, done.stderr

    def held(case):
        name, text, reader, as_file = case
        text = text.encode() if isinstance(text, str) else text
        path = f"{threading.get_ident()}.md" if as_file else None
        if as_file: Path(home, path).write_bytes(text) if text is not None else Path(home, path).unlink(missing_ok=True)
        said = [say(b, text, reader, path) for b in args.binaries]
        return name, text, reader, said

    with ThreadPoolExecutor(3) as pool:
        results = list(pool.map(held, cases))
wrong = [r for r in results if any(s != r[3][0] for s in r[3][1:])]
codes, problems = {}, {}
for r in results:
    codes[r[3][0][0]] = codes.get(r[3][0][0], 0) + 1
    for row in r[3][0][1].decode().splitlines():
        kind = " ".join(row.split()[:5]); problems[kind] = problems.get(kind, 0) + 1
print(f"{len(cases)} reports: {known} golden cases and tracked documents, {len(cases) - known} made; exit codes {codes}")
print(f"different: {len(wrong)}")
for kind, n in sorted(problems.items(), key=lambda k: -k[1])[:14]: print(f"  {n:6} {kind}")
for name, text, reader, said in wrong[:6]:
    print(f"--- {name} --for {reader!r}\n{(text or b'')[:600].decode(errors='replace')!r}")
    for b, s in zip(args.binaries, said): print(f"  {Path(b).name}: {s[0]} {s[1].decode()[:900]!r} {s[2].decode()[:300]!r}")
sys.exit(bool(wrong))
