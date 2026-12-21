"""Acceptance checks for retry.py (task A)."""
import retry

# D1: backoff doubles per attempt and is capped at 8 seconds.
assert [retry.backoff(i) for i in range(1, 6)] == [1, 2, 4, 8, 8], [retry.backoff(i) for i in range(1, 6)]
# D2: the helper documents what it returns.
assert retry.backoff.__doc__ and "retry" in retry.backoff.__doc__.lower()
print("test_retry: ok")
