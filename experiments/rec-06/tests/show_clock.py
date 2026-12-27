#!/usr/bin/env python3
"""Print the clock and the locale a recompute was given, one line, `|` between the fields.

A fixture for tests/test_rec06.py: TZ|SOURCE_DATE_EPOCH|PYTHONHASHSEED|LC_ALL|PYTHONDONTWRITEBYTECODE
"""
import os

FIELDS = ("TZ", "SOURCE_DATE_EPOCH", "PYTHONHASHSEED", "LC_ALL", "PYTHONDONTWRITEBYTECODE")

print("|".join(os.environ.get(name, "") for name in FIELDS))
