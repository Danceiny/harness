#!/usr/bin/env python3
"""Taste RSI T11 (#151): profile loading via the T08 preference store (consumed unchanged).

A synthetic profile (one user `u1`, one project `proj-a`) is loaded into a temporary
`PreferenceStore` (T08 `experiments/taste/preference/store.py`) from the frozen fixtures in
`tasks/preferences.json`; the brief builder asks T08's `store.brief(...)` for what may influence
the current brief at `now`.

- authorized=True: T08 returns explicit_requirement, task_constraint, project_standard and
  inferred_preference sections in precedence order (inferred ones carry confidence and are soft).
- authorized=False: T08 does not read the store at all (`read_stored: false`) and returns only the
  current call's constraints; the brief then takes the no-profile path.

Nothing here touches the real ~/.harness: the store lives in a temporary directory that is
removed after reading. Offline, stdlib only, Python 3.9 compatible.
"""
from __future__ import annotations

import os
import shutil
import sys
import tempfile

import protocol

HERE = os.path.dirname(os.path.abspath(__file__))
TASTE_DIR = os.path.dirname(HERE)
PREFERENCE_DIR = os.path.join(TASTE_DIR, "preference")
if TASTE_DIR not in sys.path:
    sys.path.insert(0, TASTE_DIR)

PREFERENCES_FIXTURE = os.path.join(HERE, "tasks", "preferences.json")


def load_fixture(path=None):
    return protocol.load_json(path or PREFERENCES_FIXTURE)


class ProfileReader:
    """One T08 store in a temp directory, read for many tasks (created once, removed on close)."""

    def __init__(self, profile_fixture=None):
        self.fixture = profile_fixture or load_fixture()
        self.root = tempfile.mkdtemp(prefix="taste-creation-pref-")
        from preference.store import PreferenceStore  # noqa: E402

        self.store = PreferenceStore(self.root)
        for record in self.fixture.get("preferences", []):
            params = dict(record)
            params.pop("id", None)
            self.store.record_preference(**params)
        self._cache = {}

    def brief(self, now, authorized=True, task_id=None, current_constraints=None):
        key = (now, bool(authorized), task_id, protocol.canonical_json(current_constraints or []))
        if key in self._cache:
            return self._cache[key]
        report = self.store.brief(
            self.fixture.get("scene", "web_hero"),
            self.fixture.get("project_id", "proj-a"),
            self.fixture.get("user_id", "u1"),
            now=now,
            authorized=bool(authorized),
            task_id=task_id,
            current_constraints=current_constraints,
        )
        report = dict(report)
        report["preference_ids"] = [item["id"] for item in report.get("items", [])]
        self._cache[key] = report
        return report

    def close(self):
        shutil.rmtree(self.root, ignore_errors=True)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()
        return False


_SHARED_READERS = {}


def shared_reader(profile_fixture=None):
    """One ProfileReader per fixture per process (the fixture is frozen and read-only).

    Building the T08 store writes five records with fsync; reusing the reader keeps repeated
    runs fast. The temp directory is removed at process exit (and never touches ~/.harness).
    """
    import atexit

    fixture = profile_fixture or load_fixture()
    key = protocol.canonical_digest(fixture)
    if key not in _SHARED_READERS:
        reader = ProfileReader(fixture)
        _SHARED_READERS[key] = reader
        atexit.register(reader.close)
    return _SHARED_READERS[key]


def load_profile(profile_fixture, now, authorized=True, task_id=None, current_constraints=None):
    """Build a T08 store from the fixture and return its `brief(...)` report.

    Returns {"authorized": bool, "read_stored": bool, "stored_preferences_read": int,
             "sections": {...}, "items": [...], "exploration_candidates": [...], "excluded": {...},
             "preference_ids": [...]}.
    """
    fixture = profile_fixture or {}
    # Import T08 lazily so importing this module never needs the store on disk.
    from preference.store import PreferenceStore  # noqa: E402

    root = tempfile.mkdtemp(prefix="taste-creation-pref-")
    try:
        store = PreferenceStore(root)
        for record in fixture.get("preferences", []):
            params = dict(record)
            params.pop("id", None)
            store.record_preference(**params)
        report = store.brief(
            fixture.get("scene", "web_hero"),
            fixture.get("project_id", "proj-a"),
            fixture.get("user_id", "u1"),
            now=now,
            authorized=bool(authorized),
            task_id=task_id,
            current_constraints=current_constraints,
        )
        report = dict(report)
        report["preference_ids"] = [item["id"] for item in report.get("items", [])]
        return report
    finally:
        shutil.rmtree(root, ignore_errors=True)


def select_preferences(profile_report, authorized=True):
    """What may enter a brief as `preferences` and what is excluded from a no-profile brief.

    Returns {"authorized": bool, "preferences": [...], "stored_read": bool,
             "stored_preferences_read": int, "excluded_reason": str|None}.
    """
    if not authorized:
        return {
            "authorized": False,
            "preferences": [],
            "stored_read": False,
            "stored_preferences_read": 0,
            "excluded_reason": "profile_not_authorized: no stored preference is read; the brief uses the current task's explicit constraints only",
        }
    preferences = []
    for item in profile_report.get("items", []):
        entry = {
            "id": item["id"],
            "subject": item["subject"],
            "kind": item["kind"],
            "polarity": item["polarity"],
            "scope": item["scope"],
            "origin": item.get("origin"),
            "source": item.get("source"),
            "reason": item.get("reason"),
            "soft": item["kind"] == "inferred_preference",
        }
        if item["kind"] == "inferred_preference":
            entry["confidence"] = item.get("confidence")
            entry["effective_confidence"] = item.get("effective_confidence")
        preferences.append(entry)
    return {
        "authorized": True,
        "preferences": preferences,
        "stored_read": bool(profile_report.get("read_stored")),
        "stored_preferences_read": int(profile_report.get("stored_preferences_read", 0)),
        "excluded_reason": None,
    }
