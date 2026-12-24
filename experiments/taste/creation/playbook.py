#!/usr/bin/env python3
"""Taste RSI T11 (#151): domain playbook loading and selection.

A playbook is a JSON document (`harness.taste.creation.playbook/v1`) in `playbook/`:
`name`, `title`, `load_when` (domains/tags), audience, lifetime, usage_frequency, rules and the
variant vocabulary (continue / elevate / explore).

Selection (`select_playbook(task)`):
- a domain playbook whose `load_when.domains` or `load_when.tags` matches the task's domain or
  tags is loaded (`fallback: false`);
- when none matches: `strict=True` refuses with `CreationError("playbook_missing")`; otherwise the
  `generic` playbook is loaded and `fallback: true`, `fallback_reason:
  "playbook_missing_fallback_generic"` is recorded (never silent).

Offline, stdlib only, Python 3.9 compatible.
"""
from __future__ import annotations

import os

import protocol

HERE = os.path.dirname(os.path.abspath(__file__))
PLAYBOOK_DIR = os.path.join(HERE, "playbook")
PLAYBOOK_SCHEMA = "harness.taste.creation.playbook/v1"
FALLBACK_NAME = "generic"
FALLBACK_REASON = "playbook_missing_fallback_generic"


def _load_dir(playbook_dir):
    directory = playbook_dir or PLAYBOOK_DIR
    if not os.path.isdir(directory):
        raise protocol.CreationError("playbook_dir_missing", "playbook directory not found: %s" % directory)
    books = {}
    for name in sorted(os.listdir(directory)):
        if not name.endswith(".json"):
            continue
        path = os.path.join(directory, name)
        doc = protocol.load_json(path)
        _validate(doc, path)
        books[doc["name"]] = doc
    return books


def _validate(doc, path):
    if doc.get("schema") != PLAYBOOK_SCHEMA:
        raise protocol.CreationError("invalid_playbook", "not a playbook: %s" % path, where=path)
    for field in ("name", "title", "load_when", "audience", "lifetime", "usage_frequency", "rules", "variants"):
        if field not in doc:
            raise protocol.CreationError("invalid_playbook", "playbook %s lacks %s" % (path, field), where=path)
    load_when = doc["load_when"]
    if not isinstance(load_when.get("domains"), list) or not isinstance(load_when.get("tags"), list):
        raise protocol.CreationError("invalid_playbook", "playbook %s load_when needs domains and tags lists" % path, where=path)
    for variant in ("continue", "elevate", "explore"):
        if variant not in doc["variants"]:
            raise protocol.CreationError("invalid_playbook", "playbook %s lacks variant %s" % (path, variant), where=path)


def list_playbooks(playbook_dir=None):
    return sorted(_load_dir(playbook_dir).keys())


def load_playbook(name, playbook_dir=None):
    """Load one playbook by name; refuses with `playbook_missing` when absent."""
    books = _load_dir(playbook_dir)
    if name not in books:
        raise protocol.CreationError("playbook_missing", "no playbook named %r in %s" % (name, playbook_dir or PLAYBOOK_DIR))
    return books[name]


def _matches(playbook, task):
    load_when = playbook["load_when"]
    domains = [d for d in load_when.get("domains", []) if d != "*"]
    tags = [t for t in load_when.get("tags", []) if t != "*"]
    task_domain = task.get("domain")
    task_tags = list(task.get("tags") or [])
    matched = []
    if task_domain and task_domain in domains:
        matched.append("domain:%s" % task_domain)
    for tag in task_tags:
        if tag in domains and ("domain:%s" % tag) not in matched:
            matched.append("tag-as-domain:%s" % tag)
        if tag in tags and ("tag:%s" % tag) not in matched:
            matched.append("tag:%s" % tag)
    return matched


def select_playbook(task, playbook_dir=None, strict=False):
    """Pick the domain playbook for a task.

    Returns {"playbook": <dict>, "name": str, "fallback": bool, "fallback_reason": str|None,
             "matched_on": [str], "strict": bool}.
    """
    books = _load_dir(playbook_dir)
    for name in sorted(books):
        book = books[name]
        if name == FALLBACK_NAME and book["load_when"].get("domains") == ["*"]:
            continue
        matched = _matches(book, task)
        if matched:
            return {"playbook": book, "name": name, "fallback": False, "fallback_reason": None,
                    "matched_on": matched, "strict": bool(strict)}
    if strict:
        raise protocol.CreationError(
            "playbook_missing",
            "no playbook matches task %r (domain=%r tags=%r)" % (task.get("id"), task.get("domain"), task.get("tags")),
        )
    if FALLBACK_NAME not in books:
        raise protocol.CreationError("playbook_missing", "no playbook matches and no generic fallback exists")
    return {"playbook": books[FALLBACK_NAME], "name": FALLBACK_NAME, "fallback": True,
            "fallback_reason": FALLBACK_REASON, "matched_on": [], "strict": bool(strict)}


def is_important(task, protocol_doc=None):
    """Declared importance rule: importance == 'high' or brand_critical == true."""
    rule = (protocol_doc or {}).get("playbook", {}).get("important_rule")
    if rule is not None and "brand_critical" not in rule:
        raise protocol.CreationError("invalid_protocol", "unexpected important_rule: %r" % (rule,))
    return task.get("importance") == "high" or bool(task.get("brand_critical"))
