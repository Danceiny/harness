"""Retry helper for the payments client (task A)."""


def backoff(attempt):
    """Seconds to wait before retry number `attempt` (1-based)."""
    return 2 ** (attempt - 1)
