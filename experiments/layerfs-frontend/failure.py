"""Classify failed benchmark rounds into import failures, timeouts and artifact errors."""

IMPORT_FAILURE = "import_failure"
TIMEOUT = "timeout"
ARTIFACT_ERROR = "artifact_error"
OTHER_FAILURE = "other_failure"
OK = "ok"

FAILURE_CATEGORIES = (IMPORT_FAILURE, TIMEOUT, ARTIFACT_ERROR, OTHER_FAILURE)


class ImportFailure(RuntimeError):
    """Preparation failed before any artifact could be judged: clone, install, import, mount."""


class ArtifactError(RuntimeError):
    """A build ran but its artifact is missing, differs from the reference or was contaminated."""


class ArmTimeout(TimeoutError):
    """A whole measured round exceeded the per-round time limit."""


_ARTIFACT_HINTS = (
    "output mismatch",
    "output contamination",
    "dependency writes leaked",
    "seed changed",
    "empty build",
    "artifact",
    "dist",
)
_IMPORT_HINTS = (
    "project init",
    "project.init",
    "store.create",
    "store create",
    "home.init",
    "home init",
    "mount not confirmed",
    "workspace.mount",
    "workspace mount",
    "workspace.unmount",
    "branch.fork",
    "git clone",
    "submodule",
    "npm ci",
    "install",
    "no layerfs daemon",
    "cannot import",
    "prepare",
)
_TIMEOUT_HINTS = ("timed out", "timeout", "time limit", "exceeded")


def classify_traceback(text, exit_code=1, timed_out=False, phase=None):
    """Classify one failed arm round from its stderr text and exit state.

    ``phase`` may name the stage directly ("build" means an artifact error unless
    the process timed out); otherwise the exception class bench prints, then the
    message text, decides.  Exit 0 is never treated as a failure here — a
    missing or wrong result is judged separately by ``judge_result``.
    """
    if timed_out:
        return TIMEOUT
    if exit_code in (None, 0):
        return OK
    lowered = text.lower()
    if "armtimeout" in lowered or "timeoutexpired" in lowered or "timed out" in lowered:
        return TIMEOUT
    if "importfailure" in lowered:
        return IMPORT_FAILURE
    if "artifact" in lowered or "output mismatch" in lowered or "dependency writes leaked" in lowered:
        return ARTIFACT_ERROR
    for hint in _TIMEOUT_HINTS:
        if hint in lowered:
            return TIMEOUT
    if phase in ("build", "verify", "hash", "artifact"):
        return ARTIFACT_ERROR
    for hint in _ARTIFACT_HINTS:
        if hint in lowered:
            return ARTIFACT_ERROR
    for hint in _IMPORT_HINTS:
        if hint in lowered:
            return IMPORT_FAILURE
    if phase in ("prepare", "import", "mount", "install", "clone"):
        return IMPORT_FAILURE
    return OTHER_FAILURE


def classify_exception(exc, phase=None):
    """Classify a Python exception raised during an arm."""
    if isinstance(exc, ArmTimeout) or isinstance(exc, TimeoutError):
        return TIMEOUT
    if isinstance(exc, ArtifactError):
        return ARTIFACT_ERROR
    if isinstance(exc, ImportFailure):
        return IMPORT_FAILURE
    return classify_traceback(str(exc), exit_code=1, phase=phase)


def judge_result(exit_code, timed_out, stderr, result, phase=None):
    """Decide whether one arm round succeeded, and why not when it did not.

    A missing or contaminated result is never a success: exit 0 alone is not
    enough, the result file must exist, mark ``equivalent`` true, and carry
    finite timings.
    """
    if timed_out:
        return {"category": TIMEOUT, "stage": "round"}
    if exit_code != 0:
        return {"category": classify_traceback(stderr, exit_code, phase=phase), "stage": phase or "run"}
    if not isinstance(result, dict):
        return {"category": ARTIFACT_ERROR, "stage": "result"}
    if result.get("equivalent") is not True:
        return {"category": ARTIFACT_ERROR, "stage": "verify"}
    import math

    for key in ("prep_s", "build_s"):
        value = result.get(key)
        if not isinstance(value, (int, float)) or not math.isfinite(value):
            return {"category": ARTIFACT_ERROR, "stage": "result"}
    return {"category": OK, "stage": "done"}


def summarize_failures(outcomes):
    """Count each category over per-round outcome rows.

    ``outcomes`` are dicts with at least ``pair``, ``arm`` and ``category``.
    Success is exactly ``category == "ok"``; every other category is a failure.
    """
    counts = {"ok": 0, **{name: 0 for name in FAILURE_CATEGORIES}}
    by_arm = {}
    for row in outcomes:
        category = row.get("category", OTHER_FAILURE)
        if category not in counts:
            category = OTHER_FAILURE
        counts[category] += 1
        arm_counts = by_arm.setdefault(f"{row.get('pair')}:{row.get('arm')}", {"ok": 0, **{n: 0 for n in FAILURE_CATEGORIES}})
        arm_counts[category] += 1
    total = sum(counts.values())
    return {
        "total": total,
        "counts": counts,
        "failures_total": total - counts["ok"],
        "by_pair_arm": by_arm,
        "success_rate": (counts["ok"] / total) if total else None,
    }
