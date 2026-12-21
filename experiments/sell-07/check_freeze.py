#!/usr/bin/env python3
"""Thin wrapper: `python3 experiments/sell-07/check_freeze.py` checks the SELL-07 freeze
(thresholds, rules hash, sample generator hash, freeze digest, and — when results/dry-run.json
exists — that the freeze was written before the dry run started). Exit 0 ok, 1 refused, 2 unreadable.
Pass --no-dry-run to skip the dry-run check."""
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
args = [sys.executable, os.path.join(HERE, "feedback.py"), "check-freeze"]
dry_run = os.path.join(HERE, "results", "dry-run.json")
if os.path.exists(dry_run) and "--no-dry-run" not in sys.argv:
    args += ["--dry-run", dry_run]
sys.exit(subprocess.call(args))
