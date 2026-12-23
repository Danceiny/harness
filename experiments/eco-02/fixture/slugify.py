"""Slug helper for the ECO-02 handoff fixture (before the fix)."""


def slug(text):
    return text.lower().replace(" ", "-")
