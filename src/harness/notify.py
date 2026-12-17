"""Reaching the human when the engineer is not in a foreground conversation.

``[notify] command`` in engineer.toml is any program: it receives one JSON event
on stdin and the same fields as ``HARNESS_EVENT_*`` environment variables. A
desktop notification, a chat webhook and an IM bot are all one line of config.
With no command configured, events are only journaled.
"""
from __future__ import annotations

import json
import os
import subprocess

from . import config, journal, util


def send(kind: str, title: str, body: str = "", project=None, task: str = "",
         request: str = "", urgent: bool = False) -> bool:
    """Deliver one event; returns True when a channel accepted it."""
    engineer = config.load_engineer()
    event = {
        "kind": kind,
        "title": util.one_line(title, 200),
        "body": body,
        "urgent": bool(urgent),
        "engineer": engineer["engineer"]["id"],
        "engineer_name": engineer["engineer"]["name"],
        "project": project.id if project is not None else "",
        "task": task,
        "request": request,
        "at": util.iso(util.now()),
    }
    command = (engineer["notify"].get("command") or "").strip()
    delivered = False
    if command:
        env = dict(os.environ)
        for key, value in event.items():
            env["HARNESS_EVENT_" + key.upper()] = ("true" if value else "false") if isinstance(value, bool) else str(value)
        try:
            proc = subprocess.run(
                command, shell=True, input=json.dumps(event, ensure_ascii=False).encode("utf-8"),
                stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, env=env,
                timeout=int(engineer["notify"].get("timeout_seconds") or 15),
            )
            delivered = proc.returncode == 0
            if not delivered:
                event["channel_error"] = util.one_line(proc.stderr.decode("utf-8", "replace"), 200)
        except (OSError, subprocess.TimeoutExpired) as exc:
            event["channel_error"] = util.one_line(str(exc), 200)
    details = {"event": kind, "title": event["title"], "delivered": delivered}
    for key in ("task", "request", "channel_error"):
        if event.get(key):
            details[key] = event[key]
    if urgent:
        details["urgent"] = True
    journal.log("notify", project=project, **details)
    return delivered
