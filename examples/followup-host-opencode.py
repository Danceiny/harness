#!/usr/bin/env python3
"""OpenCode loopback adapter for a private test server, using Python 3.10+.

Copy as executable "adapter" under the private followup directory. Place a
trusted opencode-followup.json beside it with the loopback port and immutable
observations. See tests/followup-delivery-opencode.py. Do not point this
example at shared servers. A host record alone never proves screen display.
"""
from http.client import HTTPConnection
import json
import os
from pathlib import Path
import re

CONFIG = Path(__file__).resolve().with_name("opencode-followup.json")


def request(port, method, path, payload=None):
    client = HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        body = json.dumps(payload).encode() if payload is not None else None
        client.request(method, path, body=body, headers={"Content-Type": "application/json"})
        response = client.getresponse()
        if response.status != 200:
            raise RuntimeError("OpenCode did not confirm the request")
        return json.loads(response.read())
    finally:
        client.close()


def handle(event):
    config = json.loads(CONFIG.read_text())
    if event["host"] != "opencode" or not re.fullmatch("[0-9a-f]{48}", event["id"]):
        return "denied"
    session, message = event["session"], event["question"]
    if not (re.fullmatch("ses_[a-zA-Z0-9]+", session) and re.fullmatch("msg_[a-zA-Z0-9]+", message)):
        return "denied"
    keys = ("session", "question", "revision", "source")
    observations = [v for v in config["observations"] if all(event[k] == v[k] for k in keys)]
    if len(observations) != 1 or observations[0]["allow"] is not True:
        return "denied"
    observation = observations[0]
    endpoint = f"/session/{session}/message/{message}"
    port = config["port"]
    original = request(port, "GET", endpoint)
    info = original["info"]
    if (info["sessionID"] != session or info["id"] != message
            or info["role"] != "assistant" or not info["time"].get("completed")):
        return "denied"
    if event["action"] == "verify":
        return {"status": "verified", "major": observation["major"]}
    if event["major"] != observation["major"]:
        return "denied"
    # Add a new part after the assistant's final text. Never replace the
    # original content, impersonate the user, or ask the model to reply.
    part_id = "prt_zz" + event["id"]
    part = dict(id=part_id, sessionID=session, messageID=message, type="text",
                text="Harness update · " + observation["text"],
                metadata=dict(harnessDelivery=event["id"]))
    def status(record):
        for item in record["parts"]:
            if item["id"] == part_id:
                if all(item.get(k) == v for k, v in part.items()):
                    return "accepted"
                raise RuntimeError("Delivery ID conflict")
        return "absent"
    previous = status(original)
    if previous != "absent" or event["action"] == "receipt":
        return previous
    if event["action"] != "deliver":
        return "denied"
    request(port, "PATCH", endpoint + "/part/" + part_id, part)
    return status(request(port, "GET", endpoint))


if __name__ == "__main__":
    reply = handle(json.loads(os.environ["HARNESS_FOLLOWUP"]))
    print(json.dumps(reply if isinstance(reply, dict) else {"status": reply}))
