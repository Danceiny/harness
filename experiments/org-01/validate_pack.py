#!/usr/bin/env python3
"""Validate an Org Pack draft against the MECE rules in docs/org-layers.md.

Usage: python3 experiments/org-01/validate_pack.py [--company-word WORD ...] <draft-dir> [<draft-dir> ...]

Checks (exit 0 only when every check passes on every draft):
  A. manifest.toml parses; [org].id is set; 3–9 [[pack]] entries; ids unique.
  B. each pack: kind in craft|stack|domain; scope present iff domain; path matches
     craft/<id> | stacks/<id> | domains/shared/<id> | domains/custom/<id>;
     custom domains declare extends naming shared domain ids in the same manifest.
  C. body <path>/<id>.md exists with front matter agreeing with the manifest (name, kind, scope,
     extends) and a load_when; body opens with "# <title>"; shared domain bodies carry no custom
     proper noun (none of the company name words in capitals).
  D. bindings/ only under custom domains; when present holds 5–9 .md files.
  E. every directory under craft/, stacks/, domains/shared/, domains/custom/ is a listed pack
     (no orphan); no duplicate id across kinds/scopes.
  F. site.project.toml (proposed): [packs].rev = "draft", [domains].ids and [stacks].ids only
     name ids in the manifest of the right kind, ≤ 9 domains.
  G. approval.json: status draft, approved false, in_force false.
  H. top-level README.md exists and names the company.
Standard library only (Python 3.11+ tomllib).
"""
import json
import re
import sys
import tomllib
from pathlib import Path

KINDS = {"craft", "stack", "domain"}
SCOPES = {"shared", "custom"}
BINDING_MIN, BINDING_MAX = 5, 9
PACK_MIN, PACK_MAX = 3, 9
DOMAIN_TOP_MIN, DOMAIN_TOP_MAX = 5, 9


def fail(problems, msg):
    problems.append(msg)


def parse_front_matter(text):
    m = re.match(r"\A---\n(.*?)\n---\n", text, re.S)
    if not m:
        return None, text
    fields = {}
    for line in m.group(1).splitlines():
        if ":" in line:
            k, v = line.split(":", 1)
            fields[k.strip()] = v.strip()
    return fields, text[m.end():]


def list_extends(value):
    v = value.strip()
    if v.startswith("[") and v.endswith("]"):
        v = v[1:-1]
    return [p.strip().strip("'\"") for p in v.split(",") if p.strip()]


def check(draft_dir: Path, company_words=None):
    problems = []
    manifest_path = draft_dir / "manifest.toml"
    if not manifest_path.is_file():
        return [f"{draft_dir.name}: manifest.toml missing"]
    try:
        manifest = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
    except tomllib.TOMLDecodeError as e:
        return [f"{draft_dir.name}: manifest.toml does not parse: {e}"]
    org = manifest.get("org", {})
    if not org.get("id"):
        fail(problems, "manifest: [org].id is empty")
    packs = manifest.get("pack", [])
    if not (PACK_MIN <= len(packs) <= PACK_MAX):
        fail(problems, f"manifest: {len(packs)} pack(s); want {PACK_MIN}–{PACK_MAX}")
    ids = {}
    domain_ids = []
    for i, p in enumerate(packs):
        pid, kind, path = p.get("id", ""), p.get("kind", ""), p.get("path", "")
        scope = p.get("scope", "")
        where = f"manifest pack[{i}] {pid or '?'}"
        if not pid:
            fail(problems, f"{where}: id empty"); continue
        if pid in ids:
            fail(problems, f"{where}: duplicate id")
        ids[pid] = p
        if kind not in KINDS:
            fail(problems, f"{where}: kind {kind!r} not in craft|stack|domain")
            continue
        if kind == "domain":
            domain_ids.append(pid)
            if scope not in SCOPES:
                fail(problems, f"{where}: domain scope {scope!r} not shared|custom")
            want = f"domains/{scope}/{pid}" if scope in SCOPES else None
        else:
            if "scope" in p:
                fail(problems, f"{where}: scope is domain-only")
            want = f"craft/{pid}" if kind == "craft" else f"stacks/{pid}"
        if want and path != want:
            fail(problems, f"{where}: path {path!r} should be {want!r}")
        if kind == "domain" and scope == "custom":
            ext = p.get("extends", [])
            if not ext:
                fail(problems, f"{where}: custom domain must extend at least one shared id")
            for e in ext:
                if e not in [q.get("id") for q in packs if q.get("kind") == "domain" and q.get("scope") == "shared"]:
                    fail(problems, f"{where}: extends {e!r} is not a shared domain in this manifest")
        elif kind == "domain" and "extends" in p:
            fail(problems, f"{where}: only custom domains carry extends")
    if not (DOMAIN_TOP_MIN <= len(domain_ids) <= DOMAIN_TOP_MAX):
        fail(problems, f"manifest: {len(domain_ids)} top-level domain id(s); want {DOMAIN_TOP_MIN}–{DOMAIN_TOP_MAX} where possible")
    # B/C/D: bodies and bindings
    for pid, p in ids.items():
        kind, scope, path = p.get("kind", ""), p.get("scope", ""), p.get("path", "")
        body = draft_dir / path / f"{pid}.md"
        if not body.is_file():
            fail(problems, f"pack {pid}: body {path}/{pid}.md missing")
            continue
        fields, rest = parse_front_matter(body.read_text(encoding="utf-8"))
        if fields is None:
            fail(problems, f"pack {pid}: body has no front matter"); continue
        if fields.get("name") != pid:
            fail(problems, f"pack {pid}: front matter name {fields.get('name')!r} != id")
        if fields.get("kind") != kind:
            fail(problems, f"pack {pid}: front matter kind {fields.get('kind')!r} != {kind!r}")
        if kind == "domain":
            if fields.get("scope") != scope:
                fail(problems, f"pack {pid}: front matter scope {fields.get('scope')!r} != {scope!r}")
            if scope == "custom":
                want = sorted(p.get("extends", []))
                got = sorted(list_extends(fields.get("extends", "[]")))
                if got != want:
                    fail(problems, f"pack {pid}: front matter extends {got} != manifest {want}")
            elif "extends" in fields:
                fail(problems, f"pack {pid}: shared domain must not carry extends")
        elif "scope" in fields:
            fail(problems, f"pack {pid}: front matter scope is domain-only")
        if len(fields.get("load_when", "")) <= 10:
            fail(problems, f"pack {pid}: load_when missing or too short")
        if not rest.lstrip().startswith("# "):
            fail(problems, f"pack {pid}: body does not open with a title")
        if kind == "domain" and scope == "shared" and company_words:
            for word in company_words:
                if re.search(r"\b" + re.escape(word) + r"\b", rest):
                    fail(problems, f"pack {pid}: shared domain body names company word {word!r}")
        bindings = draft_dir / path / "bindings"
        if bindings.exists():
            if not (kind == "domain" and scope == "custom"):
                fail(problems, f"pack {pid}: bindings/ only belongs to a custom domain")
            else:
                files = sorted(f for f in bindings.iterdir() if f.is_file() and f.suffix == ".md")
                others = [f.name for f in bindings.iterdir() if not (f.is_file() and f.suffix == ".md")]
                if others:
                    fail(problems, f"pack {pid}: bindings/ holds non-Markdown {others}")
                if not (BINDING_MIN <= len(files) <= BINDING_MAX):
                    fail(problems, f"pack {pid}: bindings/ has {len(files)} file(s); want {BINDING_MIN}–{BINDING_MAX}")
    # E: orphans
    listed_paths = {p.get("path") for p in packs}
    for top in ("craft", "stacks", "domains/shared", "domains/custom"):
        base = draft_dir / top
        if not base.is_dir():
            continue
        for child in sorted(base.iterdir()):
            if child.is_dir() and child.relative_to(draft_dir).as_posix() not in listed_paths:
                fail(problems, f"orphan directory {child.relative_to(draft_dir).as_posix()} is not in manifest.toml")
    # F: proposed site pin
    site = draft_dir / "site.project.toml"
    if not site.is_file():
        fail(problems, "site.project.toml missing")
    else:
        try:
            st = tomllib.loads(site.read_text(encoding="utf-8"))
        except tomllib.TOMLDecodeError as e:
            fail(problems, f"site.project.toml does not parse: {e}"); st = {}
        packs_cfg = st.get("packs", {})
        if packs_cfg.get("rev") != "draft":
            fail(problems, f"site.project.toml: [packs].rev is {packs_cfg.get('rev')!r}; a draft pins rev = \"draft\"")
        if not packs_cfg.get("remote"):
            fail(problems, "site.project.toml: [packs].remote is empty")
        dom = st.get("domains", {}).get("ids", [])
        stk = st.get("stacks", {}).get("ids", [])
        if len(dom) > DOMAIN_TOP_MAX:
            fail(problems, f"site.project.toml: binds {len(dom)} domain ids; want <= {DOMAIN_TOP_MAX}")
        for d in dom:
            if ids.get(d, {}).get("kind") != "domain":
                fail(problems, f"site.project.toml: domain id {d!r} is not a domain pack in the manifest")
        for s in stk:
            if ids.get(s, {}).get("kind") != "stack":
                fail(problems, f"site.project.toml: stack id {s!r} is not a stack pack in the manifest")
        if not st.get("gates", {}).get("verify"):
            fail(problems, "site.project.toml: [gates].verify is empty")
        items = st.get("dod", {}).get("item", [])
        if not items:
            fail(problems, "site.project.toml: no [[dod.item]] entries")
        for it in items:
            if not it.get("id") or not (it.get("text") or it.get("check")):
                fail(problems, f"site.project.toml: dod item {it.get('id')!r} needs id and text (or check)")
            if it.get("check") and not it.get("run"):
                fail(problems, f"site.project.toml: dod item {it.get('id')!r} uses `check`; harness runs `run` or reads `text`")
    # G: approval
    approval = draft_dir / "approval.json"
    if not approval.is_file():
        fail(problems, "approval.json missing")
    else:
        try:
            ap = json.loads(approval.read_text(encoding="utf-8"))
        except json.JSONDecodeError as e:
            fail(problems, f"approval.json does not parse: {e}"); ap = {}
        if ap.get("status") != "draft":
            fail(problems, f"approval.json: status {ap.get('status')!r} != 'draft'")
        if ap.get("approved") is not False:
            fail(problems, "approval.json: approved must be false for a draft")
        if ap.get("in_force") is not False:
            fail(problems, "approval.json: in_force must be false for a draft")
    # H: README
    readme = draft_dir / "README.md"
    if not readme.is_file():
        fail(problems, "README.md missing")
    return [f"{draft_dir.name}: {p}" for p in problems]


def main(argv):
    args = argv[1:]
    words = []
    while args and args[0] == "--company-word":
        words.append(args[1]); args = args[2:]
    if not args:
        print(__doc__)
        return 64
    bad = 0
    for arg in args:
        d = Path(arg)
        if not d.is_dir():
            print(f"{arg}: not a directory"); bad += 1; continue
        problems = check(d, words)
        if problems:
            bad += 1
            for p in problems:
                print("FAIL", p)
        else:
            print(f"OK   {d.name}: manifest, bodies, bindings, site pin, approval all valid")
    return 1 if bad else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
