"""ATT-01 decision queue: read-only, never sends or authorizes anything.

The pure core is `snapshot(events)`: ordered events in, the pending human decisions out.
On top of it, a small persisted state file (`harness.att01.state/v1`) lets a restarted
process remember which reminders were already sent and which decisions are still pending.

CLI:
  python3 -B decisions.py                 # old stdin mode: events JSON on stdin -> snapshot JSON
  python3 -B decisions.py replay [FILE]   # same, as a subcommand (reads stdin when FILE is -)
  python3 -B decisions.py ingest [FILE]   # apply events (JSON array or JSONL) and persist state
  python3 -B decisions.py show [--json]   # read-only queue listing
"""
from __future__ import annotations

import argparse
import json
import os
import sys
import tempfile

STATE_SCHEMA = "harness.att01.state/v1"
KEY_FIELDS = ("task", "kind", "scope", "request")


class StateError(ValueError):
    """The state file cannot be used as it stands."""


def snapshot(events):
    pending = {}
    seen = set()
    for event in events:
        key = tuple(event[k] for k in ("task", "kind", "scope", "request"))
        token = (*key, event["revision"])
        action = event["action"]
        if action == "notified":
            seen.add(token)
        elif action == "resolved":
            if key in pending and pending[key]["revision"] == event["revision"]:
                del pending[key]
        elif action == "needs_human":
            if key not in pending or event["revision"] > pending[key]["revision"]:
                pending[key] = event
        elif action != "auto_retry":
            raise ValueError(action)

    def priority(pair):
        key, item = pair
        return (not item["active_harm"], item["deadline"], item["reversible"], key)

    return [dict(item, reminder_due=(*key, item["revision"]) not in seen)
            for key, item in sorted(pending.items(), key=priority)]


# --- persisted state --------------------------------------------------------------------------

def empty_state():
    return {"schema": STATE_SCHEMA, "applied": 0, "pending": [], "notified": []}


def _key(event):
    try:
        return tuple(event[field] for field in KEY_FIELDS)
    except (KeyError, TypeError) as error:
        raise ValueError("event is missing %s: %r" % (error, event))


def _token(key, revision):
    return (*key, revision)


def _state_maps(state):
    pending = {}
    for item in state.get("pending", []):
        if not isinstance(item, dict):
            raise StateError("pending entry is not an object")
        pending[_key(item)] = item
    notified = set()
    for token in state.get("notified", []):
        if not isinstance(token, list) or len(token) != 5:
            raise StateError("notified token must have 5 fields")
        notified.add(tuple(token))
    return pending, notified


def _store(state, pending, notified):
    state["pending"] = [item for _, item in sorted(pending.items(), key=lambda pair: pair[0])]
    state["notified"] = [
        list(token)
        for token in sorted(notified, key=lambda token: tuple(str(part) for part in token))
    ]


def validate_state(state):
    if not isinstance(state, dict):
        raise StateError("state must be a JSON object")
    if state.get("schema") != STATE_SCHEMA:
        raise StateError("unknown state schema %r (expected %s)" % (state.get("schema"), STATE_SCHEMA))
    if not isinstance(state.get("pending", []), list):
        raise StateError("pending must be a list")
    if not isinstance(state.get("notified", []), list):
        raise StateError("notified must be a list")
    _state_maps(state)
    return state


def load_state(path):
    if not os.path.exists(path):
        return empty_state()
    try:
        with open(path, "r", encoding="utf-8") as handle:
            state = json.load(handle)
    except (OSError, ValueError) as error:
        raise StateError("%s: %s" % (path, error))
    return validate_state(state)


def save_state(path, state):
    directory = os.path.dirname(os.path.abspath(path))
    os.makedirs(directory, exist_ok=True)
    validate_state(state)
    text = json.dumps(state, indent=2, ensure_ascii=False, sort_keys=True) + "\n"
    handle = tempfile.NamedTemporaryFile(
        "w", encoding="utf-8", dir=directory, prefix=".att01-state-", suffix=".tmp", delete=False
    )
    try:
        handle.write(text)
        handle.flush()
        os.fsync(handle.fileno())
        handle.close()
        os.replace(handle.name, path)
    except BaseException:
        try:
            os.unlink(handle.name)
        except OSError:
            pass
        raise


def _with_fingerprint_revision(key, event, pending, notified):
    """Adapter events carry `revision: 1` and a `fingerprint` of the observed facts.

    Maps them onto the monotonic revision of the queue deterministically: an unchanged
    fingerprint keeps the revision (no new reminder once notified); changed facts bump it
    (a new revision replaces and re-reminds); an item that reappears after it was notified
    gets the next revision above the notified ones (so it is reminded again)."""
    if "fingerprint" not in event or "revision" not in event:
        return event
    current = pending.get(key)
    if current is not None:
        if current.get("fingerprint") == event["fingerprint"]:
            return None  # nothing changed
        revision = max(int(event.get("revision", 1)), int(current.get("revision", 0)) + 1)
        return dict(event, revision=revision)
    seen = [token[4] for token in notified if token[:4] == key]
    revision = int(event.get("revision", 1))
    if seen and revision <= max(seen):
        revision = max(seen) + 1
    return dict(event, revision=revision)


def apply_events(state, events):
    """Apply ordered events to `state` with exactly the transitions of `snapshot`.

    A `needs_human` event that carries a `fingerprint` (the read-only harness adapter's events)
    keeps its revision while the facts are unchanged and bumps it when they change."""
    validate_state(state)
    pending, notified = _state_maps(state)
    for event in events:
        if not isinstance(event, dict):
            raise ValueError("event must be an object: %r" % (event,))
        key = _key(event)
        revision = event["revision"]
        action = event["action"]
        token = _token(key, revision)
        if action == "notified":
            notified.add(token)
        elif action == "resolved":
            if key in pending and pending[key]["revision"] == revision:
                del pending[key]
        elif action == "needs_human":
            chosen = _with_fingerprint_revision(key, event, pending, notified)
            if chosen is None:
                pass
            elif key not in pending or chosen["revision"] > pending[key]["revision"]:
                pending[key] = dict(chosen)
        elif action != "auto_retry":
            raise ValueError(action)
        state["applied"] = int(state.get("applied", 0)) + 1
    _store(state, pending, notified)
    return state


def queue_rows(state):
    """The pending decisions, ordered active harm first, then earliest deadline, then
    irreversible first. Missing deadlines sort last."""
    pending, notified = _state_maps(state)

    def priority(pair):
        key, item = pair
        deadline = item.get("deadline")
        return (
            not bool(item.get("active_harm", False)),
            deadline is None,
            deadline if deadline is not None else 0,
            bool(item.get("reversible", False)),
            key,
        )

    rows = []
    for key, item in sorted(pending.items(), key=priority):
        row = dict(item)
        row["reminder_due"] = _token(key, item["revision"]) not in notified
        rows.append(row)
    return rows


def reconcile_harness(state, events, streams):
    """`resolved` events for harness-sourced decisions that disappeared from a poll whose
    stream was read successfully. A failed stream never resolves anything."""
    current = {_key(event) for event in events if event.get("action") == "needs_human"}
    pending, _ = _state_maps(state)
    resolved = []
    for key, item in pending.items():
        if item.get("source") != "harness" or key in current:
            continue
        stream = item.get("stream")
        if stream == "auth":
            read_ok = bool(streams.get("auth"))
        elif stream == "tasks":
            read_ok = bool(streams.get("tasks"))
        elif stream == "dod":
            read_ok = item.get("task") in (streams.get("dod") or [])
        else:
            read_ok = False
        if read_ok:
            resolved.append({
                "task": key[0],
                "kind": key[1],
                "scope": key[2],
                "request": key[3],
                "revision": item["revision"],
                "action": "resolved",
                "source": "harness",
            })
    return resolved


def default_state_path():
    home = os.environ.get("HARNESS_HOME") or os.path.join(os.path.expanduser("~"), ".harness")
    return os.path.join(home, "att-01-state", "state.json")


# --- input / output ---------------------------------------------------------------------------

def load_events(text):
    """Events from a JSON array, a single JSON object, or JSON Lines."""
    text = text.strip()
    if not text:
        return []
    try:
        parsed = json.loads(text)
    except ValueError:
        events = []
        for number, line in enumerate(text.splitlines(), 1):
            line = line.strip()
            if not line:
                continue
            try:
                parsed_line = json.loads(line)
            except ValueError as error:
                raise ValueError("line %d is not JSON: %s" % (number, error))
            if not isinstance(parsed_line, dict):
                raise ValueError("line %d is not an event object" % number)
            events.append(parsed_line)
        return events
    if isinstance(parsed, dict):
        return [parsed]
    if isinstance(parsed, list):
        return parsed
    raise ValueError("events must be a JSON array, object or JSON Lines")


def render_queue(rows):
    if not rows:
        return "queue is empty: no human decision is waiting."
    lines = [
        "human decision queue — active harm first, then earliest deadline, then irreversible first",
        "",
    ]
    for index, row in enumerate(rows, 1):
        deadline = row.get("deadline")
        lines.append(
            "%d. [%s] task=%s scope=%s request=%s revision=%s"
            % (
                index,
                row.get("kind", ""),
                row.get("task", ""),
                row.get("scope", ""),
                row.get("request", ""),
                row.get("revision", ""),
            )
        )
        lines.append(
            "   decider: %s | deadline: %s | active_harm: %s | reversible: %s"
            % (
                row.get("owner", ""),
                "none" if deadline is None else deadline,
                "yes" if row.get("active_harm") else "no",
                "yes" if row.get("reversible") else "no",
            )
        )
        lines.append("   delay_cost: %s" % row.get("delay_cost", ""))
        lines.append("   recommendation: %s" % row.get("recommendation", ""))
        lines.append("   evidence: %s" % row.get("evidence", ""))
        lines.append("   reminder_due: %s" % ("yes" if row.get("reminder_due") else "no"))
    return "\n".join(lines)


def print_rows(rows, as_json):
    if as_json:
        print(json.dumps(rows, indent=2, ensure_ascii=False))
    else:
        print(render_queue(rows))


def _read_input(path):
    if path in (None, "-"):
        return sys.stdin.read()
    with open(path, "r", encoding="utf-8") as handle:
        return handle.read()


# --- CLI --------------------------------------------------------------------------------------

def _cmd_replay(args):
    events = load_events(_read_input(args.file))
    if args.state:
        state = load_state(args.state)
        state = apply_events(state, events)
        print_rows(queue_rows(state), as_json=True)
    else:
        print(json.dumps(snapshot(events), indent=2, ensure_ascii=False))
    return 0


def _cmd_ingest(args):
    state_path = args.state or default_state_path()
    state = load_state(state_path)
    problems = []
    if args.from_harness:
        here = os.path.dirname(os.path.abspath(__file__))
        if here not in sys.path:
            sys.path.insert(0, here)
        import sources

        if not args.harness_home:
            print("error: --from-harness needs --harness-home <scratch HARNESS_HOME> (never scan the real home)",
                  file=sys.stderr)
            return 2
        now = args.now or sources.now_iso()
        result = sources.read_harness_events(
            args.binary, os.path.abspath(args.cwd), args.harness_home, now, home=args.home
        )
        events = result["events"]
        problems = result["problems"]
        events = events + reconcile_harness(state, events, result["streams"])
    else:
        events = load_events(_read_input(args.file))
    apply_events(state, events)
    save_state(state_path, state)
    for problem in problems:
        print("att01 adapter: %s" % problem, file=sys.stderr)
    print_rows(queue_rows(state), as_json=True)
    return 0


def _cmd_show(args):
    state_path = args.state or default_state_path()
    state = load_state(state_path)
    print_rows(queue_rows(state), as_json=args.json)
    return 0


def build_parser():
    parser = argparse.ArgumentParser(
        prog="decisions.py",
        description="ATT-01 read-only human-decision queue. Never sends a notification or approves anything.",
    )
    sub = parser.add_subparsers(dest="command")

    replay = sub.add_parser("replay", help="replay ordered events into a queue (no writes)")
    replay.add_argument("file", nargs="?", default="-", help="events file (default: stdin)")
    replay.add_argument("--state", help="apply the events on top of this state file (in memory only)")
    replay.set_defaults(func=_cmd_replay)

    ingest = sub.add_parser("ingest", help="apply events and persist the state file")
    ingest.add_argument("file", nargs="?", default="-", help="events file (default: stdin)")
    ingest.add_argument("--state", help="state file (default: $HARNESS_HOME/att-01-state/state.json)")
    ingest.add_argument("--from-harness", action="store_true",
                        help="poll the real harness binary read-only and ingest what it maps")
    ingest.add_argument("--binary", help="harness binary path (HARNESS_BIN or target/debug/harness)")
    ingest.add_argument("--cwd", default=".", help="project directory the harness commands run in")
    ingest.add_argument("--harness-home", default=None, help="scratch HARNESS_HOME the adapter reads")
    ingest.add_argument("--home", default=None, help="scratch HOME for the harness commands")
    ingest.add_argument("--now", default=None, help="fixed clock (RFC3339 UTC) for the harness commands")
    ingest.set_defaults(func=_cmd_ingest)

    show = sub.add_parser("show", help="read-only queue listing from the state file")
    show.add_argument("--state", help="state file (default: $HARNESS_HOME/att-01-state/state.json)")
    show.add_argument("--json", action="store_true", help="print rows as JSON")
    show.set_defaults(func=_cmd_show)
    return parser


def main(argv=None):
    argv = sys.argv[1:] if argv is None else list(argv)
    if not argv:
        try:
            events = json.load(sys.stdin)
        except ValueError as error:
            print("error: stdin is not JSON: %s" % error, file=sys.stderr)
            return 2
        print(json.dumps(snapshot(events), indent=2, ensure_ascii=False))
        return 0
    parser = build_parser()
    args = parser.parse_args(argv)
    if not getattr(args, "func", None):
        parser.print_help()
        return 0
    try:
        return args.func(args)
    except (StateError, ValueError, OSError) as error:
        print("error: %s" % error, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
