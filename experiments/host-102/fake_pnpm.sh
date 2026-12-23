#!/bin/sh
# Executable entry point for the deterministic pnpm stand-in (see fake_pnpm.py).
exec python3 "$(dirname "$0")/fake_pnpm.py" "$@"
