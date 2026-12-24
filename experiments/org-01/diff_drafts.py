#!/usr/bin/env python3
"""Compare two Org Pack drafts generated from the same input protocol, or one draft with the
project config it would replace.

Usage: python3 experiments/org-01/diff_drafts.py <draft-a> <draft-b> [--out-json PATH] [--out-md PATH]
       python3 experiments/org-01/diff_drafts.py <draft> --against .harness/project.toml [--out-json PATH] [--out-md PATH]

Two drafts: reads each draft's seats.json, open-questions.md, manifest.toml and approval.json and
writes a Markdown comparison (seats, responsibilities, acceptance, escalation, pack trees, open
questions) and a JSON summary.

`--against`: the draft's `site.project.toml` is a whole proposed `.harness/project.toml`, so
applying it as written replaces the current file. This lists what that would add, change and
drop: tables and keys by dotted path, `[[dod.item]]` and `[[gates.part]]` entries by id
(`dod.item[installer]`). Comments are not compared.

Nothing is written unless --out-json / --out-md is given. Standard library only.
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


def keyed_by_id(value):
    """An array of tables that each carry a string `id` (`[[dod.item]]`, `[[gates.part]]`)."""
    return (isinstance(value, list) and bool(value)
            and all(isinstance(v, dict) and isinstance(v.get("id"), str) for v in value))


def config_changes(current, proposed, path=""):
    """What replacing `current` with `proposed` does, at the highest path where they differ."""
    out = []
    def at(key):
        return f"{path}.{key}" if path else key
    if isinstance(current, dict) and isinstance(proposed, dict):
        for key in sorted(set(current) | set(proposed)):
            if key not in current:
                if keyed_by_id(proposed[key]):
                    out += config_changes([], proposed[key], at(key))
                else:
                    out.append({"change": "add", "path": at(key), "proposed": proposed[key]})
            elif key not in proposed:
                if keyed_by_id(current[key]):
                    out += config_changes(current[key], [], at(key))
                else:
                    out.append({"change": "drop", "path": at(key), "current": current[key]})
            else:
                out += config_changes(current[key], proposed[key], at(key))
    elif keyed_by_id(current) and keyed_by_id(proposed):
        cur = {v["id"]: v for v in current}
        new = {v["id"]: v for v in proposed}
        for ident in sorted(set(cur) | set(new)):
            where = f"{path}[{ident}]"
            if ident not in cur:
                out.append({"change": "add", "path": where, "proposed": new[ident]})
            elif ident not in new:
                out.append({"change": "drop", "path": where, "current": cur[ident]})
            else:
                out += config_changes(cur[ident], new[ident], where)
    elif keyed_by_id(current) and proposed == []:
        out += [{"change": "drop", "path": f"{path}[{v['id']}]", "current": v}
                for v in sorted(current, key=lambda v: v["id"])]
    elif keyed_by_id(proposed) and current == []:
        out += [{"change": "add", "path": f"{path}[{v['id']}]", "proposed": v}
                for v in sorted(proposed, key=lambda v: v["id"])]
    elif current != proposed:
        out.append({"change": "change", "path": path, "current": current, "proposed": proposed})
    return out


def shown(value):
    return "`" + json.dumps(value, ensure_ascii=False, sort_keys=True).replace("|", "\\|") + "`"


def against(args):
    draft = Path(args.drafts[0])
    site_path = draft / "site.project.toml"
    current_path = Path(args.against)
    proposed = tomllib.loads(site_path.read_text(encoding="utf-8"))
    current = tomllib.loads(current_path.read_text(encoding="utf-8"))
    changes = config_changes(current, proposed)
    by = {kind: [c for c in changes if c["change"] == kind] for kind in ("add", "change", "drop")}
    lines = [f"# Proposed config against the current one: {draft.name}", "",
             f"`{site_path.as_posix()}` is a whole proposed project config. Applying it as written replaces "
             f"`{current_path.as_posix()}`: what is listed under **Drop** is lost unless the reviewer carries it "
             "over. Comments are not compared. Written by `diff_drafts.py --against`; "
             "`rust/tests/org_packs.rs` fails when this no longer matches the two files.", "",
             f"Add {len(by['add'])} · change {len(by['change'])} · drop {len(by['drop'])}.", ""]
    for kind, title, columns in (("add", "Add", ("proposed",)), ("change", "Change", ("current", "proposed")),
                                 ("drop", "Drop", ("current",))):
        lines += [f"## {title}", ""]
        if not by[kind]:
            lines += ["None.", ""]
            continue
        lines.append("| Path | " + " | ".join(c.capitalize() for c in columns) + " |")
        lines.append("|---|" + "---|" * len(columns))
        for c in by[kind]:
            lines.append(f"| `{c['path']}` | " + " | ".join(shown(c[col]) for col in columns) + " |")
        lines.append("")
    md = "\n".join(lines)
    if args.out_md:
        Path(args.out_md).write_text(md, encoding="utf-8")
    summary = {"draft": draft.name, "proposed": site_path.as_posix(), "current": current_path.as_posix(),
               "add": [c["path"] for c in by["add"]], "change": [c["path"] for c in by["change"]],
               "drop": [c["path"] for c in by["drop"]], "changes": changes}
    if args.out_json:
        Path(args.out_json).write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    sys.stdout.write(md)
    return 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("drafts", nargs="+", help="two drafts, or one with --against")
    ap.add_argument("--against", default="", help="a current .harness/project.toml to compare one draft's site.project.toml with")
    ap.add_argument("--out-json", default="")
    ap.add_argument("--out-md", default="")
    args = ap.parse_args()
    if args.against:
        if len(args.drafts) != 1:
            ap.error("--against takes exactly one draft")
        return against(args)
    if len(args.drafts) != 2:
        ap.error("give two drafts to compare (or one draft with --against)")
    a, b = load_draft(Path(args.drafts[0])), load_draft(Path(args.drafts[1]))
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
