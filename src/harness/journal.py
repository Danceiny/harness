"""Append-only record of what the engineer did and decided.

One JSON line per event under ``$HARNESS_HOME/journal/YYYY-MM.jsonl``. It is the
audit trail (who waived what, which approval became a standing grant) and the
raw material for learning from one's own history.
"""
from __future__ import annotations

import os

from . import config, paths, util


def log(kind: str, project=None, **data) -> dict:
    moment = util.now()
    record = {"ts": util.iso(moment), "kind": kind}
    try:
        record["engineer"] = config.load_engineer()["engineer"]["id"]
    except util.HarnessError:
        record["engineer"] = "?"
    if project is not None:
        try:
            record["project"] = project.id
        except util.HarnessError:
            record["project"] = "?"
    session = os.environ.get("HARNESS_SESSION")
    if session:
        record["session"] = session
    record.update(data)
    try:
        util.append_jsonl(paths.journal_dir() / (moment.strftime("%Y-%m") + ".jsonl"), record)
    except OSError:
        pass  # the journal must never be the reason real work fails
    return record


def tail(limit: int = 50, kinds=None, project_id: str | None = None) -> list:
    directory = paths.journal_dir()
    if not directory.is_dir():
        return []
    out: list = []
    for path in sorted(directory.glob("*.jsonl"), reverse=True):
        records = util.read_jsonl(path)
        for record in reversed(records):
            if kinds and record.get("kind") not in kinds:
                continue
            if project_id and record.get("project") != project_id:
                continue
            out.append(record)
            if len(out) >= limit:
                return list(reversed(out))
    return list(reversed(out))


def hook_error(event: str, error: BaseException) -> None:
    """Hooks fail open; this is where their failures become visible (`harness doctor`)."""
    try:
        util.append_jsonl(paths.journal_dir() / "hook-errors.jsonl", {
            "ts": util.iso(util.now()), "event": event,
            "error": "%s: %s" % (type(error).__name__, error),
        })
    except OSError:
        pass
