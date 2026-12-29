#!/usr/bin/env python3
"""Two simulated execution endpoints for ORG-X2 (issue #160), clearly labelled synthetic.

An *execution endpoint* here is the side that runs the work (the agent runner): it opens the
task, writes and commits the release note, runs the publish tool, records the site gate as
evidence and closes the task. Neither endpoint is a real agent tool: both are scripted Python
stand-ins driving the real `harness` binary in scratch homes of their own. They differ only in
how the runner reaches the publish gate:

  alpha  `harness x publish <release>` through the registered `[tools.publish]` operation
  beta   `harness prove -- sh scripts/publish.sh <release>` (the runner executes the script
         itself and keeps its output as evidence)

A real second execution endpoint (another agent tool, another machine) was not run here, so the
report records `second_endpoint: unverified`. The caller (`pilot.py`) supplies the world object
with `run`, `git`, `repo` and `env`; standard library only, Python 3.9+; no model calls.
"""
import re

TASK_ID = re.compile(r"T-[a-z0-9-]+")
E_ID = re.compile(r"E-\d{8}-[0-9a-f]{6}")

ENDPOINTS = [
    {
        "id": "alpha",
        "kind": "agent-runner-stand-in",
        "synthetic": True,
        "real_agent_tool": False,
        "publish_via": "harness x publish <release>",
        "note": "scripted Python stand-in; runs the publish through the registered [tools.publish] operation",
    },
    {
        "id": "beta",
        "kind": "agent-runner-stand-in",
        "synthetic": True,
        "real_agent_tool": False,
        "publish_via": "harness prove -- sh scripts/publish.sh <release>",
        "note": "scripted Python stand-in; runs the publish script directly under harness prove",
    },
]

SECOND_ENDPOINT = {
    "status": "unverified",
    "reason": "both endpoints are scripted Python stand-ins driving the same harness binary on one machine; "
              "no second real agent tool or machine was run",
}


def publish_command(endpoint, release, task_id):
    """The command one runner issues to publish a release note."""
    if endpoint == "alpha":
        return ["x", "publish", release]
    if endpoint == "beta":
        return ["prove", "-t", task_id, "--label", "publish %s" % release, "--", "sh", "scripts/publish.sh", release]
    raise ValueError("unknown endpoint %r" % (endpoint,))


def first_evidence(text):
    found = E_ID.search(text)
    return found.group(0) if found else ""


def release_note(release, author, title_prefix):
    return (
        "---\nrelease: %s\nauthor: %s\n---\n# %s %s\n\n- A note from the author.\n"
        % (release, author, title_prefix, release)
    )


def review_note(release, title_prefix, reviewer="tomas-reviewer"):
    return (
        "---\nrelease: %s\nreviewer: %s\ndecision: approved\n---\n# Review of %s %s\n"
        % (release, reviewer, title_prefix, release)
    )


def open_work(world, org, endpoint, release, title_prefix, author, reviewer=None):
    """Open the task, commit the release note (and the second-seat review when given)."""
    task_id = open_task(world, release, title_prefix, author)
    begin_work(world, endpoint, task_id, release, title_prefix, author, reviewer)
    return task_id


def open_task(world, release, title_prefix, author):
    """The task of one delivery. Its id counts up with every task of that project that has the same title."""
    title = "Publish release %s" % release
    proc = world.run(
        author,
        [
            "task", "new", title,
            "--due", "2h",
            "--goal", "publish %s %s with the site gate green" % (title_prefix, release),
            "--dod", "Release %s %s published with the site gate green" % (title_prefix, release),
            "--check", "site verify passes :: sh scripts/verify.sh",
        ],
        cwd=world.repo,
        verb="task new",
        expect=0,
    )
    found = TASK_ID.search(proc.stdout + proc.stderr)
    if found:
        task_id = found.group(0)
    else:
        # fall back to the board only when task new did not print the id
        listing = world.run(author, ["task", "list", "--json"], cwd=world.repo, verb="task list", expect=0)
        import json as _json
        task_id = ""
        for task in _json.loads(listing.stdout):
            if task.get("title") == title and task.get("state") not in ("done", "cancelled"):
                task_id = task["id"]
                break
        if not task_id:
            raise RuntimeError("task new printed no task id: %s" % (proc.stdout + proc.stderr))
    return task_id


def begin_work(world, endpoint, task_id, release, title_prefix, author, reviewer=None):
    """Start the task: commit the release note (and the second-seat review when given)."""
    world.run(
        author,
        ["checkpoint", "-t", task_id, "-m", "starting publish of %s (%s endpoint)" % (release, endpoint)],
        cwd=world.repo,
        verb="checkpoint",
        expect=0,
    )
    note = world.repo / "releases" / ("%s.md" % release)
    note.write_text(release_note(release, author, title_prefix), encoding="utf-8")
    world.git(["add", "-A"])
    world.git(["commit", "-q", "-m", "release: %s %s note" % (title_prefix, release)], engineer=author)
    if reviewer:
        add_review(world, release, title_prefix, author, reviewer)


def add_review(world, release, title_prefix, author, reviewer):
    reviews = world.repo / "reviews"
    reviews.mkdir(exist_ok=True)
    (reviews / ("%s.md" % release)).write_text(review_note(release, title_prefix, reviewer), encoding="utf-8")
    world.git(["add", "-A"])
    world.git(["commit", "-q", "-m", "review: %s approved by %s" % (release, reviewer)], engineer=reviewer)


def attempt(world, endpoint, author, task_id, release, title_prefix):
    """Publish once through the endpoint, prove the site gate, attest D1, check the DoD, try to close."""
    pub = world.run(author, publish_command(endpoint, release, task_id), cwd=world.repo, verb="publish")
    published = (world.repo / "dist" / "published" / ("%s.md" % release)).exists()
    pub_e = first_evidence(pub.stdout + pub.stderr)
    pub_tail = world.scrub((pub.stdout + pub.stderr).strip().splitlines()[-3:])
    gate = world.run(
        author,
        ["prove", "-t", task_id, "--label", "site gate", "--", "sh", "scripts/verify.sh"],
        cwd=world.repo,
        verb="prove gate",
    )
    gate_e = first_evidence(gate.stdout + gate.stderr)
    gate_out = gate.stdout + gate.stderr
    if gate_e and gate.returncode == 0 and "verify ok" in gate_out:
        world.run(
            author,
            ["dod", "attest", "D1", "-t", task_id, "--evidence", "site gate %s" % gate_e, "--quote", "verify ok"],
            cwd=world.repo,
            verb="dod attest",
            expect=0,
        )
    world.run(
        author,
        ["checkpoint", "-t", task_id, "-m", "closing: publish %s" % release],
        cwd=world.repo,
        verb="checkpoint",
        expect=0,
    )
    dc = world.run(author, ["dod", "check", "--json", "-t", task_id], cwd=world.repo, verb="dod check")
    try:
        import json
        check = json.loads(dc.stdout)
    except ValueError:
        check = {}
    items = {row.get("id", ""): row.get("status", "") for row in check.get("results", [])}
    dn = world.run(
        author,
        ["done", "-t", task_id, "--summary", "Published %s %s" % (title_prefix, release)],
        cwd=world.repo,
        verb="done",
    )
    closed = dn.returncode == 0
    return {
        "task": task_id,
        "release": release,
        "endpoint": endpoint,
        "publish_exit": pub.returncode,
        "publish_evidence": pub_e,
        "publish_output_tail": pub_tail,
        "published_copy": published,
        "gate_evidence": gate_e,
        "gate_exit": gate.returncode,
        "dod_check_exit": dc.returncode,
        "dod_done": bool(check.get("done")),
        "dod_items": items,
        "done_exit": dn.returncode,
        "closed": closed,
        "blocked_at_gate": pub.returncode != 0 and not published,
        "blocked": pub.returncode != 0 or not closed,
    }
