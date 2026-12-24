#!/usr/bin/env python3
"""Taste RSI T08 (#148): CLI for the isolated preference / exposure store.

Standard library only (Python 3.9 compatible); offline only — no network, no model calls, no
wall clock (every subcommand takes `--now <instant>`), never the real ~/.harness.

Subcommands:
  record-preference  store a preference (explicit_requirement | task_constraint | project_standard | inferred_preference)
  record-exposure    store an exposure event (shown | selected | modified | rejected | generated)
  revoke             revoke a preference immediately
  reexplore          clear suppression for a subject/scene and open a new exploration window
  brief              what may influence the current brief (authorized or not)
  exposure           per-scene exposure score, rejection signal and fatigue assessment
  route              route an inbox feedback item by its scope (personal | task | project | none)
  record-judgment    store an independent professional judgment
  score              read the independent professional score of a work
  validate           validate record JSON files against the T08 schemas
"""
from __future__ import annotations

import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if __package__ in (None, ""):
    # Run directly as `python3 -B experiments/taste/preference/pref.py`.
    sys.path.insert(0, os.path.dirname(HERE))
    from preference import exposure as exposure_mod  # noqa: E402
    from preference import model, routing  # noqa: E402
    from preference.model import PreferenceError, parse_instant  # noqa: E402
    from preference.store import PreferenceStore  # noqa: E402
else:
    from . import exposure as exposure_mod  # noqa: E402
    from . import model, routing  # noqa: E402
    from .model import PreferenceError, parse_instant  # noqa: E402
    from .store import PreferenceStore  # noqa: E402


def _emit(obj, as_json):
    if as_json:
        print(json.dumps(obj, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        print(model.canonical_json(obj))


def _fail(exc, as_json):
    if as_json:
        _emit({"ok": False, "error": exc.as_dict()}, True)
    else:
        print("not ok - %s: %s" % (exc.code, exc.message))
    return 1


def _source(kind, ref, note=None):
    out = {"kind": kind, "ref": ref}
    if note:
        out["note"] = note
    return out


def _open_store(args):
    if not args.store:
        raise PreferenceError("missing_store", "--store <dir> is required (a temp dir in tests; never ~/.harness)")
    return PreferenceStore(args.store)


def cmd_record_preference(args):
    try:
        store = _open_store(args)
        decay = None
        if args.half_life_days is not None:
            decay = {
                "mode": "exponential",
                "half_life_days": args.half_life_days,
                "min_confidence": args.min_confidence if args.min_confidence is not None else model.DEFAULT_MIN_CONFIDENCE,
            }
        elif args.kind == "inferred_preference":
            decay = {
                "mode": "exponential",
                "half_life_days": model.DEFAULT_HALF_LIFE_DAYS,
                "min_confidence": args.min_confidence if args.min_confidence is not None else model.DEFAULT_MIN_CONFIDENCE,
            }
        record = store.record_preference(
            subject=args.subject,
            kind=args.kind,
            polarity=args.polarity,
            source=_source(args.source_kind, args.source_ref, args.source_note),
            now=args.now,
            scope=args.scope,
            owner_id=args.owner,
            project_id=args.project,
            scenes=args.scene,
            authorized=not args.unauthorized,
            authorization_ref=args.authorization_ref,
            expires_at=args.expires_at,
            decay=decay,
            task_id=args.task,
            confidence=args.confidence,
            reason=args.reason,
            acting_user_id=args.acting_user,
            acting_project_id=args.acting_project,
        )
    except PreferenceError as exc:
        return _fail(exc, args.json)
    _emit(record, args.json)
    return 0


def cmd_record_exposure(args):
    try:
        store = _open_store(args)
        decay = None
        if args.half_life_days is not None:
            decay = {"mode": "exponential", "half_life_days": args.half_life_days}
        context = {"project": args.context_project or (args.project if args.project and args.project != "*" else "public")}
        if args.context_task:
            context["task"] = args.context_task
        record = store.record_exposure(
            subject=args.subject,
            scene=args.scene,
            shown_at=args.shown_at or args.now,
            action=args.action,
            source=_source(args.source_kind, args.source_ref, args.source_note),
            now=args.now,
            scope=args.scope,
            owner_id=args.owner,
            project_id=args.project,
            context=context,
            reason=args.reason,
            decay=decay,
            confidence=args.confidence,
            brand_consistent=args.brand_consistent,
            authorized=not args.unauthorized,
            authorization_ref=args.authorization_ref,
            acting_user_id=args.acting_user,
            acting_project_id=args.acting_project,
        )
    except PreferenceError as exc:
        return _fail(exc, args.json)
    _emit(record, args.json)
    return 0


def cmd_revoke(args):
    try:
        store = _open_store(args)
        record = store.revoke(
            args.id,
            args.reason,
            args.now,
            scope=args.scope,
            owner_id=args.owner,
            project_id=args.project,
            acting_user_id=args.acting_user,
            acting_project_id=args.acting_project,
        )
    except PreferenceError as exc:
        return _fail(exc, args.json)
    _emit(record, args.json)
    return 0


def cmd_reexplore(args):
    try:
        store = _open_store(args)
        result = store.reexplore(
            args.subject,
            args.scene,
            args.now,
            scope=args.scope,
            owner_id=args.owner,
            project_id=args.project,
            reason=args.reason or "re-exploration after revocation",
            revoked_preference_id=args.revoked_preference,
            acting_user_id=args.acting_user,
            acting_project_id=args.acting_project,
            authorized=not args.unauthorized,
            authorization_ref=args.authorization_ref,
        )
    except PreferenceError as exc:
        return _fail(exc, args.json)
    _emit(result, args.json)
    return 0


def cmd_brief(args):
    try:
        store = _open_store(args)
        constraints = []
        for raw in args.constraint or []:
            # "subject=prefer" or "subject:kind=avoid"
            text = raw
            kind = "explicit_requirement"
            if ":" in text.split("=", 1)[0]:
                kind, text = text.split(":", 1)
            if "=" in text:
                subject, polarity = text.split("=", 1)
            else:
                subject, polarity = text, "prefer"
            constraints.append({"subject": subject, "polarity": polarity, "kind": kind})
        report = store.brief(
            args.scene,
            args.project,
            args.user,
            now=args.now,
            authorized=not args.unauthorized,
            task_id=args.task,
            current_constraints=constraints,
        )
    except PreferenceError as exc:
        return _fail(exc, args.json)
    _emit(report, args.json)
    return 0


def cmd_exposure(args):
    try:
        store = _open_store(args)
        if args.scope is not None:
            score = store.exposure_score(
                args.subject, args.scene, args.now, scope=args.scope, owner_id=args.owner, project_id=args.project
            )
            result = {"subject": args.subject, "scene": args.scene, "now": args.now, "scope": args.scope, "exposure_score": score}
        else:
            result = store.exposure(args.subject, args.scene, args.now, user_id=args.user or args.owner, project_id=args.project or args.acting_project)
    except PreferenceError as exc:
        return _fail(exc, args.json)
    _emit(result, args.json)
    return 0


def cmd_route(args):
    try:
        item = {
            "text": args.text,
            "scope": args.inbox_scope,
            "subject": args.subject,
            "polarity": args.polarity,
            "source_ref": args.source_ref,
            "note": args.note,
        }
        plan = routing.route(item, project_id=args.project, user_id=args.user, task_id=args.task)
        result = {"plan": plan}
        if args.apply:
            store = _open_store(args)
            result["applied"] = routing.apply_route(
                store,
                plan,
                now=args.now,
                authorized=not args.unauthorized,
                authorization_ref=args.authorization_ref,
            )
        result["store_touched"] = bool(args.apply and plan["persisted"])
    except PreferenceError as exc:
        return _fail(exc, args.json)
    _emit(result, args.json)
    return 0


def cmd_record_judgment(args):
    try:
        store = _open_store(args)
        record = store.record_judgment(
            subject=args.subject,
            metric=args.metric,
            score=args.score,
            judges=args.judge,
            blind=not args.unblind,
            basis=args.basis,
            recorded_at=args.recorded_at or args.now,
            source=_source("independent_judge", args.source_ref or "judge:panel"),
        )
    except PreferenceError as exc:
        return _fail(exc, args.json)
    _emit(record, args.json)
    return 0


def cmd_score(args):
    try:
        store = _open_store(args)
        result = store.professional_score(args.subject)
    except PreferenceError as exc:
        return _fail(exc, args.json)
    _emit(result, args.json)
    return 0


def cmd_validate(args):
    ok = 0
    failures = 0
    for path in args.files:
        try:
            schema_id = model.validate_file(path)
            ok += 1
            print("ok - %s: %s" % (path, schema_id))
        except PreferenceError as exc:
            failures += 1
            print("not ok - %s: %s: %s" % (path, exc.code, exc.message))
    print("validate: %d/%d ok" % (ok, len(args.files)))
    return 0 if failures == 0 else 1


def _add_store_options(parser):
    parser.add_argument("--store", required=True, help="store directory (a temp dir in tests; never ~/.harness)")
    parser.add_argument("--now", required=True, help="RFC 3339 instant used as the clock (no wall clock)")
    parser.add_argument("--json", action="store_true", help="pretty JSON output")


def _add_scope_options(parser):
    parser.add_argument("--scope", choices=["user", "project", "public_sample"], default="user")
    parser.add_argument("--owner", default=None, help="user id (user scope) or project id (project scope)")
    parser.add_argument("--project", default=None, help="project slug, or '*' for a user preference across projects")
    parser.add_argument("--acting-user", default=None, help="the user performing the call (isolation guard)")
    parser.add_argument("--acting-project", default=None, help="the project the call runs in (isolation guard)")
    parser.add_argument("--unauthorized", action="store_true", help="refuse on purpose (tests)")
    parser.add_argument("--authorization-ref", default=None, help="authorization reference")
    parser.add_argument("--half-life-days", type=float, default=None)


def build_parser():
    parser = argparse.ArgumentParser(prog="pref.py", description="Taste RSI T08 isolated preference / exposure CLI")
    sub = parser.add_subparsers(dest="command")

    p = sub.add_parser("record-preference", help="store a preference record")
    _add_store_options(p)
    _add_scope_options(p)
    p.add_argument("--subject", required=True)
    p.add_argument("--kind", required=True, choices=list(model.PREFERENCE_KINDS))
    p.add_argument("--polarity", choices=list(model.POLARITIES), default="prefer")
    p.add_argument("--source-kind", default="test")
    p.add_argument("--source-ref", required=True)
    p.add_argument("--source-note", default=None)
    p.add_argument("--scene", action="append", default=None)
    p.add_argument("--task", default=None)
    p.add_argument("--confidence", type=float, default=None)
    p.add_argument("--expires-at", default=None)
    p.add_argument("--min-confidence", type=float, default=None)
    p.add_argument("--reason", default=None)
    p.set_defaults(func=cmd_record_preference)

    p = sub.add_parser("record-exposure", help="store an exposure event")
    _add_store_options(p)
    _add_scope_options(p)
    p.add_argument("--subject", required=True)
    p.add_argument("--scene", required=True)
    p.add_argument("--action", required=True, choices=list(model.EXPOSURE_ACTIONS))
    p.add_argument("--shown-at", default=None)
    p.add_argument("--reason", default=None)
    p.add_argument("--source-kind", default="test")
    p.add_argument("--source-ref", required=True)
    p.add_argument("--source-note", default=None)
    p.add_argument("--confidence", type=float, default=None)
    p.add_argument("--brand-consistent", action="store_true")
    p.add_argument("--context-project", default=None)
    p.add_argument("--context-task", default=None)
    p.set_defaults(func=cmd_record_exposure)

    p = sub.add_parser("revoke", help="revoke a preference immediately")
    _add_store_options(p)
    p.add_argument("--id", required=True)
    p.add_argument("--reason", required=True)
    p.add_argument("--scope", choices=["user", "project", "public_sample"], default=None)
    p.add_argument("--owner", default=None)
    p.add_argument("--project", default=None)
    p.add_argument("--acting-user", default=None)
    p.add_argument("--acting-project", default=None)
    p.set_defaults(func=cmd_revoke)

    p = sub.add_parser("reexplore", help="clear suppression and open a new exploration window")
    _add_store_options(p)
    p.add_argument("--subject", required=True)
    p.add_argument("--scene", required=True)
    p.add_argument("--reason", default=None)
    p.add_argument("--revoked-preference", default=None)
    p.add_argument("--scope", choices=["user", "project", "public_sample"], default="user")
    p.add_argument("--owner", default=None)
    p.add_argument("--project", default=None)
    p.add_argument("--acting-user", default=None)
    p.add_argument("--acting-project", default=None)
    p.add_argument("--unauthorized", action="store_true")
    p.add_argument("--authorization-ref", default=None)
    p.set_defaults(func=cmd_reexplore)

    p = sub.add_parser("brief", help="what may influence the current brief")
    p.add_argument("--store", required=True)
    p.add_argument("--now", required=True)
    p.add_argument("--json", action="store_true")
    p.add_argument("--scene", required=True)
    p.add_argument("--project", default=None)
    p.add_argument("--user", default=None)
    p.add_argument("--task", default=None)
    p.add_argument("--unauthorized", action="store_true")
    p.add_argument("--constraint", action="append", default=None, help="current-call constraint, e.g. 'glassmorphism=prefer'")
    p.set_defaults(func=cmd_brief)

    p = sub.add_parser("exposure", help="per-scene exposure score, rejection signal and fatigue")
    p.add_argument("--store", required=True)
    p.add_argument("--now", required=True)
    p.add_argument("--json", action="store_true")
    p.add_argument("--subject", required=True)
    p.add_argument("--scene", required=True)
    p.add_argument("--user", default=None)
    p.add_argument("--owner", default=None)
    p.add_argument("--project", default=None)
    p.add_argument("--acting-project", default=None)
    p.add_argument("--scope", choices=["user", "project", "public_sample"], default=None)
    p.add_argument("--fatigue", action="store_true")
    p.set_defaults(func=cmd_exposure)

    p = sub.add_parser("route", help="route an inbox feedback item by its scope")
    p.add_argument("--store", default=None)
    p.add_argument("--now", required=True)
    p.add_argument("--json", action="store_true")
    p.add_argument("--inbox-scope", default=None, choices=["personal", "task", "project", "none"])
    p.add_argument("--text", default="")
    p.add_argument("--subject", default=None)
    p.add_argument("--polarity", choices=list(model.POLARITIES), default="prefer")
    p.add_argument("--source-ref", required=True)
    p.add_argument("--note", default=None)
    p.add_argument("--user", default=None)
    p.add_argument("--project", default=None)
    p.add_argument("--task", default=None)
    p.add_argument("--apply", action="store_true", help="persist through the store when the route is persisted")
    p.add_argument("--unauthorized", action="store_true")
    p.add_argument("--authorization-ref", default=None)
    p.set_defaults(func=cmd_route)

    p = sub.add_parser("record-judgment", help="store an independent professional judgment")
    _add_store_options(p)
    p.add_argument("--subject", required=True)
    p.add_argument("--metric", default="craft_score")
    p.add_argument("--score", type=float, required=True)
    p.add_argument("--judge", action="append", required=True)
    p.add_argument("--unblind", action="store_true")
    p.add_argument("--basis", required=True)
    p.add_argument("--recorded-at", default=None)
    p.add_argument("--source-ref", default=None)
    p.set_defaults(func=cmd_record_judgment)

    p = sub.add_parser("score", help="read the independent professional score of a work")
    _add_store_options(p)
    p.add_argument("--subject", required=True)
    p.set_defaults(func=cmd_score)

    p = sub.add_parser("validate", help="validate record JSON files")
    p.add_argument("files", nargs="+")
    p.set_defaults(func=cmd_validate)

    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    if not getattr(args, "func", None):
        parser.print_help()
        return 2
    try:
        return args.func(args)
    except PreferenceError as exc:
        return _fail(exc, getattr(args, "json", False))


if __name__ == "__main__":
    raise SystemExit(main())
