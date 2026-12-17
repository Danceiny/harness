"""Reports: conclusion first, for the person who reads it.

Two tools. ``skeleton`` gives the shape of a report for one of eight audiences,
pre-filled with the facts on record for the task, so the writer starts from
evidence instead of from memory. ``lint`` checks the pyramid mechanically: a
short lead that is a conclusion, a few marked key points, a length budget.
"""
from __future__ import annotations

import re
import unicodedata

from . import config, evidence, util

# name -> (who reads it, what they need, total budget in display units, sections)
AUDIENCES = {
    "programmer": (
        "the engineer who reviews or continues the code",
        "the micro view: exactly what changed, where, and how it was proven",
        2400,
        ("**Conclusion** — what now works (or does not), in one sentence.",
         "**Changes** — file by file: what and why; anything surprising in the diff.",
         "**Proof** — the checks run and their evidence ids; what was *not* tested.",
         "**Watch out** — edge cases, follow-ups, things the next person must know."),
    ),
    "architect": (
        "the person who owns the system's shape",
        "the macro view: boundaries, dependencies, trade-offs",
        2400,
        ("**Conclusion** — the decision taken and its one-line justification.",
         "**Shape** — which modules, services or contracts are touched; what depends on what now.",
         "**Trade-offs** — the alternatives rejected and what this choice costs.",
         "**Debt** — what was added or paid down; what should change next and when."),
    ),
    "quality": (
        "whoever answers for stability and compatibility",
        "risk: what can break, for whom, and how it is contained",
        2000,
        ("**Conclusion** — safe to ship or not, and the condition if conditional.",
         "**Compatibility** — backward and forward: data, APIs, clients, configuration, rollout order.",
         "**Coverage** — unit, integration, API, end to end: what each proved, with evidence ids.",
         "**Failure and rollback** — how it fails, how it is noticed, how it is undone."),
    ),
    "lead": (
        "a manager with one minute",
        "the result and the decision or support you need from them",
        600,
        ("**Conclusion** — done, not done or blocked: the outcome in one sentence.",
         "**Ask** — the decision or support needed, with your recommended default; `none` if none.",
         "**Risk** — the one that matters, and what you did about it."),
    ),
    "product-logic": (
        "the product manager who owns the rules",
        "the business logic: what the system now does in which situation",
        1800,
        ("**Conclusion** — what users can now do, or what rule changed.",
         "**Rules** — the behaviour as rules or a small table: situation → outcome, including the edge cases.",
         "**Open decisions** — product questions you answered by default; say the default."),
    ),
    "product-design": (
        "the designer who owns the flow",
        "the product design: the path a user walks and where it changes",
        1800,
        ("**Conclusion** — which flow changed and the effect on the user.",
         "**Flow** — step by step from the user's side: entry, states, errors, empty and loading cases.",
         "**Deviations** — where the build differs from the design, and why."),
    ),
    "visual": (
        "whoever judges how it looks",
        "the visual result: what is on screen, compared with the intent",
        1200,
        ("**Conclusion** — matches the design or not; the gaps in one sentence.",
         "**Screens** — screenshots or recordings (workspace-relative paths), per state and breakpoint.",
         "**Differences** — spacing, type, colour, motion that differ from the reference."),
    ),
    "business": (
        "the business owner",
        "the outcome: who is affected, how much, from when",
        900,
        ("**Conclusion** — the business result, in the business's words and numbers.",
         "**Impact** — who (customers, operations, revenue), how much, for how long.",
         "**Next** — what happens next and what you need from them, if anything."),
    ),
}

ALIASES = {
    "dev": "programmer", "engineer": "programmer", "coder": "programmer",
    "arch": "architect", "qa": "quality", "sre": "quality", "stability": "quality",
    "manager": "lead", "leader": "lead", "boss": "lead", "tl": "lead",
    "pm": "product-logic", "product": "product-logic", "logic": "product-logic",
    "design": "product-design", "ux": "product-design", "ui": "visual", "visuals": "visual",
    "biz": "business", "owner": "business",
}


def audience(name: str) -> str:
    key = (name or "").strip().lower()
    key = ALIASES.get(key, key)
    if key not in AUDIENCES:
        raise util.HarnessError("unknown audience %r (one of: %s)" % (name, ", ".join(AUDIENCES)))
    return key


def skeleton(name: str, project=None, task: dict | None = None, results=None) -> str:
    key = audience(name)
    who, need, budget, sections = AUDIENCES[key]
    cfg = config.load_engineer()["report"]
    lines = [
        "# Report for: %s — %s" % (key, who),
        "They need %s." % need,
        "Budget: %d characters in all; the first paragraph is the conclusion, at most %d. Mark the key points in "
        "**bold** (at most %d). No preamble, no narration of what you did." % (
            budget, int(cfg["lead_max_chars"]), int(cfg["max_highlights"])),
        "",
        "## Shape",
    ]
    lines += ["- " + section for section in sections]
    if task is not None:
        lines += ["", "## Facts on record (use these; do not restate from memory)"]
        lines.append("- Task: %s — %s [%s]" % (task["id"], task["title"], task["state"]))
        if task.get("goal"):
            lines.append("- Goal: %s" % task["goal"])
        if task.get("summary"):
            lines.append("- Conclusion on record: %s" % task["summary"])
        if results:
            for result in results:
                detail = (" — " + util.one_line(result["detail"], 100)) if result["detail"] and result["status"] != "pass" else ""
                proof = (" [%s]" % result["evidence"]) if result["evidence"] else ""
                lines.append("- DoD %s: %s — %s%s%s" % (result["id"], result["status"].upper(), result["text"], proof, detail))
        if project is not None:
            recent = evidence.entries(project, limit=6, task_id=task["id"])
            for entry in recent:
                lines.append("- Evidence %s: exit %s, %s — `%s`" % (
                    entry["id"], entry.get("exit_code"), entry.get("label") or "run", util.one_line(entry.get("command", ""), 80)))
            base = util.git_base(project.root, project.config["project"].get("base", ""))
            if base:
                code, stat, _ = util.git(project.root, "diff", "--shortstat", base + "...HEAD")
                if code == 0 and stat:
                    lines.append("- Change: %s" % stat.strip())
    lines += ["", "Check the result with `harness report lint <file>` before you send it."]
    return "\n".join(lines)


# --- lint ------------------------------------------------------------------------------

def width(text: str) -> int:
    """Display units: a CJK character counts two, so budgets mean the same in any language."""
    return sum(2 if unicodedata.east_asian_width(char) in ("W", "F") else 1 for char in text)


_BOLD = re.compile(r"\*\*[^*\n]+\*\*|__[^_\n]+__")
_FENCE = re.compile(r"(```|~~~).*?(\1|$)", re.DOTALL)


def lead_of(text: str) -> str:
    """The first paragraph a reader meets, skipping headings and rules."""
    for block in re.split(r"\n\s*\n", text.strip()):
        kept = [line for line in block.splitlines()
                if line.strip() and not line.lstrip().startswith("#") and not re.fullmatch(r"\s*[-*_=]{3,}\s*", line)]
        if kept:
            return "\n".join(kept).strip()
    return ""


def lint(text: str, cfg: dict | None = None, budget: int | None = None) -> list:
    """Problems with the shape of a report; empty when it is a pyramid."""
    cfg = cfg or config.load_engineer()["report"]
    problems = []
    body = text.strip()
    if not body:
        return ["the report is empty"]
    prose = _FENCE.sub("", body)
    lead = lead_of(prose)
    lead_max = int(cfg.get("lead_max_chars") or 240)
    if not lead:
        problems.append("there is no opening paragraph: start with the conclusion")
    else:
        if width(lead) > lead_max:
            problems.append("the opening paragraph is %d characters; the conclusion must fit in %d — "
                            "say the outcome first, move the detail below" % (width(lead), lead_max))
        if lead.rstrip().endswith((":", "：")):
            problems.append("the opening paragraph introduces instead of concluding (it ends with a colon): "
                            "state the outcome")
    total_max = int(budget or cfg.get("max_chars") or 6000)
    if width(prose) > total_max:
        problems.append("the report is %d characters; the budget is %d — cut narration, keep conclusions and evidence"
                        % (width(prose), total_max))
    highlights = len(_BOLD.findall(prose))
    most = int(cfg.get("max_highlights") or 7)
    if highlights == 0:
        problems.append("no key point is marked: put the 1–%d things the reader must not miss in **bold**" % most)
    elif highlights > most:
        problems.append("%d things are in bold; when everything is a key point nothing is — keep at most %d"
                        % (highlights, most))
    return problems
