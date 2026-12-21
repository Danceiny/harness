#!/usr/bin/env python3
"""Compare two Org Pack drafts generated from the same input protocol.

Usage: python3 experiments/org-01/diff_drafts.py <draft-a> <draft-b> [--out-json PATH] [--out-md PATH]

Reads each draft's seats.json, open-questions.md, manifest.toml and approval.json and writes a
Markdown comparison (seats, responsibilities, acceptance, escalation, pack trees, open
questions) and a JSON summary. Standard library only.
"""
import argparse
import json
import sys
import tomllib
from pathlib import Path


def load_draft(d: Path):
    seats = json.loads((d / "seats.json").read_text(encoding="utf-8"))
    manifest = tomllib.loads((d / "manifest.toml").read_text(encoding="utf-8"))
    approval = json.loads((d / "approval.json").read_text(encoding="utf-8"))
    site = tomllib.loads((d / "site.project.toml").read_text(encoding="utf-8"))
    return {"dir": d.name, "seats": seats, "manifest": manifest, "approval": approval, "site": site}


def packs_by_kind(manifest):
    out = {"craft": [], "stack": [], "domain/shared": [], "domain/custom": []}
    for p in manifest.get("pack", []):
        k = p.get("kind")
        key = "stack" if k == "stack" else ("craft" if k == "craft" else f"domain/{p.get('scope')}")
        out[key].append(p.get("id", "?"))
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("a")
    ap.add_argument("b")
    ap.add_argument("--out-json", default="")
    ap.add_argument("--out-md", default="")
    args = ap.parse_args()
    a, b = load_draft(Path(args.a)), load_draft(Path(args.b))
    rows = []
    lines = ["# Draft comparison", "",
             f"Two Org Pack drafts generated from the same input protocol "
             f"(`harness.org-config/v1`): **{a['dir']}** and **{b['dir']}**.", "",
             "| Axis | " + a["dir"] + " | " + b["dir"] + " |", "|---|---|---|"]
    def row(name, x, y):
        rows.append({"axis": name, a["dir"]: x, b["dir"]: y})
        lines.append(f"| {name} | {x} | {y} |")
    sa, sb = a["seats"]["seats"], b["seats"]["seats"]
    row("Seat count", len(sa), len(sb))
    row("Seats", ", ".join(f"`{s['id']}`" for s in sa), ", ".join(f"`{s['id']}`" for s in sb))
    row("Reused existing seats",
        ", ".join(f"`{s['reuses_seat']}`" for s in sa if s.get("reuses")) or "none",
        ", ".join(f"`{s['reuses_seat']}`" for s in sb if s.get("reuses")) or "none")
    row("New seats", ", ".join(f"`{s['id']}`" for s in sa if not s.get("reuses")) or "none",
        ", ".join(f"`{s['id']}`" for s in sb if not s.get("reuses")) or "none")
    row("Responsibilities", "; ".join(f"{s['id']}: {s['role']}" for s in sa),
        "; ".join(f"{s['id']}: {s['role']}" for s in sb))
    row("Acceptance checks (count)", sum(len(s.get("acceptance", [])) for s in sa),
        sum(len(s.get("acceptance", [])) for s in sb))
    row("Escalation paths (count)", sum(len(s.get("escalation", [])) for s in sa),
        sum(len(s.get("escalation", [])) for s in sb))
    pa, pb = packs_by_kind(a["manifest"]), packs_by_kind(b["manifest"])
    row("Pack counts (craft/stack/domain-shared/domain-custom)",
        "/".join(str(len(pa[k])) for k in pa), "/".join(str(len(pb[k])) for k in pb))
    row("Domain packs",
        ", ".join(f"`{p['id']}`({p.get('scope')})" for p in a["manifest"].get("pack", []) if p.get("kind") == "domain"),
        ", ".join(f"`{p['id']}`({p.get('scope')})" for p in b["manifest"].get("pack", []) if p.get("kind") == "domain"))
    row("Site pin domains", ", ".join(a["site"].get("domains", {}).get("ids", [])) or "none",
        ", ".join(b["site"].get("domains", {}).get("ids", [])) or "none")
    row("Site verify gate", a["site"].get("gates", {}).get("verify", ""), b["site"].get("gates", {}).get("verify", ""))
    qa, qb = a["seats"]["open_questions"], b["seats"]["open_questions"]
    def kinds(qs):
        out = {}
        for q in qs:
            out[q["kind"]] = out.get(q["kind"], 0) + 1
        return ", ".join(f"{k}×{v}" for k, v in sorted(out.items())) or "none"
    row("Open questions", f"{len(qa)} ({kinds(qa)})", f"{len(qb)} ({kinds(qb)})")
    row("Approved / in force", f"{a['approval'].get('approved')} / {a['approval'].get('in_force')}",
        f"{b['approval'].get('approved')} / {b['approval'].get('in_force')}")
    lines += ["", "## Seats in detail", ""]
    for d in (a, b):
        lines.append(f"### {d['dir']}")
        lines.append("")
        for s in d["seats"]["seats"]:
            reuse = f"reuses `{s['reuses_seat']}`" if s.get("reuses") else "new"
            lines.append(f"- **`{s['id']}`** ({reuse}) — {s['role']}")
            lines.append(f"  - Why: {s['why']}")
            lines.append(f"  - Acceptance: " + " | ".join(s.get("acceptance", [])))
            lines.append(f"  - Escalation: " + " | ".join(s.get("escalation", [])))
        lines.append("")
    lines += ["## Open questions in detail", ""]
    for d in (a, b):
        lines.append(f"### {d['dir']}")
        lines.append("")
        if not d["seats"]["open_questions"]:
            lines.append("None.")
        for q in d["seats"]["open_questions"]:
            lines.append(f"- **[{q['kind']}]** {q['question']} (who: {q['who']}; evidence: {q['evidence']})")
        lines.append("")
    md = "\n".join(lines) + "\n"
    if args.out_md:
        Path(args.out_md).write_text(md, encoding="utf-8")
    summary = {"drafts": [a["dir"], b["dir"]], "rows": rows}
    if args.out_json:
        Path(args.out_json).write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    sys.stdout.write(md)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
