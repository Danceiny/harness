"""Long memory and lessons: what should outlive a conversation.

**Memory** is one Markdown file per fact under ``$HARNESS_HOME/memory/`` — the
human's preferences, corrections, project constraints, pointers. It belongs to
the engineer, not to a model or an agent tool, so it survives switching either.

**Lessons** are the engineer's own mistakes, written down the moment they are
understood. A lesson that comes back a second time is no longer a note: it is
promoted into a check that the Definition of Done runs, and the prose is
retired. That is how the engineer improves instead of merely remembering.
"""
from __future__ import annotations

import re
from pathlib import Path

from . import journal, paths, toml_compat, util

TYPES = ("user", "feedback", "project", "reference")
EVERYWHERE = "*"


# --- memory ----------------------------------------------------------------------------

def _memory_path(name: str) -> Path:
    return paths.memory_dir() / (name + ".md")


def _parse(path: Path) -> dict | None:
    try:
        text = path.read_text(encoding="utf-8")
    except OSError:
        return None
    meta = {"name": path.stem, "type": "project", "project": EVERYWHERE, "created": "", "updated": "", "source": ""}
    body = text
    if text.startswith("---\n"):
        head, separator, rest = text[4:].partition("\n---")
        if separator:
            for line in head.splitlines():
                key, colon, value = line.partition(":")
                if colon and key.strip() in meta:
                    meta[key.strip()] = value.strip()
            body = rest.lstrip("\n")
    meta["text"] = body.strip()
    meta["path"] = str(path)
    return meta


def _render(meta: dict) -> str:
    head = ["---"]
    for key in ("name", "type", "project", "created", "updated", "source"):
        if meta.get(key):
            head.append("%s: %s" % (key, " ".join(str(meta[key]).split())))  # one line each, whatever came in
    head.append("---")
    return "\n".join(head) + "\n\n" + meta["text"].strip() + "\n"


def remember(text: str, kind: str = "project", name: str = "", project_id: str = EVERYWHERE,
             source: str = "") -> dict:
    """Add a memory. A name that is given replaces the memory of that name; a name
    harness makes up never replaces a different fact."""
    text = (text or "").strip()
    if not text:
        raise util.HarnessError("a memory needs text: the fact, and for feedback the why and when to apply it")
    if kind not in TYPES:
        raise util.HarnessError("type must be one of: %s" % ", ".join(TYPES))
    given = bool(name.strip())
    name = base = util.slugify(name or util.one_line(text, 48), 60)
    path = _memory_path(name)
    existing = _parse(path) if path.is_file() else None
    serial = 1
    while not given and existing is not None and existing["text"] != text:
        # Two facts that begin alike: keep both.
        serial += 1
        name = "%s-%d" % (base, serial)
        path = _memory_path(name)
        existing = _parse(path) if path.is_file() else None
    moment = util.iso(util.now())
    meta = {
        "name": name, "type": kind, "project": project_id or EVERYWHERE,
        "created": (existing or {}).get("created") or moment, "updated": moment,
        "source": source or (existing or {}).get("source", ""), "text": text,
    }
    util.atomic_write(path, _render(meta), mode=0o600)
    journal.log("memory.add", name=name, memory_type=kind, project_id=meta["project"], replaced=bool(existing))
    meta["path"] = str(path)
    meta["mirror"] = _mirror(meta)
    return meta


def _mirror(meta: dict) -> str:
    """Send the memory to OpenViking when it is configured. '' when not in use; never raises."""
    from . import openviking

    try:
        if not openviking.enabled():
            return ""
        openviking.remember(meta["text"], meta["type"], meta["project"], meta["name"])
        return "sent to OpenViking"
    except util.HarnessError as exc:
        return "not sent to OpenViking: %s" % exc


def memories(project_id: str | None = None, kind: str = "") -> list:
    directory = paths.memory_dir()
    out = []
    if directory.is_dir():
        for path in sorted(directory.glob("*.md")):
            meta = _parse(path)
            if meta is None:
                continue
            if kind and meta["type"] != kind:
                continue
            if project_id is not None and meta["project"] not in (EVERYWHERE, project_id):
                continue
            out.append(meta)
    return out


def recall(name: str) -> dict:
    path = _memory_path(name)
    meta = _parse(path) if path.is_file() else None
    if meta is None:
        raise util.HarnessError("no memory named %s (see `harness memory list`)" % name)
    return meta


def forget(name: str) -> None:
    path = _memory_path(name)
    if not path.is_file():
        raise util.HarnessError("no memory named %s" % name)
    path.unlink()
    journal.log("memory.rm", name=name)


def search(query: str, project_id: str | None = None) -> list:
    """Memories ranked by how many query words they contain."""
    words = [word for word in re.split(r"\s+", query.lower()) if word]
    scored = []
    for meta in memories(project_id):
        haystack = (meta["name"] + " " + meta["text"]).lower()
        score = sum(haystack.count(word) for word in words)
        if score:
            scored.append((score, meta["updated"], meta))
    scored.sort(key=lambda item: (item[0], item[1]), reverse=True)
    return [meta for _score, _updated, meta in scored]


_BRIEF_ORDER = {"feedback": 0, "project": 1, "user": 2, "reference": 3}


def for_brief(project_id: str, limit: int = 4, max_chars: int = 480) -> list:
    """The few memories worth putting in front of the agent at the start of a session."""
    candidates = memories(project_id)
    candidates.sort(key=lambda meta: (_BRIEF_ORDER.get(meta["type"], 9),
                                      0 if meta["project"] == project_id else 1,
                                      _negated(meta["updated"])))
    lines, used = [], 0
    for meta in candidates[:limit * 2]:
        line = util.one_line(meta["text"], 150)
        if used + len(line) > max_chars or len(lines) >= limit:
            break
        lines.append("%s (%s)" % (line, meta["name"]))
        used += len(line)
    return lines


def _negated(stamp: str) -> str:
    """Sort key that puts newer ISO stamps first inside an ascending sort."""
    return "".join(chr(255 - ord(char)) if ord(char) < 255 else char for char in stamp)


# --- lessons ---------------------------------------------------------------------------

def _lessons_replay() -> dict:
    lessons: dict = {}
    for event in util.read_jsonl(paths.lessons_file()):
        ident = event.get("id")
        kind = event.get("ev")
        if kind == "add" and ident:
            lessons[ident] = {
                "id": ident, "text": event.get("text", ""), "project": event.get("project", EVERYWHERE),
                "digest": event.get("digest", ""), "created": event.get("at", ""), "last": event.get("at", ""),
                "count": 1, "promoted": "", "task": event.get("task", ""),
            }
        elif kind == "again" and ident in lessons:
            lessons[ident]["count"] += 1
            lessons[ident]["last"] = event.get("at", "")
        elif kind == "promote" and ident in lessons:
            lessons[ident]["promoted"] = event.get("item", "") or "yes"
        elif kind == "rm" and ident in lessons:
            del lessons[ident]
    return lessons


def _lesson_digest(text: str) -> str:
    return util.digest(re.sub(r"[\W_]+", " ", text.lower()).strip(), 16)


def learn(text: str, project_id: str = EVERYWHERE, same: str = "", task: str = "") -> tuple:
    """Record a lesson. Returns (lesson, recurred): recurred lessons are due for promotion."""
    text = util.one_line(text or "", 400)
    path = paths.lessons_file()
    with util.locked(path):
        lessons = _lessons_replay()
        target = None
        if same:
            if same not in lessons:
                raise util.HarnessError("no lesson %s (see `harness lesson list`)" % same)
            target = lessons[same]
        elif text:
            fingerprint = _lesson_digest(text)
            for lesson in lessons.values():
                if lesson["digest"] == fingerprint and lesson["project"] in (EVERYWHERE, project_id):
                    target = lesson
                    break
        if target is not None:
            util.append_jsonl(path, {"ev": "again", "id": target["id"], "at": util.iso(util.now())})
            target["count"] += 1
            journal.log("lesson.again", lesson=target["id"], count=target["count"])
            return target, True
        if not text:
            raise util.HarnessError("a lesson needs text: what went wrong and the rule that prevents it")
        number = 1 + max([int(ident.split("-")[1]) for ident in lessons if ident.split("-")[1].isdigit()] or [0])
        # ids are never reused, even after a removal
        for event in util.read_jsonl(path):
            ident = str(event.get("id", ""))
            if ident.startswith("L-") and ident[2:].isdigit():
                number = max(number, int(ident[2:]) + 1)
        lesson = {"ev": "add", "id": "L-%d" % number, "at": util.iso(util.now()), "text": text,
                  "project": project_id or EVERYWHERE, "digest": _lesson_digest(text), "task": task}
        util.append_jsonl(path, lesson)
    journal.log("lesson.add", lesson=lesson["id"], project_id=lesson["project"])
    return _lessons_replay()[lesson["id"]], False


def lessons(project_id: str | None = None, include_promoted: bool = True) -> list:
    out = []
    for lesson in _lessons_replay().values():
        if project_id is not None and lesson["project"] not in (EVERYWHERE, project_id):
            continue
        if lesson["promoted"] and not include_promoted:
            continue
        out.append(lesson)
    out.sort(key=lambda lesson: (-lesson["count"], _negated(lesson["last"])))
    return out


def unlearn(lesson_id: str) -> None:
    path = paths.lessons_file()
    with util.locked(path):
        if lesson_id not in _lessons_replay():
            raise util.HarnessError("no lesson %s" % lesson_id)
        util.append_jsonl(path, {"ev": "rm", "id": lesson_id, "at": util.iso(util.now())})


def promote(project, lesson_id: str, command: str, item_id: str = "", text: str = "", when=()) -> dict:
    """Turn a lesson into a Definition-of-Done check in the project contract."""
    all_lessons = _lessons_replay()
    if lesson_id not in all_lessons:
        raise util.HarnessError("no lesson %s (see `harness lesson list`)" % lesson_id)
    lesson = all_lessons[lesson_id]
    if lesson["promoted"]:
        raise util.HarnessError("lesson %s is already the check %s" % (lesson_id, lesson["promoted"]))
    command = (command or "").strip()
    if not command:
        raise util.HarnessError("promotion needs --check \"<command that fails when the mistake is made>\"")
    item_id = util.slugify(item_id or "lesson-%s" % lesson_id.lower().replace("l-", ""), 40)
    existing = {str(item.get("id")) for item in project.config["dod"].get("item") or []}
    if item_id in existing:
        raise util.HarnessError("the project already has a DoD item %s; pick another --id" % item_id)
    values = {"id": item_id, "text": text or lesson["text"], "run": command}
    if when:
        values["when"] = list(when)
    block = "\n# Promoted from lesson %s on %s.\n%s" % (
        lesson_id, util.now().strftime("%Y-%m-%d"), toml_compat.format_table("dod.item", values, array=True))
    current = project.config_path.read_text(encoding="utf-8")
    util.atomic_write(project.config_path, current.rstrip("\n") + "\n" + block)
    project._config = None  # the contract changed: reload on next use
    util.append_jsonl(paths.lessons_file(), {"ev": "promote", "id": lesson_id, "at": util.iso(util.now()),
                                             "item": item_id, "project": project.id})
    journal.log("lesson.promote", project=project, lesson=lesson_id, item=item_id, check=command)
    return values


def for_brief_lessons(project_id: str, limit: int = 3) -> list:
    return ["%s%s (%s)" % (util.one_line(lesson["text"], 140),
                           " — seen %d times: promote it to a check" % lesson["count"] if lesson["count"] > 1 else "",
                           lesson["id"])
            for lesson in lessons(project_id, include_promoted=False)[:limit]]
