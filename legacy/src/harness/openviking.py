"""OpenViking bridge: a context database as the engineer's long-term memory.

The engineer's own memory files stay the source of truth: they work offline and
a person can read and edit them. Where an OpenViking server is configured, the
bridge adds two things:

* **recall** — semantic search over everything OpenViking holds (memories,
  resources, skills), in `harness memory search` and in the session brief;
* **capture** — each remembered fact, and a short case record of every closed
  task, is sent to OpenViking as a session and committed, which is how
  OpenViking turns conversation into long-term memory.

Zero configuration when the `ov` CLI is already set up: the server URL and key
come from ``~/.openviking/ovcli.conf`` (or ``$OPENVIKING_CLI_CONFIG_FILE``).
Everything here is best effort with short timeouts — memory must never be the
reason work stops. The key is read, sent as a header, and never printed.

Built from OpenViking's published HTTP API (`/api/v1/search/find`,
`/api/v1/sessions`, `.../messages`, `.../commit`); exercised here against a
contract test server, not a live deployment.
"""
from __future__ import annotations

import json
import os
import urllib.error
import urllib.request
from pathlib import Path

from . import config, journal, util

DEFAULT_CLI_CONFIG = "~/.openviking/ovcli.conf"


class OpenVikingError(util.HarnessError):
    pass


def _cli_config_path(cfg: dict) -> Path:
    explicit = str(cfg.get("config_file") or "") or os.environ.get("OPENVIKING_CLI_CONFIG_FILE", "")
    return Path(explicit or DEFAULT_CLI_CONFIG).expanduser()


def settings() -> dict:
    """Where the server is, or {} when OpenViking is not in use.

    ``[memory] backend``: ``auto`` (default) uses OpenViking when a server URL
    can be found, ``files`` never does, ``openviking`` requires it.
    """
    memory_cfg = config.load_engineer()["memory"]
    backend = str(memory_cfg.get("backend") or "auto").lower()
    if backend == "files":
        return {}
    cfg = memory_cfg.get("openviking") or {}
    url = str(cfg.get("url") or "").strip()
    key = os.environ.get(str(cfg.get("api_key_env") or "OPENVIKING_API_KEY"), "").strip()
    cli_config = _cli_config_path(cfg)
    if cli_config.is_file():
        try:
            data = json.loads(cli_config.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            data = {}
        if isinstance(data, dict):
            url = url or str(data.get("url") or "").strip()
            key = key or str(data.get("api_key") or "").strip()
    if not url:
        if backend == "openviking":
            raise OpenVikingError(
                "[memory] backend is \"openviking\" but no server URL is known: set [memory.openviking] url "
                "in engineer.toml or configure the `ov` CLI (%s)" % cli_config)
        return {}
    try:
        timeout = float(cfg.get("timeout_seconds") or 4)
    except (TypeError, ValueError):
        timeout = 4.0
    return {"url": url.rstrip("/"), "key": key, "timeout": timeout, "source": str(cli_config) if not cfg.get("url") else "engineer.toml"}


def enabled() -> bool:
    try:
        return bool(settings())
    except OpenVikingError:
        return False


def _request(method: str, path: str, body=None, timeout: float | None = None):
    conf = settings()
    if not conf:
        raise OpenVikingError("OpenViking is not configured")
    headers = {"Accept": "application/json"}
    data = None
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode("utf-8")
        headers["Content-Type"] = "application/json"
    if conf["key"]:
        headers["Authorization"] = "Bearer " + conf["key"]
    request = urllib.request.Request(conf["url"] + path, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(request, timeout=timeout or conf["timeout"]) as response:
            raw = response.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as exc:
        detail = ""
        try:
            detail = util.one_line(exc.read().decode("utf-8", "replace"), 200)
        except OSError:
            pass
        raise OpenVikingError("OpenViking answered %s for %s %s" % (exc.code, path, detail)) from None
    except (urllib.error.URLError, OSError, ValueError) as exc:
        raise OpenVikingError("OpenViking is unreachable (%s)" % getattr(exc, "reason", exc)) from None
    try:
        payload = json.loads(raw) if raw.strip() else {}
    except ValueError:
        raise OpenVikingError("OpenViking returned something that is not JSON for %s" % path) from None
    if isinstance(payload, dict) and payload.get("status") == "error":
        error = payload.get("error") or {}
        raise OpenVikingError("OpenViking: %s" % (error.get("message") or error.get("code") or "error"))
    return payload.get("result", payload) if isinstance(payload, dict) else payload


def healthy(timeout: float = 2.0) -> bool:
    try:
        _request("GET", "/health", timeout=timeout)
        return True
    except OpenVikingError:
        return False


def find(query: str, limit: int = 5, context_type: str = "", target_uri: str = "", timeout: float | None = None) -> list:
    """Semantic search. Returns hits as dicts with kind, uri, score, abstract."""
    body = {"query": query, "limit": int(limit)}
    if context_type:
        body["context_type"] = context_type
    if target_uri:
        body["target_uri"] = target_uri
    result = _request("POST", "/api/v1/search/find", body, timeout=timeout) or {}
    hits = []
    for kind, key in (("memory", "memories"), ("resource", "resources"), ("skill", "skills")):
        for hit in result.get(key) or []:
            if isinstance(hit, dict) and hit.get("uri"):
                hits.append({"kind": kind, "uri": str(hit["uri"]), "score": hit.get("score"),
                             "abstract": util.one_line(str(hit.get("abstract") or hit.get("overview") or ""), 240)})
    hits.sort(key=lambda hit: hit["score"] if isinstance(hit["score"], (int, float)) else 0.0, reverse=True)
    return hits[:limit]


def capture(messages: list, timeout: float | None = None) -> dict:
    """Send messages as one session and commit it, so OpenViking extracts memory from them."""
    session = _request("POST", "/api/v1/sessions", {}, timeout=timeout) or {}
    session_id = session.get("session_id")
    if not session_id:
        raise OpenVikingError("OpenViking did not return a session id")
    for role, content in messages:
        _request("POST", "/api/v1/sessions/%s/messages" % session_id, {"role": role, "content": content},
                 timeout=timeout)
    committed = _request("POST", "/api/v1/sessions/%s/commit" % session_id, {}, timeout=timeout) or {}
    return {"session_id": session_id, "status": committed.get("status", ""), "task_id": committed.get("task_id")}


def remember(text: str, kind: str, project_id: str, name: str = "") -> dict:
    """Mirror one engineer memory into OpenViking."""
    engineer = config.load_engineer()["engineer"]
    where = "all projects" if project_id in ("", "*") else "project %s" % project_id
    content = "Remember this for future work (%s; applies to %s; noted by engineer %s%s):\n%s" % (
        kind, where, engineer["id"], ("; name: " + name) if name else "", text.strip())
    outcome = capture([("user", content)])
    journal.log("openviking.remember", name=name, memory_type=kind, session=outcome["session_id"])
    return outcome


def capture_task(project, task: dict, results=None, notes: str = "") -> dict:
    """A compact case record of a closed task: what was asked, what happened, what it took."""
    lines = ["Case record of a finished engineering task (project %s)." % project.id,
             "Task: %s" % task["title"]]
    if task.get("goal"):
        lines.append("Goal: %s" % task["goal"])
    if task.get("summary"):
        lines.append("Outcome: %s" % task["summary"])
    acceptance = [item["text"] for item in task.get("dod") or []]
    if acceptance:
        lines.append("Acceptance: " + "; ".join(acceptance[:8]))
    waived = ["%s (%s)" % (item["text"], item.get("why", "")) for item in task.get("dod") or [] if item["status"] == "waived"]
    if waived:
        lines.append("Waived: " + "; ".join(waived[:4]))
    if notes:
        lines.append("Notes from the handoff:\n%s" % util.truncate(notes, 2000))
    outcome = capture([("user", "\n".join(lines))])
    journal.log("openviking.capture", project=project, task=task["id"], session=outcome["session_id"])
    return outcome


def recall_for_brief(project, task: dict | None, limit: int = 3) -> list:
    """A few recalled lines for the session brief. Never raises; short timeout."""
    try:
        if not enabled() or not config.load_engineer()["memory"].get("recall_in_brief", True):
            return []
        query = " ".join(part for part in ((task or {}).get("title", ""), (task or {}).get("goal", ""), project.id) if part)
        hits = find(query, limit=limit, timeout=min(2.5, settings()["timeout"]))
    except util.HarnessError:
        return []
    return ["%s (%s)" % (hit["abstract"], hit["uri"]) for hit in hits if hit["abstract"]]


def describe() -> str:
    """Where the server is, for `harness doctor`. Host only; never the key."""
    conf = settings()
    if not conf:
        return ""
    return "%s (%s, %s)" % (conf["url"], "key set" if conf["key"] else "no key", "from " + conf["source"])
