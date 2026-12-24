"""Taste RSI T08 (#148): isolated personal preference, actual exposure and professional aesthetic
judgment.

Stdlib-only, Python 3.9 compatible, offline (no network, no model calls, no wall clock), never the
real ~/.harness.

Modules:
  model.py     record model + schema validation (reuses T01 `taste.py` helpers)
  exposure.py  per-scene exposure, decay, confidence, rejection signal, fatigue assessment
  store.py     file-backed isolated store: record_preference, record_exposure, revoke,
               reexplore, brief, exposure_score, record_judgment, professional_score
  routing.py   inbox feedback scope routing (personal | task | project | none)
  pref.py      CLI
"""
from __future__ import annotations

from .model import PreferenceError, parse_instant, validate_record  # noqa: F401
from .store import PreferenceStore  # noqa: F401
