"""Taste RSI T10 (#150): pre-registered repeated-exposure protocol and offline rehearsal.

Stdlib-only, Python 3.9 compatible, offline: no network, no model calls, no wall clock, no real
participants, no personal data. Every rehearsal output is synthetic; status stays
pending_real_audience.
"""
from __future__ import annotations

__all__ = ["exposure", "rehearse"]
