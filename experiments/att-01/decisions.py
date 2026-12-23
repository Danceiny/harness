"""Read ordered JSON events from stdin. Never send or authorize anything."""
import json
import sys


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


if __name__ == "__main__":
    print(json.dumps(snapshot(json.load(sys.stdin)), indent=2, ensure_ascii=False))
