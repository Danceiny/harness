# Sharing follow-up facts

[简体中文](followup-team.zh-CN.md)

Personal follow-ups work without the team service. The optional service exposes approved
summaries on demand. Clients submit source references. They do not upload the conversation,
tool output, or the private fact store.

## Trust boundary

Use a dedicated service account with a private project checkout and engineer home. Run
`harness followup serve` from that fixed checkout once per request. An authenticated
transport such as a server-controlled SSH forced command must set `HARNESS_TEAM_PRINCIPAL`
from the authenticated identity in a clean environment. Do not accept a client-supplied
environment, executable, project path, or arbitrary command. Clients must have no file or
shell access to that account. The command itself does not authenticate a remote caller.

Both machines use the active engineer's private `projects/<project-id>/followup/` directory.
For the default engineer this is under `$HARNESS_HOME/engineers/default/`. The server holds
the policy and decisions. Each client holds only its own transport configuration.

## Authorize a source

On the server, store a verified snapshot in `team-policy.json`. The following example is
deliberately expired. Set a short future expiry in Unix seconds after verifying membership,
source permissions, source version, and that each summary and evidence reference may be
shared. Keep sensitive material out. A trusted source adapter or operator must update this
file atomically when permissions or facts change. The service reads this snapshot on every
request. It cannot observe upstream changes until the snapshot changes or expires.

```json
{
  "project": "p",
  "expires_at": 1,
  "members": ["alice", "bob", "carol"],
  "reviewers": ["bob"],
  "sources": {
    "build": {
      "revision": "ci-17",
      "summary": "Tests passed for this revision.",
      "observed_at": 1700000000,
      "evidence": "ci-17",
      "readers": "project",
      "promotion": "verified_low_risk"
    },
    "incident": {
      "revision": "report-2",
      "summary": "Service recovered.",
      "observed_at": 1700000001,
      "evidence": "report-2",
      "readers": ["alice", "bob"],
      "promotion": "review"
    }
  }
}
```

Project membership is required even for named readers. Give access to a combined summary
only to the intersection of the readers of all underlying sources. Assign a new revision
for every new observation. Replacing a summary, its evidence or its audience changes its
decision key. Revocation prevents new reads. Already delivered copies cannot be recalled.
Recheck access as the recipient before a delayed delivery. Keep only references in queues.

## Connect a client

Create `team-client.json` with permissions 0600 in the client's private directory.

```json
{"project":"p","transport":"/opt/team/bin/followup-transport"}
```

The absolute executable path names a trusted local program. It takes no arguments and
forwards one JSON request from standard input to the fixed service. It must return one
JSON object on standard output and exit successfully, or exit with a failure. Use a
noninteractive transport. A client accepts up to 8 KiB of request data and 1 MiB of reply
data and waits up to two seconds for reads or ten seconds for submission and review after process creation.

Run each example from the project directory.

```sh
echo '{"op":"team.client","request":{"op":"team.submit","project":"p","source":"build","revision":"ci-17"}}' | harness followup request
echo '{"op":"team.client","request":{"op":"team.get","project":"p","source":"build","revision":"ci-17"}}' | harness followup request
echo '{"op":"team.client","request":{"op":"team.list","project":"p"}}' | harness followup request
```

The first submit of a verified low-risk reference publishes the server's summary. Other
eligible references require independent review. For the example above, Alice submits
`incident` at revision `report-2`. Bob lists candidates, inspects the pending item's
summary and evidence, then replaces `REVIEWED_KEY` below with its `candidate` value.

```sh
echo '{"op":"team.client","request":{"op":"team.review","project":"p","source":"incident","revision":"report-2","candidate":"REVIEWED_KEY","approve":true}}' | harness followup request
```

Use `false` to reject. A reviewer cannot approve their own submission. Retrying the same
review after a lost acknowledgement returns the recorded decision. An obsolete candidate
cannot approve changed content. A rejected submission stays rejected when replayed.

When the service is offline, the client returns an error and never displays a cached team
response. After reconnecting, repeat the same request. Every operation rechecks project,
source version and access. List the current decisions to reconcile an uncertain outcome.
There is no automatic upstream identity sync or persistent local replica of shared summaries.

## Verify locally

After building the CLI, run `python3 tests/followup-team.py` from the repository root.
Set `HARNESS_BIN` to test another build. The test uses separate temporary homes for three
clients and one local service process. It checks approval, replay, revocation, expiry and
reconnection. Remote transport and live source authorization require separate verification.
