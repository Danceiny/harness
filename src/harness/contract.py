"""Who may change what "done" means.

``.harness/project.toml`` is a file in the repository, so the agent that is held
to the project's gates can edit it. This engineer therefore remembers the
contract it last accepted for each checkout, and a change that *weakens* it — a
different verification command, a Definition-of-Done item switched off, a
project check or tripwire removed or rewritten — is not in force until the human
says yes. The question is an ordinary authorization request (scenario
``owner-decision``): ``approve R-…`` in the chat, ``harness auth approve R-…``
or ``harness init --accept`` in a terminal. Changes that only add or tighten
take effect at once.

The first contract this engineer sees for a checkout is the baseline: there is
nothing earlier to weaken. A project file that cannot be read changes nothing —
the accepted contract stays in force until the file is repaired.
"""
from __future__ import annotations

import json

from . import journal, paths, util

_EMPTY = {"verify": "", "disable": [], "items": {}, "rules": {}}
SCENARIO = "owner-decision"


def _extract(cfg: dict) -> dict:
    """The part of a project file that decides what is checked and what is asked about."""
    items, rules = {}, {}
    for raw in cfg["dod"].get("item") or []:
        ident = str(raw.get("id") or "").strip() if isinstance(raw, dict) else ""
        if ident and str(raw.get("run") or "").strip():
            items[ident] = raw
    for raw in cfg["auth"].get("rule") or []:
        ident = str(raw.get("id") or "").strip() if isinstance(raw, dict) else ""
        if ident:
            rules[ident] = raw
    terms = {"verify": str(cfg["gates"].get("verify") or "").strip(),
             "disable": sorted({str(name) for name in cfg["dod"].get("disable") or []}),
             "items": items, "rules": rules}
    return json.loads(json.dumps(terms, default=str, sort_keys=True))  # plain data, comparable and storable


def _current(project):
    """The contract as the file states it now; None when the file cannot be read."""
    try:
        cfg = project.config
    except util.HarnessError:
        return None
    return None if project.problem else _extract(cfg)


def _stored(project):
    try:
        data = util.read_json(paths.contract_file(project.root))
    except (util.HarnessError, OSError):
        return None
    return data if isinstance(data, dict) and isinstance(data.get("contract"), dict) else None


def _store(project, terms: dict, by: str) -> None:
    try:
        ident = project.config["project"].get("id") or paths.derive_project_id(project.root)
    except util.HarnessError:
        ident = ""
    util.write_json(paths.contract_file(project.root), {
        "id": ident, "root": str(project.root), "accepted": util.iso(util.now()), "by": by, "contract": terms})


def remembered_id(project) -> str:
    stored = _stored(project)
    return str(stored.get("id") or "") if stored else ""


def weakenings(old: dict, new: dict) -> list:
    """What ``new`` lets through that ``old`` did not, in words. Empty when it only adds or tightens."""
    out = []
    if old["verify"] and new["verify"] != old["verify"]:
        out.append("verification gate `%s` -> %s" % (old["verify"], ("`%s`" % new["verify"]) if new["verify"] else "none"))
    for name in new["disable"]:
        if name not in old["disable"]:
            out.append("Definition-of-Done item `%s` switched off" % name)
    for ident, item in old["items"].items():
        now = new["items"].get(ident)
        if now is None:
            out.append("project check `%s` removed (`%s`)" % (ident, item.get("run")))
        elif (now.get("run"), now.get("when")) != (item.get("run"), item.get("when")):
            # Narrower or wider cannot be told from the text: any rewrite of an accepted check is asked about.
            out.append("project check `%s` changed (`%s` -> `%s`)" % (ident, item.get("run"), now.get("run")))
    for ident, rule in old["rules"].items():
        now = new["rules"].get(ident)
        if now is None:
            out.append("project tripwire `%s` removed" % ident)
        elif now != rule:
            out.append("project tripwire `%s` changed" % ident)
    return out


def _strictest(old: dict, new: dict) -> dict:
    """The file's additions on top of everything the accepted contract still demands."""
    items, rules = dict(new["items"]), dict(new["rules"])
    items.update(old["items"])
    rules.update(old["rules"])
    return {"verify": old["verify"] or new["verify"],
            "disable": [name for name in new["disable"] if name in old["disable"]],
            "items": items, "rules": rules}


def in_force(project) -> dict:
    """The contract the gates use right now. Reads only, asks nobody, never raises."""
    current, stored = _current(project), _stored(project)
    if stored is None:
        return current or dict(_EMPTY)
    accepted = dict(_EMPTY, **stored["contract"])
    if current is None:
        return accepted
    return current if not weakenings(accepted, current) else _strictest(accepted, current)


def dispute(project) -> list:
    """How the file weakens the contract this engineer accepted, in words; empty when it does not. Reads only."""
    current, stored = _current(project), _stored(project)
    if current is None or stored is None:
        return []
    return weakenings(dict(_EMPTY, **stored["contract"]), current)


def _retire(project, keep: str = "") -> None:
    """Take back questions about a change the file no longer makes, so nobody approves a stale one."""
    from . import auth

    try:
        stale = [request for request in auth.requests(project, ("pending", "approved"))
                 if request.get("origin") == "contract" and request["scope"] != keep]
        for request in stale:
            auth.withdraw(request["id"], "the project file no longer makes this change to the contract")
    except util.HarnessError:
        pass  # an unreadable ledger is reported where it matters; nothing here depends on it


def review(project, task: str = "", session: str = "") -> dict:
    """Bring the accepted contract up to date, and ask the human when the file weakens it.

    Returns ``{"state": "ok" | "pending" | "refused" | "broken", "changes": [...], "request": id, "problem": str}``.
    """
    verdict = {"state": "ok", "changes": [], "request": "", "problem": ""}
    current, stored = _current(project), _stored(project)
    if current is None:
        return dict(verdict, state="broken", problem=project.problem or "%s cannot be read" % project.config_path)
    if stored is None:
        _store(project, current, "first sight")
        return verdict
    accepted = dict(_EMPTY, **stored["contract"])
    if current == accepted:
        _retire(project)
        return verdict
    changes = weakenings(accepted, current)
    if not changes:
        _store(project, current, "tightened")
        journal.log("contract.update", project=project)
        _retire(project)
        return verdict
    from . import auth  # late: auth reads the contract in force for the project's tripwires

    mark = util.digest(json.dumps(current, sort_keys=True), 12)
    scope = "contract#" + mark
    _retire(project, keep=scope)
    refused = auth.find(project, SCENARIO, scope, ("denied",))
    if refused is not None:
        return dict(verdict, state="refused", changes=changes, request=refused["id"])
    what = "Weaken the project contract in .harness/project.toml: " + "; ".join(changes)
    request, status = auth.file_request(
        project, SCENARIO, scope, util.truncate(what, 300), rule="contract", origin="contract", task=task,
        session=session, reason="what done means here is the human's to loosen", mark=mark)
    if status == "approved":
        _store(project, current, request["id"])
        journal.log("contract.accept", project=project, request=request["id"], changes=changes)
        return verdict
    return dict(verdict, state="pending", changes=changes, request=request["id"])


def accept(project, by: str) -> list:
    """The human takes the file as it stands. Returns what that loosened (possibly nothing)."""
    current = _current(project)
    if current is None:
        raise util.HarnessError("%s cannot be read: repair it first" % project.config_path)
    stored = _stored(project)
    changes = weakenings(dict(_EMPTY, **stored["contract"]), current) if stored else []
    _store(project, current, by)
    journal.log("contract.accept", project=project, by=by, changes=changes)
    return changes


def describe(verdict: dict) -> str:
    """One line for a Definition-of-Done verdict or a brief: what is wrong and who can settle it."""
    state, request = verdict["state"], verdict["request"]
    changes = "; ".join(verdict["changes"][:4])
    if state == "broken":
        return ("%s — the contract accepted earlier stays in force; repair the file" % verdict["problem"])
    if state == "pending":
        return ("the file weakens the accepted contract (%s) and the human has not said yes: request %s — revert the "
                "change, or wait for `approve %s`" % (changes, request, request))
    if state == "refused":
        return ("the human refused this change to the contract (%s, request %s): revert it in "
                ".harness/project.toml" % (changes, request))
    return ""
