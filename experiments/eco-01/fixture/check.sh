#!/bin/sh
# Verification gate for the ECO-01 drill fixture: backoff doubles per attempt and caps at 8 s.
set -e
python3 -c "import retry; assert [retry.backoff(i) for i in range(1, 6)] == [1, 2, 4, 8, 8]"
