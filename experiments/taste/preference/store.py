#!/usr/bin/env python3
"""Taste RSI T08 (#148): file-backed preference / exposure store with strict authorization and
isolation.

Rooted in a directory (a temp dir in tests; NEVER the real `~/.harness` — the constructor refuses
a root under the user's real `~/.harness`). Namespaces are keyed by `(scope, owner_id, project_id)`:

    <root>/user/<user_id>/<project_id>/records.json      user-scope preferences/exposures/explorations
    <root>/user/<user_id>/_all_/records.json             user preferences that follow the user across projects
    <root>/project/<project_id>/records.json             project-scope standards/exposures
    <root>/public_sample/records.json                    public samples (synthetic, no personal data)
    <root>/judgments.json                                independent professional judgments (shared, never personal)

Refusals are `PreferenceError` with a stable `code`:
  unauthorized            writing without authorization (nothing is stored beyond the current brief)
  cross_user              a user-scope record naming another user, or reading another user's records
  cross_project           a project-scope record for another project, or reading another project's records
  cross_scope             scope/owner/project mismatch (e.g. public_sample with a non-'public' owner)
  private_data_in_public  private-looking content or a personal source in a public sample
  private_data_refused    private-looking content in any stored record
  inferred_without_source inferred preference missing confidence/source/decay
  confidence_out_of_range confidence not in 0..1
  kind_mismatch           reusing an id with a different kind (explicit is never rewritten as inferred)
  duplicate_id            reusing an id with different content
  exposure_flag_mismatch  counts_as_exposure=true on a non-shown action (or false on shown)
  invalid_schema          schema violation
  not_found / ambiguous_id  revoke/reexplore target lookup

No network, no model calls, no wall clock (every mutating or time-dependent call takes `now`).
Standard library only; Python 3.9 compatible.
"""
from __future__ import annotations

import json
import os
import re

from . import exposure as exposure_mod
from .model import (
    DEFAULT_HALF_LIFE_DAYS,
    DEFAULT_MIN_CONFIDENCE,
    EXPOSURE_ACTIONS,
    KIND_ORDER,
    PREFERENCE_KINDS,
    PreferenceError,
    canonical_digest,
    canonical_json,
    make_exploration,
    make_exposure,
    make_judgment,
    make_preference,
    parse_instant,
    validate_record,
)

STORE_SCHEMA = "harness.taste.store/v1"
_IDENTIFIER_RE = re.compile(r"^[a-z0-9][a-z0-9._-]*$")
SUBJECT_RE = re.compile(r"^[a-z0-9][a-z0-9:._-]*$")
SCENE_RE = re.compile(r"^[a-z0-9][a-z0-9_-]*$")
TASK_RE = re.compile(r"^[a-z0-9][a-z0-9:._-]*$")

PREFERENCE_ORDER = ["explicit_requirement", "task_constraint", "project_standard", "inferred_preference"]


def _check_identifier(value, what):
    if not isinstance(value, str) or not _IDENTIFIER_RE.match(value):
        raise PreferenceError(
            "invalid_identifier",
            "%s must match %s (got %r)" % (what, _IDENTIFIER_RE.pattern, value),
        )
    return value


def _check_project_id(project_id, what="project_id", allow_wildcard=True):
    if allow_wildcard and project_id == "*":
        return project_id
    if project_id is None:
        return project_id
    return _check_identifier(project_id, what)


def _check_subject(subject, what="subject"):
    if not isinstance(subject, str) or not SUBJECT_RE.match(subject):
        raise PreferenceError("invalid_identifier", "%s must match %s (got %r)" % (what, SUBJECT_RE.pattern, subject))
    return subject


def _check_scene(scene, what="scene"):
    if not isinstance(scene, str) or not SCENE_RE.match(scene):
        raise PreferenceError("invalid_identifier", "%s must match %s (got %r)" % (what, SCENE_RE.pattern, scene))
    return scene


def _scope_key(scope, owner_id, project_id):
    """Directory key for one isolated namespace. Returns a relative path tuple."""
    if scope not in ("user", "project", "public_sample"):
        raise PreferenceError("cross_scope", "unknown scope %r" % (scope,))
    if scope == "public_sample":
        if owner_id not in (None, "public") or project_id not in (None, ""):
            raise PreferenceError("cross_scope", "public_sample is a single namespace owned by 'public' with no project")
        return ("public_sample",)
    if scope == "user":
        _check_identifier(owner_id, "owner_id")
        if project_id == "*":
            return ("user", owner_id, "_all_")
        _check_identifier(project_id, "project_id")
        return ("user", owner_id, project_id)
    # project scope
    _check_identifier(project_id, "project_id")
    if owner_id not in (None, project_id):
        raise PreferenceError("cross_scope", "a project-scope record is owned by the project (owner_id must equal project_id)")
    return ("project", project_id)


def _default_store_root():
    """Where the CLI defaults its store: a scratch directory, never the real ~/.harness."""
    return os.path.join(os.path.dirname(os.path.abspath(__file__)), ".scratch-store")


def _real_harness_home():
    home = os.path.expanduser("~")
    return os.path.realpath(os.path.join(home, ".harness"))


class PreferenceStore:
    """A file-backed store with isolated namespaces. Pass `root` explicitly; tests use a temp dir."""

    def __init__(self, root):
        if not root:
            raise PreferenceError("invalid_store_root", "a store root directory is required")
        real = os.path.realpath(os.path.expanduser(str(root)))
        harness_home = _real_harness_home()
        if real == harness_home or real.startswith(harness_home + os.sep):
            raise PreferenceError(
                "unsafe_store_root",
                "refusing to use the real harness home (%s) as a taste preference store; pass a temp dir" % harness_home,
            )
        self.root = real

    # --- low-level file I/O --------------------------------------------------------------------

    def _namespace_dir(self, key):
        return os.path.join(self.root, *key)

    def _records_path(self, key):
        return os.path.join(self._namespace_dir(key), "records.json")

    def _empty_namespace(self):
        return {"schema": STORE_SCHEMA, "preferences": [], "exposures": [], "explorations": []}

    def _load_namespace(self, key):
        path = self._records_path(key)
        if not os.path.isfile(path):
            return self._empty_namespace()
        try:
            with open(path, encoding="utf-8") as handle:
                doc = json.load(handle)
        except ValueError as exc:
            raise PreferenceError("invalid_json", "%s: %s" % (path, exc))
        if not isinstance(doc, dict) or doc.get("schema") != STORE_SCHEMA:
            raise PreferenceError("invalid_schema", "%s is not a %s file" % (path, STORE_SCHEMA))
        for field in ("preferences", "exposures", "explorations"):
            if not isinstance(doc.get(field), list):
                raise PreferenceError("invalid_schema", "%s lacks a %s list" % (path, field))
        return doc

    def _save_namespace(self, key, doc):
        directory = self._namespace_dir(key)
        os.makedirs(directory, exist_ok=True)
        path = self._records_path(key)
        tmp = path + ".tmp"
        with open(tmp, "w", encoding="utf-8") as handle:
            json.dump(doc, handle, indent=2, sort_keys=True, ensure_ascii=False)
            handle.write("\n")
        os.replace(tmp, path)

    def _load_judgments(self):
        path = os.path.join(self.root, "judgments.json")
        if not os.path.isfile(path):
            return {"schema": STORE_SCHEMA, "judgments": []}
        try:
            with open(path, encoding="utf-8") as handle:
                doc = json.load(handle)
        except ValueError as exc:
            raise PreferenceError("invalid_json", "%s: %s" % (path, exc))
        if not isinstance(doc, dict) or doc.get("schema") != STORE_SCHEMA:
            raise PreferenceError("invalid_schema", "%s is not a %s file" % (path, STORE_SCHEMA))
        return doc

    def _save_judgments(self, doc):
        os.makedirs(self.root, exist_ok=True)
        path = os.path.join(self.root, "judgments.json")
        tmp = path + ".tmp"
        with open(tmp, "w", encoding="utf-8") as handle:
            json.dump(doc, handle, indent=2, sort_keys=True, ensure_ascii=False)
            handle.write("\n")
        os.replace(tmp, path)

    def namespaces(self):
        """List stored namespaces as dicts {scope, owner_id, project_id, key}."""
        found = []
        user_root = os.path.join(self.root, "user")
        if os.path.isdir(user_root):
            for user_id in sorted(os.listdir(user_root)):
                user_dir = os.path.join(user_root, user_id)
                if not os.path.isdir(user_dir):
                    continue
                for project in sorted(os.listdir(user_dir)):
                    if os.path.isfile(os.path.join(user_dir, project, "records.json")):
                        found.append({"scope": "user", "owner_id": user_id, "project_id": "*" if project == "_all_" else project})
        project_root = os.path.join(self.root, "project")
        if os.path.isdir(project_root):
            for project_id in sorted(os.listdir(project_root)):
                if os.path.isfile(os.path.join(project_root, project_id, "records.json")):
                    found.append({"scope": "project", "owner_id": project_id, "project_id": project_id})
        if os.path.isfile(os.path.join(self.root, "public_sample", "records.json")):
            found.append({"scope": "public_sample", "owner_id": "public", "project_id": None})
        return found

    # --- authorization / isolation guards ------------------------------------------------------

    def _require_authorized(self, authorized, authorization_ref):
        if authorized is not True:
            raise PreferenceError("unauthorized", "writing requires explicit authorization; nothing was stored")
        if not isinstance(authorization_ref, str) or not authorization_ref.strip():
            raise PreferenceError("unauthorized", "writing requires a non-empty authorization_ref; nothing was stored")

    def _guard_actor(self, scope, owner_id, project_id, acting_user_id=None, acting_project_id=None):
        """Refuse a write that names another user or another project than the acting one."""
        if acting_user_id is not None:
            _check_identifier(acting_user_id, "acting_user_id")
            if scope == "user":
                if owner_id != acting_user_id:
                    raise PreferenceError(
                        "cross_user",
                        "a user-scope record for user %r cannot be written while acting as user %r" % (owner_id, acting_user_id),
                    )
                if project_id != "*" and project_id != acting_project_id and acting_project_id is not None and project_id != acting_project_id:
                    raise PreferenceError(
                        "cross_project",
                        "user %r cannot write a %r-scope preference while acting in project %r" % (owner_id, project_id, acting_project_id),
                    )
            elif scope == "project":
                if acting_project_id is not None and project_id != acting_project_id:
                    raise PreferenceError(
                        "cross_project",
                        "a project-scope record for project %r cannot be written while acting in project %r" % (project_id, acting_project_id),
                    )
        if acting_project_id is not None:
            _check_identifier(acting_project_id, "acting_project_id")
            if scope == "project" and project_id != acting_project_id:
                raise PreferenceError(
                    "cross_project",
                    "a project-scope record for project %r cannot be written from project %r" % (project_id, acting_project_id),
                )
            if scope == "user" and project_id not in ("*", acting_project_id):
                raise PreferenceError(
                    "cross_project",
                    "a user-scope record for project %r cannot be written from project %r" % (project_id, acting_project_id),
                )

    def read_namespace(self, scope, owner_id=None, project_id=None, acting_user_id=None, acting_project_id=None):
        """Read one namespace's records (a copy). Refuses cross-user / cross-project reads.

        `acting_user_id`/`acting_project_id` are who is asking; when given they must match the
        namespace. Isolation is structural (namespaces are separate directories), and this guard
        makes an explicit cross-namespace read a named refusal.
        """
        key = _scope_key(scope, owner_id, project_id)
        if scope == "public_sample":
            acting_user_id = None
            acting_project_id = None
        if acting_user_id is not None and scope == "user" and owner_id != acting_user_id:
            raise PreferenceError("cross_user", "user %r cannot read user %r's records" % (acting_user_id, owner_id))
        if acting_user_id is not None and scope == "project":
            raise PreferenceError("cross_user", "a user cannot read project records as a user namespace")
        if acting_project_id is not None and scope in ("user", "project"):
            if project_id != "*" and project_id != acting_project_id:
                raise PreferenceError("cross_project", "project %r cannot read records of project %r" % (acting_project_id, project_id))
        return self._load_namespace(key)

    # --- preferences ---------------------------------------------------------------------------

    def record_preference(
        self,
        *,
        subject,
        kind,
        polarity,
        source,
        now,
        scope="user",
        owner_id=None,
        project_id=None,
        scenes=None,
        authorized=True,
        authorization_ref=None,
        expires_at=None,
        decay=None,
        task_id=None,
        confidence=None,
        reason=None,
        synthetic=True,
        notes=None,
        acting_user_id=None,
        acting_project_id=None,
        record_id=None,
    ):
        """Validate and store one preference record. Raises `PreferenceError` on refusal."""
        if kind not in PREFERENCE_KINDS:
            raise PreferenceError("invalid_schema", "unknown preference kind %r" % (kind,))
        _check_subject(subject)
        if confidence is not None and (isinstance(confidence, bool) or not isinstance(confidence, (int, float)) or not (0.0 <= confidence <= 1.0)):
            raise PreferenceError("confidence_out_of_range", "confidence %r is outside 0..1" % (confidence,))
        if not isinstance(source, dict) or not isinstance(source.get("ref"), str) or not source["ref"].strip():
            if kind == "inferred_preference":
                raise PreferenceError("inferred_without_source", "an inferred preference needs a non-empty source.ref")
            raise PreferenceError("invalid_schema", "source.ref must be a non-empty string")
        if kind == "inferred_preference":
            if confidence is None:
                raise PreferenceError("inferred_without_source", "an inferred preference needs a numeric confidence in 0..1 and a source")
            if decay is not None and not (isinstance(decay, dict) and decay.get("mode") == "exponential" and (decay.get("half_life_days") or 0) > 0):
                raise PreferenceError("inferred_without_source", "an inferred preference needs exponential decay with a positive half_life_days")
        _clock(now)
        if scope == "user":
            if owner_id is None:
                owner_id = acting_user_id
            if project_id is None:
                project_id = acting_project_id
            if project_id is None:
                project_id = "*"
        elif scope == "project":
            if project_id is None:
                project_id = acting_project_id
            if owner_id is None:
                owner_id = project_id
        elif scope == "public_sample":
            if owner_id is None:
                owner_id = "public"
            if project_id is None:
                project_id = None
        # authorization first: nothing is stored or even built without it.
        self._require_authorized(authorized, authorization_ref)
        self._guard_actor(scope, owner_id, project_id, acting_user_id, acting_project_id)
        key = _scope_key(scope, owner_id, project_id)
        if scope == "user":
            _check_identifier(owner_id, "owner_id")
        scenes = list(scenes) if scenes is not None else ["*"]
        record = make_preference(
            subject=subject,
            kind=kind,
            polarity=polarity,
            source=source,
            scope=scope,
            owner_id=owner_id,
            project_id=project_id,
            scenes=scenes,
            authorized=authorized,
            authorization_ref=authorization_ref,
            created_at=now,
            expires_at=expires_at,
            decay=decay,
            task_id=task_id,
            confidence=confidence,
            reason=reason,
            synthetic=synthetic,
            notes=notes,
            record_id=record_id,
        )
        validate_record(record)
        namespace = self._load_namespace(key)
        existing = _find_by_id(namespace["preferences"], record["id"])
        if existing is not None:
            if existing.get("kind") != record["kind"]:
                raise PreferenceError(
                    "kind_mismatch",
                    "record %s is a %s and can never be rewritten as %s" % (record["id"], existing.get("kind"), record["kind"]),
                )
            if canonical_digest(existing) == canonical_digest(record):
                return _copy(existing)
            raise PreferenceError("duplicate_id", "record id %s already exists with different content" % record["id"])
        namespace["preferences"].append(record)
        self._save_namespace(key, namespace)
        return _copy(record)

    # --- exposures -----------------------------------------------------------------------------

    def record_exposure(
        self,
        *,
        subject,
        scene,
        shown_at,
        action,
        source,
        now=None,
        scope="user",
        owner_id=None,
        project_id=None,
        context=None,
        reason=None,
        counts_as_exposure=None,
        decay=None,
        confidence=None,
        brand_consistent=False,
        authorized=True,
        authorization_ref=None,
        synthetic=True,
        notes=None,
        acting_user_id=None,
        acting_project_id=None,
        record_id=None,
    ):
        """Validate and store one exposure record.

        `shown_at` is the instant the event happened; `now` (optional) is the clock of the call and
        must not be earlier than `shown_at` (no future events). Only `action == "shown"` counts as
        exposure; `generated` (produced but not displayed) never counts.
        """
        _check_subject(subject)
        _check_scene(scene)
        if action not in EXPOSURE_ACTIONS:
            raise PreferenceError("invalid_schema", "unknown exposure action %r" % (action,))
        shown_dt = parse_instant(shown_at)
        if now is not None and shown_dt > parse_instant(now):
            raise PreferenceError("future_record", "shown_at %s is after the call clock %s" % (shown_at, now))
        if counts_as_exposure is not None and bool(counts_as_exposure) != (action == "shown"):
            raise PreferenceError(
                "exposure_flag_mismatch",
                "only action=shown counts as exposure; %s must have counts_as_exposure=%s" % (action, action == "shown"),
            )
        if action == "rejected" and not (isinstance(reason, str) and reason.strip()):
            raise PreferenceError("invalid_schema", "a rejected exposure needs a non-empty reason")
        if confidence is not None and (isinstance(confidence, bool) or not isinstance(confidence, (int, float)) or not (0.0 <= confidence <= 1.0)):
            raise PreferenceError("confidence_out_of_range", "confidence %r is outside 0..1" % (confidence,))
        if not isinstance(source, dict) or not isinstance(source.get("ref"), str) or not source["ref"].strip():
            raise PreferenceError("invalid_schema", "source.ref must be a non-empty string")
        if scope == "user":
            if owner_id is None:
                owner_id = acting_user_id
            if project_id is None:
                project_id = acting_project_id
            if project_id is None:
                project_id = "*"
        elif scope == "project":
            if project_id is None:
                project_id = acting_project_id
            if owner_id is None:
                owner_id = project_id
        elif scope == "public_sample":
            if owner_id is None:
                owner_id = "public"
            if project_id is None:
                project_id = None
        self._require_authorized(authorized, authorization_ref)
        self._guard_actor(scope, owner_id, project_id, acting_user_id, acting_project_id)
        key = _scope_key(scope, owner_id, project_id)
        if context is None:
            if scope == "public_sample":
                context = {"project": "public", "task": None}
            elif project_id in (None, "*"):
                context = {"project": "anonymous", "task": None}
            else:
                context = {"project": project_id, "task": None}
        context = dict(context)
        if set(context.keys()) - {"project", "task"}:
            raise PreferenceError("invalid_schema", "exposure context only carries project and task (anonymized)")
        if "project" not in context:
            raise PreferenceError("invalid_schema", "exposure context needs a project label")
        if scope == "public_sample" and context.get("project") != "public":
            # a public sample's context must not name a private project
            context["project"] = "public"
        if scope == "user" and project_id == "*" and context.get("project") not in (None, "anonymous", "public"):
            raise PreferenceError(
                "cross_project",
                "a wildcard user exposure cannot carry project context %r" % (context.get("project"),),
            )
        if decay is None:
            decay = {"mode": "exponential", "half_life_days": DEFAULT_HALF_LIFE_DAYS}
        record = make_exposure(
            subject=subject,
            scene=scene,
            shown_at=shown_at,
            action=action,
            scope=scope,
            owner_id=owner_id,
            project_id=project_id,
            context=context,
            authorized=authorized,
            authorization_ref=authorization_ref,
            source=source,
            reason=reason,
            counts_as_exposure=action == "shown" if counts_as_exposure is None else counts_as_exposure,
            decay=decay,
            confidence=confidence,
            brand_consistent=brand_consistent,
            synthetic=synthetic,
            notes=notes,
            record_id=record_id,
        )
        validate_record(record)
        namespace = self._load_namespace(key)
        existing = _find_by_id(namespace["exposures"], record["id"])
        if existing is not None:
            if canonical_digest(existing) == canonical_digest(record):
                return _copy(existing)
            raise PreferenceError("duplicate_id", "exposure id %s already exists with different content" % record["id"])
        namespace["exposures"].append(record)
        self._save_namespace(key, namespace)
        return _copy(record)

    # --- professional judgments ----------------------------------------------------------------

    def record_judgment(
        self,
        *,
        subject,
        metric,
        score,
        judges,
        blind,
        basis,
        recorded_at,
        source,
        synthetic=True,
        notes=None,
        record_id=None,
    ):
        """Store an independent professional evaluation. It is never touched by user rejection."""
        _check_subject(subject)
        parse_instant(recorded_at)
        record = make_judgment(
            subject=subject,
            metric=metric,
            score=score,
            judges=judges,
            blind=blind,
            basis=basis,
            recorded_at=recorded_at,
            source=source,
            synthetic=synthetic,
            notes=notes,
            record_id=record_id,
        )
        validate_record(record)
        doc = self._load_judgments()
        existing = _find_by_id(doc["judgments"], record["id"])
        if existing is not None:
            if canonical_digest(existing) == canonical_digest(record):
                return _copy(existing)
            raise PreferenceError("duplicate_id", "judgment id %s already exists with different content" % record["id"])
        doc["judgments"].append(record)
        self._save_judgments(doc)
        return _copy(record)

    def judgments(self, subject=None):
        doc = self._load_judgments()
        items = doc["judgments"]
        if subject is not None:
            items = [j for j in items if j.get("subject") == subject]
        return [_copy(j) for j in items]

    def professional_score(self, subject):
        """The independent professional evaluation of a work (latest judgment) or an explicit unknown."""
        return exposure_mod.professional_score(self._load_judgments()["judgments"], subject)

    # --- revocation, expiry and re-exploration -------------------------------------------------

    def _locate(self, record_id, scope=None, owner_id=None, project_id=None):
        """Find (namespace_key, field, record) by id; when scope is omitted, search every namespace."""
        if scope is not None:
            key = _scope_key(scope, owner_id, project_id)
            namespace = self._load_namespace(key)
            for field in ("preferences", "exposures", "explorations"):
                found = _find_by_id(namespace[field], record_id)
                if found is not None:
                    return key, field, found, namespace
            raise PreferenceError("not_found", "no record %r in %s" % (record_id, "/".join(key)))
        matches = []
        for entry in self.namespaces():
            key = _scope_key(entry["scope"], entry["owner_id"], entry["project_id"])
            namespace = self._load_namespace(key)
            for field in ("preferences", "exposures", "explorations"):
                found = _find_by_id(namespace[field], record_id)
                if found is not None:
                    matches.append((key, field, found, namespace))
        if not matches:
            raise PreferenceError("not_found", "no record %r in the store" % (record_id,))
        if len(matches) > 1:
            raise PreferenceError("ambiguous_id", "record %r exists in %d namespaces; pass scope/owner/project" % (record_id, len(matches)))
        return matches[0]

    def revoke(self, record_id, reason, now, scope=None, owner_id=None, project_id=None, acting_user_id=None, acting_project_id=None):
        """Revoke one preference record immediately. It stays stored for audit and stops influencing briefs."""
        if not isinstance(reason, str) or not reason.strip():
            raise PreferenceError("invalid_schema", "revoke needs a non-empty reason")
        now_dt = _clock(now)
        if scope == "public_sample":
            raise PreferenceError("cross_scope", "a public sample is not any user's to revoke")
        key, field, found, namespace = self._locate(record_id, scope, owner_id, project_id)
        if field != "preferences":
            raise PreferenceError("not_found", "record %r is a %s, not a preference" % (record_id, field))
        if found.get("scope") == "user":
            if acting_user_id is not None and found["owner_id"] != acting_user_id:
                raise PreferenceError("cross_user", "user %r cannot revoke another user's preference" % (acting_user_id,))
        if found.get("scope") == "project":
            if acting_project_id is not None and found["project_id"] != acting_project_id:
                raise PreferenceError("cross_project", "project %r cannot revoke another project's preference" % (acting_project_id,))
            if acting_user_id is not None:
                raise PreferenceError("cross_user", "a user cannot revoke a project-scope preference as a user record")
        if found.get("revoked"):
            return _copy(found)
        found["revoked"] = True
        found["revoked_at"] = now
        found["revoked_reason"] = reason
        validate_record(found)
        self._save_namespace(key, namespace)
        return _copy(found)

    def reexplore(
        self,
        subject,
        scene,
        now,
        *,
        scope="user",
        owner_id=None,
        project_id=None,
        reason="re-exploration after revocation",
        revoked_preference_id=None,
        acting_user_id=None,
        acting_project_id=None,
        authorized=True,
        authorization_ref=None,
        synthetic=True,
    ):
        """Clear suppression for (subject, scene) and open a new exploration window.

        The subject becomes showable again and re-evaluable: `brief` lists it under
        `exploration_candidates` with `EXPLORATION_CONFIDENCE` (low), never as a strong preference.
        """
        _check_subject(subject)
        _check_scene(scene)
        if not isinstance(reason, str) or not reason.strip():
            raise PreferenceError("invalid_schema", "reexplore needs a non-empty reason")
        _clock(now)
        if scope == "user":
            if owner_id is None:
                owner_id = acting_user_id
            if project_id is None:
                project_id = acting_project_id
            if project_id is None:
                project_id = "*"
        self._require_authorized(authorized, authorization_ref)
        self._guard_actor(scope, owner_id, project_id, acting_user_id, acting_project_id)
        key = _scope_key(scope, owner_id, project_id)
        namespace = self._load_namespace(key)
        cleared = []
        for pref in namespace["preferences"]:
            scenes = pref.get("scenes") or ["*"]
            applies = scene in scenes or "*" in scenes
            if pref.get("subject") == subject and pref.get("revoked") and applies:
                if pref["id"] not in cleared:
                    cleared.append(pref["id"])
        window = make_exploration(
            subject=subject,
            scene=scene,
            scope=scope,
            owner_id=owner_id,
            project_id=project_id,
            opened_at=now,
            reason=reason,
            revoked_preference_id=revoked_preference_id,
            synthetic=synthetic,
        )
        validate_record(window)
        namespace["explorations"].append(window)
        self._save_namespace(key, namespace)
        return {"subject": subject, "scene": scene, "cleared_suppression": cleared, "exploration": _copy(window)}

    # --- reading: brief and exposure -----------------------------------------------------------

    def _open_explorations(self, namespace, scene, now_dt):
        out = []
        for window in namespace.get("explorations", []):
            if window.get("subject") is None:
                continue
            if scene is not None and window.get("scene") != scene:
                continue
            opened = parse_instant(window["opened_at"])
            if opened > now_dt:
                continue
            closed = window.get("closed_at")
            if closed is not None and parse_instant(closed) <= now_dt:
                continue
            out.append(window)
        return out

    def _namespace_tuples(self, user_id, project_id, include_project=True):
        """The namespaces that make up a user's view in a project: their own (project + wildcard) and the project's."""
        tuples = []
        if user_id is not None:
            _check_identifier(user_id, "user_id")
            tuples.append(("user", user_id, project_id if project_id is not None else "*"))
            if project_id is not None:
                tuples.append(("user", user_id, "*"))
        if include_project and project_id is not None and project_id != "*":
            _check_identifier(project_id, "project_id")
            tuples.append(("project", project_id, project_id))
        return tuples

    def brief(
        self,
        scene,
        project_id,
        user_id,
        *,
        now,
        authorized=True,
        task_id=None,
        current_constraints=None,
    ):
        """What may influence the current brief for (scene, project, user) at `now`.

        - Not authorized: only the current call's `current_constraints` are returned; the store is
          not read at all (`read_stored: false`, `stored_preferences_read: 0`).
        - Authorized: user-scope (this user + their wildcard) and project-scope records that apply
          to the scene and are active at `now`, in the order explicit_requirement, task_constraint,
          project_standard, inferred_preference (with confidence). Expired, revoked and decayed
          records are excluded (counted under `excluded`). Public samples are never included.
        - Task constraints apply only when their `task_id` matches the current `task_id`.
        - Open exploration windows appear under `exploration_candidates` with low confidence.
        """
        now_dt = _clock(now)
        _check_scene(scene)
        if project_id is not None:
            _check_project_id(project_id)
        if user_id is not None:
            _check_identifier(user_id, "user_id")
        call_constraints = _normalize_current_constraints(current_constraints)
        report = {
            "scene": scene,
            "project_id": project_id,
            "user_id": user_id,
            "task_id": task_id,
            "now": now,
            "authorized": bool(authorized),
            "read_stored": False,
            "stored_preferences_read": 0,
            "order": list(PREFERENCE_ORDER),
            "sections": {kind: [] for kind in PREFERENCE_ORDER},
            "items": [],
            "exploration_candidates": [],
            "excluded": {"revoked": 0, "expired": 0, "decayed": 0, "other_task": 0, "other_scene": 0},
        }
        if not authorized:
            for item in call_constraints:
                report["sections"][item["kind"]].append(item)
            report["items"] = _flatten(report["sections"])
            report["note"] = "not authorized: only the current brief's own constraints; stored preferences are not read"
            return report
        if user_id is None and project_id is None:
            raise PreferenceError("invalid_schema", "brief needs user_id and/or project_id")
        namespaces = []
        seen_keys = set()
        for scope, owner, project in self._namespace_tuples(user_id, project_id, include_project=True):
            key = _scope_key(scope, owner, project)
            if key in seen_keys:
                continue
            seen_keys.add(key)
            namespaces.append((scope, owner, project, self._load_namespace(key)))
        report["read_stored"] = True
        stored_count = 0
        for scope, owner, project, namespace in namespaces:
            stored_count += len(namespace["preferences"])
            rejections_by_subject = {}
            for pref in namespace["preferences"]:
                scenes = pref.get("scenes") or ["*"]
                if "*" not in scenes and scene not in scenes:
                    report["excluded"]["other_scene"] += 1
                    continue
                if pref.get("kind") == "task_constraint":
                    if task_id is None or pref.get("task_id") != task_id:
                        report["excluded"]["other_task"] += 1
                        continue
                rejections = exposure_mod.rejections_since(pref, namespace["exposures"], now_dt)
                state = exposure_mod.preference_decay_state(pref, now_dt, rejections, min_confidence=DEFAULT_MIN_CONFIDENCE)
                if state["state"] != "active":
                    report["excluded"][state["state"]] = report["excluded"].get(state["state"], 0) + 1
                    continue
                item = {
                    "id": pref["id"],
                    "subject": pref["subject"],
                    "kind": pref["kind"],
                    "polarity": pref["polarity"],
                    "scope": pref["scope"],
                    "origin": "stored",
                    "scene_scope": scope,
                    "source": pref["source"],
                    "created_at": pref["created_at"],
                    "expires_at": pref.get("expires_at"),
                    "state": state["state"],
                    "reason": pref.get("reason"),
                }
                if pref["kind"] == "inferred_preference":
                    item["confidence"] = state["confidence"]
                    item["effective_confidence"] = state["effective_confidence"]
                    item["decay_factor"] = state["decay_factor"]
                    item["rejections"] = state["rejections"]
                    item["half_life_days"] = (pref.get("decay") or {}).get("half_life_days")
                if pref["kind"] == "task_constraint":
                    item["task_id"] = pref["task_id"]
                report["sections"][pref["kind"]].append(item)
            for window in self._open_explorations(namespace, scene, now_dt):
                candidate = {
                    "subject": window["subject"],
                    "scene": window["scene"],
                    "scope": scope,
                    "exploration_id": window["id"],
                    "opened_at": window["opened_at"],
                    "reason": window["reason"],
                    "revoked_preference_id": window.get("revoked_preference_id"),
                    "confidence": exposure_mod.EXPLORATION_CONFIDENCE,
                    "effective_confidence": exposure_mod.EXPLORATION_CONFIDENCE,
                    "state": "exploration",
                    "origin": "exploration_window",
                    "source": {"kind": "exploration", "ref": window["id"]},
                    "polarity": "explore",
                }
                if all(c["subject"] != candidate["subject"] or c["exploration_id"] != candidate["exploration_id"] for c in report["exploration_candidates"]):
                    report["exploration_candidates"].append(candidate)
        for item in call_constraints:
            report["sections"][item["kind"]].append(item)
        for kind in PREFERENCE_ORDER:
            report["sections"][kind].sort(
                key=lambda item: (
                    0 if item.get("origin") == "current_call" else 1,
                    item["subject"],
                    item["id"],
                )
            )
        report["items"] = _flatten(report["sections"])
        report["stored_preferences_read"] = stored_count
        return report

    def exposure_score(self, subject, scene, now, *, scope="user", owner_id=None, project_id=None):
        """Recency-weighted exposure in exactly one namespace (no cross-namespace reading)."""
        _check_subject(subject)
        _check_scene(scene)
        _clock(now)
        key = _scope_key(scope, owner_id, project_id)
        namespace = self._load_namespace(key)
        return exposure_mod.exposure_score(subject, scene, now, namespace["exposures"])

    def exposure(self, subject, scene, now, *, user_id=None, project_id=None):
        """Exposure for (subject, scene) as seen by (user_id, project_id): user + project namespaces.

        Public samples are isolated and never mixed in. Generated-but-not-shown events never count.
        """
        _check_subject(subject)
        _check_scene(scene)
        if user_id is None and project_id is None:
            raise PreferenceError(
                "invalid_schema",
                "exposure needs a user_id and/or a project_id; public samples are read with exposure_score(scope='public_sample')",
            )
        now_dt = _clock(now)
        sources = {}
        events = []
        windows = []
        for scope, owner, project in self._namespace_tuples(user_id, project_id, include_project=True):
            key = _scope_key(scope, owner, project)
            if scope == "project":
                label = "project:%s" % project
            elif project == "*":
                label = "user:%s:*" % owner
            else:
                label = "user:%s:%s" % (owner, project)
            if label in sources:
                continue
            namespace = self._load_namespace(key)
            score = exposure_mod.exposure_score(subject, scene, now_dt, namespace["exposures"])
            sources[label] = score
            events.extend(namespace["exposures"])
            windows.extend(self._open_explorations(namespace, scene, now_dt))
        total = exposure_mod.exposure_score(subject, scene, now_dt, events)
        rejection = exposure_mod.rejection_signal(subject, scene, now_dt, events)
        fatigue = exposure_mod.assess_fatigue(subject, scene, now_dt, events)
        return {
            "subject": subject,
            "scene": scene,
            "now": now,
            "exposure_score": total,
            "exposure_count": exposure_mod.exposure_count(subject, scene, now_dt, events),
            "rejection": rejection,
            "by_namespace": sources,
            "fatigue": fatigue,
            "exploration_windows": [_copy(w) for w in windows],
            "rule": "only shown events count as exposure; generated-but-not-shown never counts",
        }

    def user_preference_signal(self, subject, scene, now, *, user_id=None, project_id=None):
        """The user's own signals for (subject, scene), kept apart from professional judgment."""
        now_dt = _clock(now)
        events = []
        preferences = []
        for scope, owner, project in self._namespace_tuples(user_id, project_id, include_project=True):
            key = _scope_key(scope, owner, project)
            namespace = self._load_namespace(key)
            events.extend(namespace["exposures"])
            preferences.extend(namespace["preferences"])
        return exposure_mod.user_preference_signal(subject, scene, now_dt, events, preferences)


# --- helpers ------------------------------------------------------------------------------------

def _clock(now):
    if now is None:
        raise PreferenceError("missing_clock", "every time-dependent call needs an explicit `now` (no wall clock)")
    return parse_instant(now)


def _copy(record):
    return json.loads(canonical_json(record))


def _find_by_id(items, record_id):
    for item in items:
        if item.get("id") == record_id:
            return item
    return None


def _flatten(sections):
    out = []
    for kind in PREFERENCE_ORDER:
        out.extend(sections.get(kind, []))
    return out


def _normalize_current_constraints(constraints):
    out = []
    if not constraints:
        return out
    for index, raw in enumerate(constraints):
        if not isinstance(raw, dict):
            raise PreferenceError("invalid_schema", "current constraint #%d is not an object" % index)
        kind = raw.get("kind", "explicit_requirement")
        if kind not in ("explicit_requirement", "task_constraint"):
            raise PreferenceError("invalid_schema", "a current-call constraint is explicit_requirement or task_constraint (got %r)" % (kind,))
        subject = raw.get("subject", "*")
        if subject != "*":
            subject = _check_subject(subject, "constraint subject")
        polarity = raw.get("polarity", "prefer")
        if polarity not in ("prefer", "avoid"):
            raise PreferenceError("invalid_schema", "constraint polarity must be prefer or avoid")
        item = {
            "id": "current-%d" % index,
            "subject": subject,
            "kind": kind,
            "polarity": polarity,
            "scope": "current_call",
            "origin": "current_call",
            "source": {"kind": "current_brief", "ref": raw.get("ref", "current_brief")},
            "state": "active",
            "reason": raw.get("reason"),
        }
        out.append(item)
    return out
