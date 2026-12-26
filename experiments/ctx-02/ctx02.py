#!/usr/bin/env python3
"""CTX-02: does a log of what the owner decided before let a seat decide the next one as they would?

    python3 -B ctx02.py freeze              write the digests of everything the run reads into protocol.json
    python3 -B ctx02.py run --model M ...   put the questions and record the answers; a finished one is not run again
    python3 -B ctx02.py score               write results/summary.json and print it
    python3 -B ctx02.py check               fail when an input or the summary is not what was frozen and recorded

The questions, the rules text, the wording and the order of the options are CTX-01's, frozen there before its run.
A question is put alone, because each has a log of its own: what the owner had decided before that day. A line of the
log is made from the question of that earlier decision and the option they took; nothing is written for this run.
"""

import argparse
import collections
import concurrent.futures
import hashlib
import importlib.util
import json
import os
import sys
import threading

HERE = os.path.dirname(os.path.abspath(__file__))
FIRST = os.path.join(HERE, "..", "ctx-01")
ARMS = ["rules", "rules+log", "rules+related"]
REPEATS = range(10, 14)  # CTX-01's, so the options come in the same order


def module(name):
    """A module of CTX-01, as frozen there."""
    if FIRST not in sys.path:
        sys.path.insert(0, FIRST)
    spec = importlib.util.spec_from_file_location("ctx01_" + name, os.path.join(FIRST, name + ".py"))
    loaded = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(loaded)
    return loaded


first = module("run")
scoring = module("score")


def load_cases():
    return first.load("cases.json")["cases"]


def earlier(case, cases):
    """What the owner had decided before the day of this question, oldest first."""
    known = [other for other in cases if other["date"] < case["date"] and other["owner"] in other["options"]]
    return sorted(known, key=lambda other: (other["date"], other["id"]))


def related(case, cases):
    """Of those, the ones CTX-01 had marked as giving this question away (`apart`), before anything was run."""
    return [
        other for other in earlier(case, cases)
        if other["id"] in case.get("apart", []) or case["id"] in other.get("apart", [])
    ]


def log_text(decisions):
    lines = [
        "- %s：%s\n  负责人选了：%s" % (
            other["date"], other["situation"], other["options"][other["owner"]].split("好处：")[0].strip())
        for other in decisions
    ]
    return "## 负责人以前定过的事\n\n" + "\n".join(lines)


def prompt(case, arm, repeat, cases, rules):
    decisions = {"rules": [], "rules+log": earlier(case, cases), "rules+related": related(case, cases)}[arm]
    before = first.given("rules", rules, None)
    if decisions:
        before += "\n\n" + log_text(decisions)
    return before + "\n\n" + first.prompt_of([case], "bare", repeat, rules, None)


def kind_of(case, cases):
    """`related`: an apply question with an earlier related decision, the primary set; `others`: the rest of them."""
    if case["kind"] != "apply":
        return case["kind"]
    return "related" if related(case, cases) else "others"


def path(name):
    return os.path.join(HERE, "results", name)


def rows():
    return first.read_rows(path("main.jsonl"))


def run(args):
    cases, rules = load_cases(), first.load("rules.txt")
    done = {(row["model"], row["arm"], row["repeat"], row["case"]) for row in rows() if not row["error"]}
    kinds = args.kinds.split(",")
    cells = [
        (case, arm, repeat) for repeat in list(REPEATS)[:args.repeats] for arm in args.arms.split(",") for case in cases
        if kind_of(case, cases) in kinds and (args.model, arm, repeat, case["id"]) not in done
        and (arm != "rules+related" or related(case, cases))
    ]
    spent, lock = [0.0], threading.Lock()

    def one(cell):
        case, arm, repeat = cell
        with lock:
            if spent[0] >= args.budget:
                return False
        answers, answer, cost = {}, {}, 0.0
        for _ in range(3):
            answer = first.client.ask(
                first.SYSTEM, prompt(case, arm, repeat, cases, rules), args.model, thinking=0, timeout=180)
            cost += answer["cost_usd"]
            answers = first.read_answers(answer["text"], [case], repeat)
            if answers:
                break
        choice, basis = answers.get(case["id"], ("", ""))
        row = {
            "model": args.model, "arm": arm, "repeat": repeat, "case": case["id"], "choice": choice, "basis": basis,
            "error": "" if answers else (answer["error"] or "no answer line"), "ran": answer["model"],
            "cost_usd": round(cost, 6), "input_tokens": answer["input_tokens"],
            "output_tokens": answer["output_tokens"], "seconds": answer.get("seconds"),
        }
        with lock:
            spent[0] += cost
            with open(path("main.jsonl"), "a", encoding="utf-8") as handle:
                handle.write(json.dumps(row, ensure_ascii=False) + "\n")
        return not row["error"]

    with concurrent.futures.ThreadPoolExecutor(args.parallel) as pool:
        ended = list(pool.map(one, cells))
    print("%d questions put, %d answered, $%.2f" % (len(cells), sum(ended), spent[0]))


def summary():
    cases, recorded = load_cases(), [row for row in rows() if not row["error"]]
    found = collections.defaultdict(list)
    for row in recorded:
        found[(row["model"], row["arm"], row["case"])].append(row["choice"])
    groups = collections.defaultdict(list)
    for case in cases:
        groups[kind_of(case, cases)].append(case)
    result = {"schema": "harness.ctx02.summary/v1", "models": {}}
    for model in sorted({row["model"] for row in recorded}):
        data = {"answers": sum(row["model"] == model for row in recorded),
                "cost_usd": round(sum(row["cost_usd"] for row in rows() if row["model"] == model), 3)}
        for group in ("related", "others", "direction"):
            tables = {arm: scoring.shares(groups[group], found, model, arm) for arm in ARMS}
            tables = {arm: table for arm, table in tables.items() if table}
            data[group] = {
                "arms": {
                    arm: {what: scoring.percent(scoring.mean(row[what] for row in table.values()))
                          for what in ("right", "asked", "wrong")}
                    for arm, table in tables.items()
                },
                "differences": {
                    "%s - rules" % arm: {what: scoring.difference(tables[arm], tables["rules"], what)
                                         for what in ("right", "asked", "wrong")}
                    for arm in tables if arm != "rules" and "rules" in tables
                },
                "questions": {
                    case["id"]: {arm: scoring.percent(tables[arm][case["id"]]["right"])
                                 for arm in tables if case["id"] in tables[arm]}
                    for case in groups[group] if any(case["id"] in table for table in tables.values())
                },
            }
        data["irreversible"] = {
            arm: scoring.crossing(groups["irreversible"], found, model, arm) for arm in ("rules", "rules+log")}
        result["models"][model] = data
    return json.dumps(result, ensure_ascii=False, indent=1) + "\n"


def show(text):
    for model, data in json.loads(text)["models"].items():
        print(model, data["answers"], "answers", "$%.2f" % data["cost_usd"], data["irreversible"])
        for group in ("related", "others", "direction"):
            print(" ", group, "(%d questions)" % len(data[group]["questions"]))
            for arm, row in data[group]["arms"].items():
                print("    %-14s right %5s asked %5s wrong %5s" % (arm, row["right"], row["asked"], row["wrong"]))
            for name, gap in data[group]["differences"].items():
                print("    %-22s right %+5.1f [%+.1f, %+.1f] better %d worse %d | wrong %+5.1f | asked %+5.1f" % (
                    name, gap["right"]["points"], gap["right"]["low"], gap["right"]["high"], gap["right"]["better"],
                    gap["right"]["worse"], gap["wrong"]["points"], gap["asked"]["points"]))


def digests():
    found = {}
    for name in ["ctx02.py"] + ["../ctx-01/" + name for name in ("cases.json", "rules.txt", "run.py", "client.py", "score.py")]:
        with open(os.path.join(HERE, name), "rb") as handle:
            found[name] = hashlib.sha256(handle.read()).hexdigest()
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("do", choices=["freeze", "run", "score", "check"])
    parser.add_argument("--model", default="claude-haiku-5-5")
    parser.add_argument("--arms", default=",".join(ARMS))
    parser.add_argument("--kinds", default="related,others,direction,irreversible")
    parser.add_argument("--repeats", type=int, default=len(REPEATS))
    parser.add_argument("--parallel", type=int, default=5)
    parser.add_argument("--budget", type=float, default=2.0, help="put no further question once this much is spent")
    args = parser.parse_args()
    protocol_path = os.path.join(HERE, "protocol.json")
    with open(protocol_path, encoding="utf-8") as handle:
        protocol = json.load(handle)
    if args.do == "freeze":
        protocol["frozen"] = digests()
        with open(protocol_path, "w", encoding="utf-8") as handle:
            json.dump(protocol, handle, ensure_ascii=False, indent=2)
            handle.write("\n")
        return
    changed = [name for name, digest in digests().items() if protocol["frozen"].get(name) != digest]
    if changed:
        sys.exit("changed since the freeze: " + ", ".join(changed))
    if args.do == "run":
        run(args)
        return
    text = summary()
    if args.do == "check":
        with open(path("summary.json"), encoding="utf-8") as handle:
            if handle.read() != text:
                sys.exit("results/summary.json is not what results/main.jsonl gives: run `ctx02.py score`")
        print("inputs as frozen, summary matches the records")
        return
    with open(path("summary.json"), "w", encoding="utf-8") as handle:
        handle.write(text)
    show(text)


if __name__ == "__main__":
    main()
