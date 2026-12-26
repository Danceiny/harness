#!/usr/bin/env python3
"""Draft the context card from a project's own documents, as they stood on one day.

The drafter is a model that sees only those documents: not the questions the card will be tested on,
and not anything decided later. That keeps the author of the questions, who knows the answers, from
writing the card toward them.

    python3 -B extract.py --repo <gotry checkout> --commit <sha> --masks <file> --rules-out rules.txt --out context.json

The documents of that day name internal systems of somebody else, which later ones took out on purpose. `--masks` is a
local file with what to say instead, [["<pattern>", "<replacement>"], ...]: a list kept here would publish the names.
"""

import argparse
import json
import re
import subprocess
import sys

import client

DOCS = [
    "README.md",
    "docs/gotry-master-outline.md",
    "docs/gotry-product-design.md",
    "docs/decisions-needed.md",
    "docs/roadmap.md",
    "docs/tech-strategy.md",
]
RULES = "AGENTS.md"
PARTS = ["why", "gives_way", "good_enough", "not_doing", "decided"]

# Anything that looks like a credential, and paths of one machine, never leave the source repository.
MASKS = [(re.compile(r"npm_[A-Za-z0-9]{20,}"), "<masked>"), (re.compile(r"`?~/work/[^\s`]*`?"), "<local path>")]

SCHEMA = {
    "type": "object",
    "properties": {
        part: {
            "type": "array",
            "items": {
                "type": "object",
                "properties": {"text": {"type": "string"}, "source": {"type": "string"}},
                "required": ["text", "source"],
            },
        }
        for part in PARTS
    },
    "required": PARTS,
}

PROMPT = """下面是一个项目在某一天的全部主要文档。请从中摘出一张“决定所需信息”卡，给新来的工程师用：
他会遇到文档里没有写过的选择，要能替负责人做出负责人会做的决定。

分五栏：
- why：为谁做、为什么做、最看重什么
- gives_way：时间、成本、范围、质量、体验冲突时，先保什么、先让什么
- good_enough：做到什么程度算够，哪些地方必须精确，哪些可以先粗糙
- not_doing：不做什么，哪些界线不能越
- decided：已经定过、不要再问的事

要求：
1. 只写文档里说过的，不要推断，不要补充你自己的建议。文档没有说的栏目少写，不要凑数。
2. 每条一句话，说清楚原因（如果文档给了原因）。每条注明来自哪个文件。
3. 五栏加起来的正文总长在 {low} 到 {high} 个字符之间。
4. 写给没看过这些文档的人，不用内部编号和代号。

文档：

{docs}
"""


def masked(text):
    for pattern, replacement in MASKS:
        text = pattern.sub(replacement, text)
    return text


def shown(repo, commit, path):
    return masked(
        subprocess.run(
            ["git", "-C", repo, "show", "%s:%s" % (commit, path)],
            check=True, capture_output=True, text=True, encoding="utf-8",
        ).stdout
    )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--repo", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--masks", required=True)
    parser.add_argument("--model", default="opus")
    parser.add_argument("--rules-out", default="rules.txt")
    parser.add_argument("--out", default="context.json")
    args = parser.parse_args()
    with open(args.masks, encoding="utf-8") as handle:
        MASKS.extend((re.compile(pattern), replacement) for pattern, replacement in json.load(handle))
    rules = shown(args.repo, args.commit, RULES).strip() + "\n"
    with open(args.rules_out, "w", encoding="utf-8") as handle:
        handle.write(rules)
    size = len(rules)
    docs = "\n\n".join("=== %s ===\n%s" % (path, shown(args.repo, args.commit, path)) for path in DOCS)
    prompt = PROMPT.format(low=int(size * 0.9), high=int(size * 1.1), docs=docs)
    answer = client.ask("你从文档里摘录信息，只摘录，不发挥。", prompt, args.model, schema=SCHEMA, budget=3.0, timeout=600)
    if answer["value"] is None:
        sys.exit("no card: %s" % answer["error"])
    card = {
        "commit": args.commit, "documents": DOCS, "drafted_by": answer["model"],
        "cost_usd": answer["cost_usd"], "rules_chars": size,
        "chars": sum(len(line["text"]) for part in PARTS for line in answer["value"][part]),
        "parts": {part: answer["value"][part] for part in PARTS},
    }
    with open(args.out, "w", encoding="utf-8") as handle:
        json.dump(card, handle, ensure_ascii=False, indent=2)
        handle.write("\n")
    print("rules %d chars, card %d chars, $%.3f" % (size, card["chars"], answer["cost_usd"] or 0))


if __name__ == "__main__":
    main()
