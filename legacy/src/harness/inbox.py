"""The human's messages, kept and modelled.

In a long conversation an agent forgets what it was told an hour ago. Here every
human message is logged the moment it arrives (by the prompt hook) and stays
"new" until the agent says what it is — a task, a change to one, a question, a
decision, feedback, a stop — and which task it belongs to. Nothing the human
said is silently dropped.

The log is an append-only JSONL file in the engineer home: messages can hold
anything a person types, so they are archived locally and never committed.
"""
from __future__ import annotations

from . import config, journal, paths, util

KINDS = ("task", "change", "question", "decision", "feedback", "stop", "other")
OWN_MARK = "[harness]"  # text the harness itself fed back is not a human message


def _path(project):
    return paths.inbox_file(project.id)


def _replay(project) -> dict:
    """Message id -> current record, in arrival order."""
    messages: dict = {}
    for event in util.read_jsonl(_path(project)):
        ident = event.get("id")
        if not ident:
            continue
        if event.get("ev") == "msg":
            messages[ident] = {
                "id": ident, "at": event.get("at", ""), "text": event.get("text", ""),
                "session": event.get("session", ""), "source": event.get("source", ""),
                "digest": event.get("digest", ""), "kind": "", "task": "", "note": "",
                "triaged_at": "",
            }
        elif event.get("ev") == "triage" and ident in messages:
            messages[ident].update({
                "kind": event.get("kind", ""), "task": event.get("task", ""),
                "note": event.get("note", ""), "triaged_at": event.get("at", ""),
            })
    return messages


def add(project, text: str, session: str = "", source: str = "prompt") -> dict | None:
    """Log one human message; returns None for empty text, echoes of our own, or repeats."""
    text = (text or "").strip()
    if not text or text.startswith(OWN_MARK):
        return None
    limit = int(config.load_engineer()["inbox"].get("max_chars") or 4000)
    fingerprint = util.digest(text)
    path = _path(project)
    with util.locked(path):
        messages = _replay(project)
        if messages:
            last = list(messages.values())[-1]
            # Some tools fire the prompt hook twice for one submission.
            if last["digest"] == fingerprint and last["session"] == session:
                age = (util.now() - util.parse_iso(last["at"])).total_seconds()
                if age < 5:
                    return None
        # One past the highest id seen, not a count: a damaged line must not make two messages share an id.
        number = 1 + max((int(ident[2:]) for ident in messages if ident[2:].isdigit()), default=0)
        record = {
            "ev": "msg", "id": "M-%d" % number, "at": util.iso(util.now()),
            "text": util.truncate(text, limit), "digest": fingerprint,
            "session": session, "source": source,
        }
        util.append_jsonl(path, record)
    return record


def triage(project, ident: str, kind: str, task: str = "", note: str = "") -> dict:
    if kind not in KINDS:
        raise util.HarnessError("kind must be one of: %s" % ", ".join(KINDS))
    path = _path(project)
    with util.locked(path):
        messages = _replay(project)
        if ident not in messages:
            raise util.HarnessError("no message %s (see `harness inbox list`)" % ident)
        util.append_jsonl(path, {
            "ev": "triage", "id": ident, "at": util.iso(util.now()),
            "kind": kind, "task": task, "note": note,
        })
    journal.log("inbox.triage", project=project, id=ident, message_kind=kind, task=task)
    record = messages[ident]
    record.update({"kind": kind, "task": task, "note": note})
    return record


def messages(project) -> list:
    return list(_replay(project).values())


def untriaged(project, session: str | None = None) -> list:
    """Messages nobody has said the meaning of yet.

    With ``session``: the ones that session answers for — its own, and those logged
    without a session. What other sessions left behind is theirs (and shows in the
    brief), so one stuck conversation does not hold every other one up.
    """
    return [message for message in messages(project) if not message["kind"]
            and (session is None or message.get("session") in ("", session))]


def get(project, ident: str) -> dict:
    found = _replay(project).get(ident)
    if not found:
        raise util.HarnessError("no message %s (see `harness inbox list`)" % ident)
    return found
