#!/bin/sh
# Install the pinned Gear version (rsi-gear v0.2.5) into a scratch directory and print the
# PYTHONPATH that makes `gear.algorithms.ace.ACE` importable. Nothing is installed into the
# harness binary or into this repository: Gear is an external process dependency of this
# adapter only.
#
# Usage: sh experiments/rsi-007/adapter/install_gear.sh [DEST]
#   DEST defaults to a fresh mktemp directory; the clone is checked out at tag v0.2.5 and
#   every pinned file is hash-checked. Network is needed for this script only; the adapter
#   itself runs offline afterwards.
#
# Two ways to get the same Python package:
#   A. git clone --depth 1 --branch v0.2.5 https://github.com/rsi-gear/gear DEST/gear
#      -> PYTHONPATH=DEST/gear/python (the package is pure Python; ACE needs no third-party
#         dependency at import time — psutil, PyYAML and tomli_w are only needed by other
#         Gear modules such as the benchmark runner)
#   B. npm install rsi-gear@0.2.5 (the published package carries the same python/gear tree);
#      `gear setup --python python3` builds Gear's own managed venv under $HOME/.local/share/gear.
#
# The harness CLI never imports Gear: no crate, no Python runtime, nothing added to the binary.
set -eu

PIN_TAG=v0.2.5
PIN_COMMIT=cb89ebaf8602b613682d41e501d3e549246b8e1c
ACE_SHA=fd788dc2af7119de20cc23ab4a0b338ba6e612644c1ae5b2a4ba843a090dbae6
PLAYBOOK_SHA=ef3e543008b4dc03346ab8bc7f79fe2622240d9d9dafb03eb05e65f1f2a68d0f
DEST=${1:-$(mktemp -d "${TMPDIR:-/tmp}/rsi007-gear.XXXXXX")}
GEAR="$DEST/gear"

if [ ! -d "$GEAR/.git" ]; then
  mkdir -p "$DEST"
  git clone -q --depth 1 --branch "$PIN_TAG" https://github.com/rsi-gear/gear "$GEAR"
fi
HEAD=$(git -C "$GEAR" rev-parse HEAD)
if [ "$HEAD" != "$PIN_COMMIT" ]; then
  echo "install_gear: $GEAR is at $HEAD, expected $PIN_COMMIT ($PIN_TAG)" >&2
  exit 1
fi
sha() { python3 -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$1"; }
check() { # file expected
  got=$(sha "$1")
  if [ "$got" != "$2" ]; then
    echo "install_gear: $1 sha256 $got differs from pinned $2" >&2
    exit 1
  fi
}
check "$GEAR/python/gear/algorithms/ace.py" "$ACE_SHA"
check "$GEAR/python/gear/memory/playbook.py" "$PLAYBOOK_SHA"

python3 - "$GEAR/python" <<'PY'
import sys
sys.path.insert(0, sys.argv[1])
import gear
from gear.algorithms.ace import ACE
from gear.memory.playbook import MergePlaybook
print(f"gear {gear.__version__}: ACE and MergePlaybook import (no third-party dependency needed)")
PY
echo "PYTHONPATH=$GEAR/python"
