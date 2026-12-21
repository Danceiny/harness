#!/bin/sh
# The R&D workspace's verification gate: retry.py behaves and its tests pass.
set -e
python3 -c "import retry; assert [retry.backoff(i) for i in range(1, 6)] == [1, 2, 4, 8, 8]"
python3 test_retry.py
