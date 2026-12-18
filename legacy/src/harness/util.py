"""Small shared helpers: time, ids, atomic files, locks, git."""
from __future__ import annotations

import contextlib
import datetime as dt
import hashlib
import json
import os
import re
import subprocess
import tempfile
import time
from pathlib import Path

try:
    import fcntl
except ImportError:  # pragma: no cover - Windows: locks become no-ops
    fcntl = None

UTC = dt.timezone.utc


class HarnessError(Exception):
    """A user-facing error: the CLI prints the message and exits 1."""

    exit_code = 1


class Refused(HarnessError):
    """Only the human may do this. Exit 4, like a denied authorization: refused, not failed."""

    exit_code = 4


# --- time ---------------------------------------------------------------------

def now() -> dt.datetime:
    """Current UTC time. ``HARNESS_NOW`` (ISO 8601) pins it, for tests and replays."""
    fake = os.environ.get("HARNESS_NOW")
    if fake:
        return parse_iso(fake)
    return dt.datetime.now(UTC).replace(microsecond=0)


def local_tz(moment: dt.datetime | None = None) -> dt.tzinfo:
    """The machine's UTC offset as it is at ``moment`` (now, by default): it changes with daylight saving."""
    return (moment or dt.datetime.now(UTC)).astimezone().tzinfo or UTC


def _from_wall_clock(naive: dt.datetime) -> dt.datetime:
    """A wall-clock reading on this machine, as UTC — with the offset in force on that day, not today's."""
    return naive.astimezone(UTC)


def iso(moment: dt.datetime) -> str:
    return moment.astimezone(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")


def parse_iso(text: str) -> dt.datetime:
    raw = text.strip()
    if raw.endswith(("Z", "z")):
        raw = raw[:-1] + "+00:00"
    try:
        moment = dt.datetime.fromisoformat(raw)
    except ValueError:
        raise HarnessError("not an ISO 8601 time: %r" % text) from None
    if moment.tzinfo is None:
        moment = _from_wall_clock(moment)
    return moment.astimezone(UTC).replace(microsecond=0)


def local_stamp(moment: dt.datetime) -> str:
    """``2026-12-17 21:40 +08 Thu`` — what a person reads off a wall clock."""
    local = moment.astimezone()  # the offset in force at that moment
    offset = local.strftime("%z")  # +0800
    short = offset[:3] if offset.endswith("00") else offset[:3] + ":" + offset[3:]
    return "%s %s %s" % (local.strftime("%Y-%m-%d %H:%M"), short, local.strftime("%a"))


_DURATION_PART = re.compile(r"(\d+(?:\.\d+)?)\s*(w|d|h|m|s)", re.IGNORECASE)
_UNIT_SECONDS = {"w": 604800, "d": 86400, "h": 3600, "m": 60, "s": 1}


def parse_duration(text: str) -> dt.timedelta:
    """``90m``, ``1h30m``, ``2d``, ``1.5h``."""
    raw = text.strip().lower()
    position, seconds = 0, 0.0
    for match in _DURATION_PART.finditer(raw):
        if raw[position:match.start()].strip():
            break
        seconds += float(match.group(1)) * _UNIT_SECONDS[match.group(2).lower()]
        position = match.end()
    if position == 0 or raw[position:].strip():
        raise HarnessError("not a duration: %r (try 90m, 1h30m, 2d)" % text)
    return dt.timedelta(seconds=int(seconds))


def parse_when(text: str, base: dt.datetime | None = None) -> dt.datetime:
    """A deadline: a duration from now, ``HH:MM`` local (today, else tomorrow), or ISO."""
    base = base or now()
    raw = text.strip()
    if re.fullmatch(r"\d{1,2}:\d{2}", raw):
        hour, minute = (int(part) for part in raw.split(":"))
        if hour > 23 or minute > 59:
            raise HarnessError("not a time of day: %r" % text)
        # Wall-clock arithmetic: "09:00" tomorrow is 09:00 on the clock even when the
        # clocks change tonight.
        wall = base.astimezone().replace(tzinfo=None)
        target = wall.replace(hour=hour, minute=minute, second=0, microsecond=0)
        if target <= wall:
            target += dt.timedelta(days=1)
        return _from_wall_clock(target).replace(microsecond=0)
    if re.fullmatch(r"(\d+(?:\.\d+)?\s*[wdhmsWDHMS]\s*)+", raw):
        return base + parse_duration(raw)
    return parse_iso(raw)


def human_delta(delta: dt.timedelta) -> str:
    """``42m``, ``3h10m``, ``2d4h``; negative deltas get a leading minus."""
    seconds = int(delta.total_seconds())
    sign = "-" if seconds < 0 else ""
    seconds = abs(seconds)
    if seconds < 60:
        return "%s%ds" % (sign, seconds)
    minutes = seconds // 60
    if minutes < 60:
        return "%s%dm" % (sign, minutes)
    hours, minutes = divmod(minutes, 60)
    if hours < 24:
        return "%s%dh%s" % (sign, hours, ("%dm" % minutes) if minutes else "")
    days, hours = divmod(hours, 24)
    return "%s%dd%s" % (sign, days, ("%dh" % hours) if hours else "")


# --- text and ids ---------------------------------------------------------------

def slugify(text: str, limit: int = 40) -> str:
    slug = re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-")
    slug = slug[:limit].rstrip("-")
    if len(slug) < 3:  # e.g. a title written entirely in CJK
        slug = hashlib.sha1(text.encode("utf-8")).hexdigest()[:6]
    return slug


def digest(text: str, length: int = 12) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()[:length]


def new_id(prefix: str) -> str:
    """``E-20261217-ab12cd``: sortable by day, unique without a shared counter."""
    return "%s-%s-%s" % (prefix, now().strftime("%Y%m%d"), os.urandom(3).hex())


def truncate(text: str, limit: int) -> str:
    """At most ``limit`` characters, the last one an ellipsis when something was cut."""
    if limit <= 0:
        return ""
    if len(text) <= limit:
        return text
    return text[:limit - 1].rstrip() + "…"


def one_line(text: str, limit: int = 200) -> str:
    return truncate(" ".join(text.split()), limit)


def glob_match(path: str, pattern: str) -> bool:
    """Path glob where ``**`` spans directories and ``*`` stays inside one."""
    out, i = [], 0
    while i < len(pattern):
        char = pattern[i]
        if pattern.startswith("**/", i):
            out.append("(?:.*/)?")
            i += 3
        elif pattern.startswith("**", i):
            out.append(".*")
            i += 2
        elif char == "*":
            out.append("[^/]*")
            i += 1
        elif char == "?":
            out.append("[^/]")
            i += 1
        else:
            out.append(re.escape(char))
            i += 1
    return re.fullmatch("".join(out), path) is not None


# --- files ----------------------------------------------------------------------

def atomic_write(path: Path, text: str, mode: int = 0o644) -> None:
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    handle, temp = tempfile.mkstemp(dir=str(path.parent), prefix="." + path.name + ".", suffix=".tmp")
    try:
        with os.fdopen(handle, "w", encoding="utf-8", newline="") as out:  # line endings exactly as given
            out.write(text)
        os.chmod(temp, mode)
        os.replace(temp, str(path))
    except BaseException:
        with contextlib.suppress(OSError):
            os.unlink(temp)
        raise


def read_json(path: Path, default=None):
    try:
        with open(path, "r", encoding="utf-8") as handle:
            return json.load(handle)
    except FileNotFoundError:
        return default
    except json.JSONDecodeError as exc:
        raise HarnessError("%s is not valid JSON (%s)" % (path, exc)) from None


def write_json(path: Path, value, mode: int = 0o644) -> None:
    atomic_write(path, json.dumps(value, indent=2, ensure_ascii=False, sort_keys=False) + "\n", mode)


@contextlib.contextmanager
def locked(path: Path, timeout: float = 15.0):
    """Exclusive advisory lock on ``<path>.lock`` (POSIX); many agents share one home."""
    lock = Path(str(path) + ".lock")
    lock.parent.mkdir(parents=True, exist_ok=True)
    if fcntl is None:  # pragma: no cover
        yield
        return
    handle = os.open(str(lock), os.O_RDWR | os.O_CREAT, 0o644)
    try:
        deadline = time.monotonic() + timeout
        while True:
            try:
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except BlockingIOError:
                if time.monotonic() > deadline:
                    raise HarnessError("another harness process holds %s" % lock) from None
                time.sleep(0.05)
        yield
    finally:
        with contextlib.suppress(OSError):
            fcntl.flock(handle, fcntl.LOCK_UN)
        os.close(handle)


@contextlib.contextmanager
def updating_json(path: Path, default_factory=dict, mode: int = 0o644):
    """Lock, load, yield for mutation, save."""
    with locked(path):
        value = read_json(path)
        if value is None:
            value = default_factory()
        yield value
        write_json(path, value, mode)


def append_jsonl(path: Path, record: dict) -> None:
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    line = json.dumps(record, ensure_ascii=False, sort_keys=False) + "\n"
    # One write() of an O_APPEND file is atomic for these sizes on local filesystems.
    with open(path, "a", encoding="utf-8") as handle:
        handle.write(line)


def read_jsonl(path: Path) -> list:
    records = []
    try:
        with open(path, "r", encoding="utf-8") as handle:
            for line in handle:
                line = line.strip()
                if not line:
                    continue
                try:
                    records.append(json.loads(line))
                except json.JSONDecodeError:
                    continue  # a torn line must not take the whole log down
    except FileNotFoundError:
        pass
    return records


def dir_size(path: Path) -> int:
    total = 0
    for root, _dirs, files in os.walk(str(path)):
        for name in files:
            with contextlib.suppress(OSError):
                total += os.lstat(os.path.join(root, name)).st_size
    return total


def human_size(size: float) -> str:
    for unit in ("B", "KB", "MB", "GB"):
        if size < 1024 or unit == "GB":
            return ("%d %s" % (size, unit)) if unit == "B" else ("%.1f %s" % (size, unit))
        size /= 1024.0
    return "%.1f GB" % size


# --- git --------------------------------------------------------------------------

def git(root, *args: str, timeout: int = 60, env: dict | None = None):
    """Run git in ``root``; returns (exit code, stdout, stderr), never raises on failure."""
    try:
        proc = subprocess.run(
            ["git", "-C", str(root)] + list(args),
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout, env=env,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        return 127, "", str(exc)
    return (proc.returncode,
            proc.stdout.decode("utf-8", "replace").strip(),
            proc.stderr.decode("utf-8", "replace").strip())


def git_toplevel(cwd) -> Path | None:
    code, out, _ = git(cwd, "rev-parse", "--show-toplevel")
    return Path(out) if code == 0 and out else None


def git_head(root) -> str:
    code, out, _ = git(root, "rev-parse", "HEAD")
    return out if code == 0 else ""


def git_branch(root) -> str:
    code, out, _ = git(root, "rev-parse", "--abbrev-ref", "HEAD")
    return out if code == 0 else ""


def git_status(root) -> list | None:
    """[(XY, path)] for every changed or untracked path, or None when git could not look (never 'clean').

    Read from ``--porcelain -z``: paths arrive unquoted, a rename names its new
    path, and the leading blank of a status code is not lost to trimming.
    """
    try:
        proc = subprocess.run(
            ["git", "-C", str(root), "status", "--porcelain=v1", "-z", "--untracked-files=all"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)
    except (OSError, subprocess.TimeoutExpired):
        return None
    if proc.returncode != 0:
        return None
    parts = proc.stdout.decode("utf-8", "replace").split("\0")
    entries, index = [], 0
    while index < len(parts):
        part = parts[index]
        index += 1
        if len(part) < 4:
            continue
        code, path = part[:2], part[3:]
        entries.append((code, path))
        if "R" in code or "C" in code:
            index += 1  # the next field is the path it was renamed or copied from
    return entries


def git_status_lines(root) -> list | None:
    """One line per changed path (``XY path``), or None when git could not look."""
    entries = git_status(root)
    if entries is None:
        return None
    return ["%s %s" % entry for entry in entries]


def git_has_remote(root) -> bool:
    code, out, _ = git(root, "remote")
    return code == 0 and bool(out.strip())


def git_is_pushed(root) -> bool:
    code, out, _ = git(root, "branch", "-r", "--contains", "HEAD")
    return code == 0 and bool(out.strip())


def git_base(root, configured: str = "") -> str:
    """The commit a task's change is measured from: merge-base with the default branch."""
    candidates = [configured] if configured else []
    code, out, _ = git(root, "symbolic-ref", "--quiet", "refs/remotes/origin/HEAD")
    if code == 0 and out:
        candidates.append(out.replace("refs/remotes/", "", 1))
    candidates += ["origin/main", "origin/master", "main", "master"]
    for ref in candidates:
        code, out, _ = git(root, "merge-base", "HEAD", ref)
        if code == 0 and out:
            return out
    return ""


def git_changed_files(root, base: str) -> list | None:
    """Paths that differ from ``base`` including uncommitted and untracked ones."""
    if not base:
        return None
    files = set()
    code, out, _ = git(root, "diff", "--name-only", "-z", base + "...HEAD")
    if code != 0:
        return None
    files.update(path for path in out.split("\0") if path)
    status = git_status(root)
    if status is None:
        return None
    files.update(path for _code, path in status)
    return sorted(files)


def git_content_id(root, exclude: str = ".harness") -> str:
    """A tree id for the working tree as it stands (committed or not).

    The same content yields the same id before and after it is committed, so a
    check that passed on it need not run again. ``exclude`` keeps harness's own
    bookkeeping from invalidating that.
    """
    code, index_path, _ = git(root, "rev-parse", "--git-path", "index")
    if code != 0:
        return ""
    source = Path(index_path)
    if not source.is_absolute():
        source = Path(root) / source
    with tempfile.TemporaryDirectory(prefix="harness-index-") as scratch:
        temp_index = os.path.join(scratch, "index")
        if source.exists():
            with open(source, "rb") as src, open(temp_index, "wb") as dst:
                dst.write(src.read())
        env = dict(os.environ, GIT_INDEX_FILE=temp_index)
        pathspec = ["--", ".", ":(exclude)%s" % exclude] if exclude else ["--", "."]
        code, _, _ = git(root, "add", "-A", *pathspec, env=env, timeout=300)
        if code != 0:
            return ""
        if exclude:
            git(root, "rm", "-r", "-q", "--cached", "--ignore-unmatch", "--", exclude, env=env)
        code, out, _ = git(root, "write-tree", env=env, timeout=120)
        return out if code == 0 else ""
