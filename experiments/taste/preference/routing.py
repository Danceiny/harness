#!/usr/bin/env python3
"""Taste RSI T08 (#148): route an inbox feedback item by its scope into the right preference
destination.

Mirrors harness's own inbox triage scope (`personal` | `task` | `project`, or none given) as
described in `docs/concepts.md` ("Scope"):

    personal  -> user-scope preference, stored under the user's own namespace only (never the
                 project); follows the user, isolated from other users and projects.
    task      -> task_constraint for the current brief only: NOT persisted beyond the task; never
                 written to a namespace store.
    project   -> project_standard owned by the project, shared with everyone working in it;
                 isolated from other projects and never copied into public samples.
    none      -> stays in the current brief only; not persisted.

Standard library only; Python 3.9 compatible. No storage happens here: `route` decides; the
caller writes (or does not write) through `store.PreferenceStore`.
"""
from __future__ import annotations

from .model import PreferenceError

INBOX_SCOPES = ("personal", "task", "project", "none")


def normalize_scope(inbox_scope):
    """`personal` | `task` | `project` | `Personal` | `TASK` ...; None/'' -> `none`. Raises otherwise."""
    if inbox_scope is None or (isinstance(inbox_scope, str) and inbox_scope.strip() == ""):
        return "none"
    if not isinstance(inbox_scope, str):
        raise PreferenceError("invalid_scope", "inbox scope must be a string (got %r)" % (inbox_scope,))
    value = inbox_scope.strip().lower()
    if value not in INBOX_SCOPES:
        raise PreferenceError(
            "invalid_scope",
            "unknown inbox scope %r; expected one of personal, task, project (or none given)" % (inbox_scope,),
        )
    return value


def route(item, *, project_id=None, user_id=None, task_id=None):
    """Decide where an inbox feedback item goes.

    `item` is a dict with `{text, scope, kind?, polarity?, subject?, source_ref, scenes?}`; `scope`
    is the inbox triage scope (`personal` | `task` | `project` | None). Returns a plan dict:

        {
          "inbox_scope": "personal"|"task"|"project"|"none",
          "destination": "user" | "task_constraint" | "project_standard" | "current_brief_only",
          "persisted": bool,
          "preference_kind": "explicit_requirement"? | "task_constraint" | "project_standard" | None,
          "scope": "user" | "project" | None,      # namespace scope for the store
          "owner_id": ..., "project_id": ...,
          "task_id": ...,
          "ttl": "follows_user" | "current_task_only" | "shared_with_project" | "current_brief_only",
        }

    A route with `persisted: false` must not be written to the store; its content is returned as
    `current_brief_constraint` for the caller to include in that call's brief only.
    """
    if not isinstance(item, dict):
        raise PreferenceError("invalid_schema", "inbox item must be a dict")
    scope = normalize_scope(item.get("scope"))
    subject = item.get("subject")
    polarity = item.get("polarity", "prefer")
    if polarity not in ("prefer", "avoid"):
        raise PreferenceError("invalid_schema", "inbox polarity must be prefer or avoid (got %r)" % (polarity,))
    source_ref = item.get("source_ref") or item.get("id") or "inbox:unknown"
    reason = item.get("note") or item.get("reason") or item.get("text") or None
    if reason is not None and not str(reason).strip():
        reason = None
    scenes = list(item.get("scenes") or ["*"])
    kind_hint = item.get("kind")

    if scope == "personal":
        if user_id is None:
            raise PreferenceError("unauthorized", "a personal inbox item needs the user it belongs to (user_id)")
        # the user's own preference; never the project's. A concrete feedback item about how the
        # user wants work done is an explicit requirement from the user's message unless marked inferred.
        pref_kind = "inferred_preference" if kind_hint == "inferred_preference" else "explicit_requirement"
        plan = {
            "inbox_scope": "personal",
            "destination": "user",
            "persisted": True,
            "preference_kind": pref_kind,
            "scope": "user",
            "owner_id": user_id,
            "project_id": project_id if project_id is not None else "*",
            "task_id": None,
            "ttl": "follows_user",
            "subject": subject,
            "polarity": polarity,
            "scenes": scenes,
            "source": {"kind": "inbox_feedback", "ref": source_ref, "note": reason} if reason else {"kind": "inbox_feedback", "ref": source_ref},
            "reason": reason,
        }
        return plan

    if scope == "task":
        if project_id is None:
            raise PreferenceError("invalid_schema", "a task-scoped inbox item needs the current project_id")
        if task_id is None and item.get("task_id") is None:
            raise PreferenceError("invalid_schema", "a task-scoped inbox item needs the current task_id")
        task = item.get("task_id") or task_id
        plan = {
            "inbox_scope": "task",
            "destination": "task_constraint",
            "persisted": False,
            "preference_kind": "task_constraint",
            "scope": None,
            "owner_id": None,
            "project_id": project_id,
            "task_id": task,
            "ttl": "current_task_only",
            "subject": subject,
            "polarity": polarity,
            "scenes": scenes,
            "source": {"kind": "inbox_feedback", "ref": source_ref, "note": reason} if reason else {"kind": "inbox_feedback", "ref": source_ref},
            "reason": reason,
            "current_brief_constraint": {
                "kind": "task_constraint",
                "subject": subject if subject is not None else "*",
                "polarity": polarity,
                "task_id": task,
                "ref": source_ref,
                "reason": reason,
            },
        }
        return plan

    if scope == "project":
        if project_id is None:
            raise PreferenceError("invalid_schema", "a project-scoped inbox item needs the current project_id")
        plan = {
            "inbox_scope": "project",
            "destination": "project_standard",
            "persisted": True,
            "preference_kind": "project_standard",
            "scope": "project",
            "owner_id": project_id,
            "project_id": project_id,
            "task_id": None,
            "ttl": "shared_with_project",
            "subject": subject,
            "polarity": polarity,
            "scenes": scenes,
            "source": {"kind": "inbox_feedback", "ref": source_ref, "note": reason} if reason else {"kind": "inbox_feedback", "ref": source_ref},
            "reason": reason,
        }
        return plan

    # scope == "none": stays in the current brief only, never persisted.
    plan = {
        "inbox_scope": "none",
        "destination": "current_brief_only",
        "persisted": False,
        "preference_kind": None,
        "scope": None,
        "owner_id": None,
        "project_id": project_id,
        "task_id": task_id,
        "ttl": "current_brief_only",
        "subject": subject,
        "polarity": polarity,
        "scenes": scenes,
        "source": {"kind": "inbox_feedback", "ref": source_ref, "note": reason} if reason else {"kind": "inbox_feedback", "ref": source_ref},
        "reason": reason,
        "current_brief_constraint": {
            "kind": "explicit_requirement",
            "subject": subject if subject is not None else "*",
            "polarity": polarity,
            "ref": source_ref,
            "reason": reason,
        },
    }
    return plan


def apply_route(store, plan, *, now, authorized=True, authorization_ref=None, synthetic=True):
    """Persist a route plan through `store` when it says `persisted: true`; never when false.

    Returns `{"stored": bool, "record": ...|None, "plan": plan}`. A non-persisted plan (task scope
    or no scope) returns `stored: false` without touching the store.
    """
    if not plan.get("persisted"):
        return {"stored": False, "record": None, "plan": plan}
    record = store.record_preference(
        subject=plan["subject"],
        kind=plan["preference_kind"],
        polarity=plan["polarity"],
        source=plan["source"],
        now=now,
        scope=plan["scope"],
        owner_id=plan["owner_id"],
        project_id=plan["project_id"],
        scenes=plan["scenes"],
        authorized=authorized,
        authorization_ref=authorization_ref,
        reason=plan.get("reason"),
        synthetic=synthetic,
    )
    return {"stored": True, "record": record, "plan": plan}
