#!/usr/bin/env python3
"""Taste RSI T08 (#148): the synthetic sample scenario (two users, two projects, a public sample,
explicit/task/project/inferred preferences, exposure events, a rejection, a revocation +
re-exploration and an expiry).

Synthetic only (`synthetic: true`), desensitized, no real personal data. Every id, user, project
and number here is invented; the private-data scanner (`taste.private_content_hits`) passes.

Run:  python3 -B experiments/taste/preference/samples/scenario.py <store-dir> --now <instant>
Loads the scenario into a fresh store directory and prints a JSON summary. No network, no model
calls, no wall clock.
"""
from __future__ import annotations

import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
PREF_DIR = os.path.dirname(HERE)
TASTE_DIR = os.path.dirname(PREF_DIR)
if TASTE_DIR not in sys.path:
    sys.path.insert(0, TASTE_DIR)

from preference import model, routing  # noqa: E402
from preference.store import PreferenceStore  # noqa: E402

# Fixed clocks (no wall clock anywhere).
T0 = "2026-11-01T09:00:00Z"  # scenario start
T1 = "2026-11-08T09:00:00Z"  # one week later
T2 = "2026-11-15T09:00:00Z"  # two weeks later
T3 = "2026-11-22T09:00:00Z"  # three weeks later
T4 = "2026-12-01T09:00:00Z"  # evaluation instant for the brief
EXPIRY_LATER = "2026-12-10T00:00:00Z"
AUTH_U1 = "auth:u1:synthetic-grant"
AUTH_U2 = "auth:u2:synthetic-grant"
AUTH_PA = "auth:proj-a:synthetic-standard"
AUTH_PB = "auth:proj-b:synthetic-standard"
AUTH_PUB = "auth:public:synthetic-sample"


def load(store, now=T4):
    """Load the synthetic scenario into `store`; returns a summary dict. Deterministic."""
    summary = {"users": ["u1", "u2"], "projects": ["proj-a", "proj-b"], "now": now, "records": {}}

    # --- u1 / proj-a: explicit requirement (avoid glassmorphism in web_hero) ---------------
    explicit = store.record_preference(
        subject="glassmorphism",
        kind="explicit_requirement",
        polarity="avoid",
        source={"kind": "user_message", "ref": "msg:u1:explicit-1", "note": "user asked to avoid glassmorphism in heroes"},
        now=T0,
        scope="user",
        owner_id="u1",
        project_id="proj-a",
        scenes=["web_hero"],
        authorization_ref=AUTH_U1,
        reason="legibility on busy hero photos",
        acting_user_id="u1",
        acting_project_id="proj-a",
    )
    # --- u1 / proj-a: task constraint (for task task-1 only) -----------------------------
    task_c = store.record_preference(
        subject="liquid-glass",
        kind="task_constraint",
        polarity="prefer",
        source={"kind": "user_message", "ref": "msg:u1:task-1"},
        now=T0,
        scope="user",
        owner_id="u1",
        project_id="proj-a",
        scenes=["web_hero"],
        task_id="task-1",
        authorization_ref=AUTH_U1,
        acting_user_id="u1",
        acting_project_id="proj-a",
    )
    # --- proj-a: project standard (prefer glassmorphism on settings_page) ----------------
    standard = store.record_preference(
        subject="glassmorphism",
        kind="project_standard",
        polarity="prefer",
        source={"kind": "project_standard", "ref": "standard:proj-a:settings"},
        now=T0,
        scope="project",
        project_id="proj-a",
        scenes=["settings_page"],
        authorization_ref=AUTH_PA,
        acting_project_id="proj-a",
    )
    # --- u1 / proj-a: inferred preference (avoid brutalism on settings_page, low confidence)
    inferred = store.record_preference(
        subject="brutalism",
        kind="inferred_preference",
        polarity="avoid",
        source={"kind": "choice", "ref": "choice:u1:3"},
        now=T0,
        scope="user",
        owner_id="u1",
        project_id="proj-a",
        scenes=["web_hero"],
        authorization_ref=AUTH_U1,
        confidence=0.55,
        decay={"mode": "exponential", "half_life_days": 14.0, "min_confidence": 0.2},
        acting_user_id="u1",
        acting_project_id="proj-a",
    )
    # --- u1 / proj-a: an expiring preference (expires after T4) --------------------------
    expiring = store.record_preference(
        subject="neubrutalism",
        kind="explicit_requirement",
        polarity="prefer",
        source={"kind": "user_message", "ref": "msg:u1:expiring"},
        now=T0,
        scope="user",
        owner_id="u1",
        project_id="proj-a",
        scenes=["web_hero"],
        expires_at=EXPIRY_LATER,
        authorization_ref=AUTH_U1,
        acting_user_id="u1",
        acting_project_id="proj-a",
    )
    # --- u1 / proj-b: user preference for another project (cross-project isolation) ------
    other_project = store.record_preference(
        subject="skeuomorphism",
        kind="explicit_requirement",
        polarity="prefer",
        source={"kind": "user_message", "ref": "msg:u1:proj-b"},
        now=T0,
        scope="user",
        owner_id="u1",
        project_id="proj-b",
        scenes=["web_hero"],
        authorization_ref=AUTH_U1,
        acting_user_id="u1",
        acting_project_id="proj-b",
    )
    # --- u2 / proj-a: another user's preference (cross-user isolation) -------------------
    u2_pref = store.record_preference(
        subject="glassmorphism",
        kind="explicit_requirement",
        polarity="prefer",
        source={"kind": "user_message", "ref": "msg:u2:explicit-1"},
        now=T0,
        scope="user",
        owner_id="u2",
        project_id="proj-a",
        scenes=["web_hero"],
        authorization_ref=AUTH_U2,
        acting_user_id="u2",
        acting_project_id="proj-a",
    )
    # --- proj-a: a soft preference that will be revoked, then re-explored ----------------
    revocable = store.record_preference(
        subject="glassmorphism",
        kind="explicit_requirement",
        polarity="avoid",
        source={"kind": "inbox_feedback", "ref": "inbox:proj-a:feedback-7"},
        now=T0,
        scope="user",
        owner_id="u1",
        project_id="proj-a",
        scenes=["mobile_sheet"],
        authorization_ref=AUTH_U1,
        acting_user_id="u1",
        acting_project_id="proj-a",
    )

    # --- proj-b: project standard for proj-b (never appears in proj-a) -------------------
    proj_b_standard = store.record_preference(
        subject="glassmorphism",
        kind="project_standard",
        polarity="prefer",
        source={"kind": "project_standard", "ref": "standard:proj-b:all"},
        now=T0,
        scope="project",
        project_id="proj-b",
        scenes=["web_hero"],
        authorization_ref=AUTH_PB,
        acting_project_id="proj-b",
    )

    # --- public sample: a synthetic public preference, no personal source ----------------
    public_pref = store.record_preference(
        subject="glassmorphism",
        kind="explicit_requirement",
        polarity="prefer",
        source={"kind": "project_standard", "ref": "public-sample:style-guide"},
        now=T0,
        scope="public_sample",
        owner_id="public",
        project_id=None,
        scenes=["web_hero"],
        authorization_ref=AUTH_PUB,
    )

    # --- exposures for u1 / proj-a: 3 shown + 1 generated (not exposure) + 1 modified ----
    e1 = store.record_exposure(
        subject="glassmorphism", scene="web_hero", shown_at=T1, action="shown",
        source={"kind": "shown", "ref": "render:u1:hero-1"}, now=T1,
        scope="user", owner_id="u1", project_id="proj-a",
        authorization_ref=AUTH_U1, acting_user_id="u1", acting_project_id="proj-a",
    )
    e2 = store.record_exposure(
        subject="glassmorphism", scene="web_hero", shown_at=T2, action="shown",
        source={"kind": "shown", "ref": "render:u1:hero-2"}, now=T2,
        scope="user", owner_id="u1", project_id="proj-a",
        authorization_ref=AUTH_U1, acting_user_id="u1", acting_project_id="proj-a",
    )
    e3 = store.record_exposure(
        subject="glassmorphism", scene="web_hero", shown_at=T3, action="shown",
        source={"kind": "shown", "ref": "render:u1:hero-3"}, now=T3,
        scope="user", owner_id="u1", project_id="proj-a",
        authorization_ref=AUTH_U1, acting_user_id="u1", acting_project_id="proj-a",
    )
    e_generated = store.record_exposure(
        subject="glassmorphism", scene="web_hero", shown_at=T3, action="generated",
        source={"kind": "generation", "ref": "gen:u1:hero-4"}, now=T3,
        scope="user", owner_id="u1", project_id="proj-a",
        authorization_ref=AUTH_U1, acting_user_id="u1", acting_project_id="proj-a",
    )
    e_modified = store.record_exposure(
        subject="glassmorphism", scene="web_hero", shown_at=T3, action="modified",
        source={"kind": "modification", "ref": "edit:u1:hero-3"}, now=T3,
        scope="user", owner_id="u1", project_id="proj-a",
        authorization_ref=AUTH_U1, acting_user_id="u1", acting_project_id="proj-a",
    )
    # --- one rejection for u1 / proj-a (does not lower the professional judgment) --------
    e_rejected = store.record_exposure(
        subject="glassmorphism", scene="web_hero", shown_at=T3, action="rejected",
        reason="too much blur; text contrast is low",
        source={"kind": "rejection", "ref": "inbox:proj-a:feedback-8"}, now=T3,
        scope="user", owner_id="u1", project_id="proj-a",
        authorization_ref=AUTH_U1, acting_user_id="u1", acting_project_id="proj-a",
    )
    # --- u1 / proj-a: brand-consistent exposures (never fatigue by themselves) -----------
    brand_events = []
    for index, at in enumerate((T1, T2, T3)):
        brand_events.append(
            store.record_exposure(
                subject="brand-system", scene="settings_page", shown_at=at, action="shown",
                brand_consistent=True,
                source={"kind": "shown", "ref": "render:u1:brand-%d" % (index + 1)}, now=at,
                scope="user", owner_id="u1", project_id="proj-a",
                authorization_ref=AUTH_U1, acting_user_id="u1", acting_project_id="proj-a",
            )
        )
    # --- a second subject for the inferred preference: two observations ------------------
    inferred2 = store.record_preference(
        subject="minimalism",
        kind="inferred_preference",
        polarity="prefer",
        source={"kind": "choice", "ref": "choice:u1:9"},
        now=T0,
        scope="user",
        owner_id="u1",
        project_id="proj-a",
        scenes=["web_hero"],
        authorization_ref=AUTH_U1,
        confidence=0.6,
        decay={"mode": "exponential", "half_life_days": 30.0, "min_confidence": 0.2},
        acting_user_id="u1",
        acting_project_id="proj-a",
    )
    for index, at in enumerate((T2, T3)):
        store.record_exposure(
            subject="minimalism", scene="web_hero", shown_at=at, action="shown",
            source={"kind": "shown", "ref": "render:u1:min-%d" % (index + 1)}, now=at,
            scope="user", owner_id="u1", project_id="proj-a",
            authorization_ref=AUTH_U1, acting_user_id="u1", acting_project_id="proj-a",
        )

    # --- revoke `revocable`, then re-explore glassmorphism in mobile_sheet ----------------
    revoked = store.revoke(revocable["id"], "user changed their mind about mobile sheets", T3, acting_user_id="u1")
    reexplored = store.reexplore(
        "glassmorphism", "mobile_sheet", T3,
        scope="user", owner_id="u1", project_id="proj-a",
        reason="re-check glassmorphism on mobile sheets after revocation",
        revoked_preference_id=revocable["id"],
        acting_user_id="u1", acting_project_id="proj-a",
        authorization_ref=AUTH_U1,
    )

    # --- independent professional judgments (never touched by user preference/rejection) -
    judgment_glass = store.record_judgment(
        subject="glassmorphism",
        metric="craft_score",
        score=78.0,
        judges=["judge:panel-a", "judge:panel-b"],
        blind=True,
        basis="strong visual hierarchy and contrast; blur overlay is well controlled",
        recorded_at=T0,
        source={"kind": "independent_judge", "ref": "judge:round:1"},
    )
    judgment_min = store.record_judgment(
        subject="minimalism",
        metric="craft_score",
        score=81.0,
        judges=["judge:panel-a", "judge:panel-b"],
        blind=True,
        basis="clean grid and generous spacing",
        recorded_at=T0,
        source={"kind": "independent_judge", "ref": "judge:round:2"},
    )

    # --- inbox routing example (project-scope feedback becomes a project standard) ------
    route_plan = routing.route(
        {"text": "keep the project's glass cards on landing pages", "scope": "project",
         "subject": "glassmorphism", "polarity": "prefer", "source_ref": "inbox:proj-a:feedback-9"},
        project_id="proj-a", user_id="u1",
    )
    routed = routing.apply_route(store, route_plan, now=T3, authorization_ref=AUTH_PA) if route_plan["persisted"] else {"stored": False, "record": None}

    summary["records"] = {
        "preferences": [explicit["id"], task_c["id"], standard["id"], inferred["id"], expiring["id"],
                        other_project["id"], u2_pref["id"], revocable["id"], proj_b_standard["id"],
                        public_pref["id"], inferred2["id"]] + ([routed["record"]["id"]] if routed["record"] else []),
        "exposures": [e1["id"], e2["id"], e3["id"], e_generated["id"], e_modified["id"], e_rejected["id"]]
                     + [b["id"] for b in brand_events],
        "revoked": revoked["id"],
        "reexplored": reexplored["exploration"]["id"],
        "judgments": [judgment_glass["id"], judgment_min["id"]],
    }
    return summary


def main(argv=None):
    parser = argparse.ArgumentParser(description="Load the T08 synthetic scenario into a fresh store")
    parser.add_argument("store", help="empty store directory (a temp dir; never ~/.harness)")
    parser.add_argument("--now", default=T4)
    args = parser.parse_args(argv)
    if os.path.exists(args.store) and os.listdir(args.store):
        print("not ok - scenario needs an empty store directory: %s" % args.store, file=sys.stderr)
        return 1
    store = PreferenceStore(args.store)
    summary = load(store, now=args.now)
    print(json.dumps(summary, indent=2, sort_keys=True, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
