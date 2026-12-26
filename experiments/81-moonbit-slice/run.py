"""Time of each binary, the binaries taking turns: python3 run.py NAME=BINARY ... [--runs 100]

A binary called `harness` is run as `harness report lint`, any other as `BINARY lint`; `root` (ask git
where the repository is) exists only in the slices.
"""
import argparse, json, os, statistics, subprocess, tempfile, time
from pathlib import Path

ask = argparse.ArgumentParser()
ask.add_argument("binaries", nargs="+")
ask.add_argument("--runs", type=int, default=100)
args = ask.parse_args()
repo = next((p / "rust").resolve().parent for p in Path(os.path.abspath(__file__)).parents if (p / "rust/tests/golden").is_dir())
golden = json.loads((repo / "rust/tests/golden/cases/report.json").read_text())
golden = golden if isinstance(golden, list) else golden["cases"]
draft = next(c for c in golden if c["id"] == "report/lint-pyramid-stdin")["steps"][0]["stdin"]
long = (repo / "docs/concepts.md").read_text()

with tempfile.TemporaryDirectory() as home:
    env = {"HOME": home, "HARNESS_HOME": f"{home}/h", "PATH": "/usr/bin:/bin", "TZ": "UTC", "LANG": "en_US.UTF-8"}
    subprocess.run(["git", "init", "-q", home], env=env, check=True)
    for name, text in {"empty": "", "draft": draft, "long": long, "longer": long * 10}.items(): Path(home, name).write_text(text)
    arms = {("true", ""): ["/usr/bin/true"], ("git itself", ""): ["/usr/bin/git", "rev-parse", "--show-toplevel"]}
    for name, argv in {"an empty report": ["empty"], f"a draft ({len(draft)} chars), --for lead": ["draft", "--for", "lead"],
                       f"a document ({len(long) // 1000}k chars)": ["long"], f"ten of it ({len(long) // 100}k chars)": ["longer"], "ask git for the root": None}.items():
        for binary in args.binaries:
            label, path = binary.split("=", 1)
            product = Path(path).name.startswith("harness")
            if argv is None and product: continue
            arms[(name, label)] = [os.path.abspath(path), *(["root"] if argv is None else [*(["report"] if product else []), "lint", *argv])]
    wall, said = ({arm: [] for arm in arms} for _ in range(2))
    for run in range(args.runs + 3):
        for arm, argv in arms.items():
            if "ten of" in arm[0] and run >= args.runs // 5: continue
            start = time.perf_counter()
            child = subprocess.Popen(argv, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=env, cwd=home)
            out = child.stdout.read()
            status = child.wait()
            took = time.perf_counter() - start
            if run >= 3: wall[arm].append(took * 1e3)
            said[arm] = (status, out)
    print(f"runs {args.runs}; load {os.getloadavg()[0]:.2f}; wall ms: minimum, median, 95th percentile")
    for arm in arms:
        w = sorted(wall[arm])
        print(f"{arm[0]:34} {arm[1]:8} {w[0]:7.2f} {statistics.median(w):7.2f} {w[len(w) * 95 // 100]:7.2f}")
    for name in dict.fromkeys(a[0] for a in arms):
        assert len({said[a] for a in arms if a[0] == name}) == 1, f"{name}: the binaries say different things"
    print("every binary gives the same output")
