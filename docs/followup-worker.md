# Asynchronous follow-ups

[简体中文](followup-worker.zh-CN.md)

Host-triggered refreshes are saved individually. The worker waits up to ten seconds for the inbox lock. Pending files survive a failed import. Hosts with the session start hook retry on the next session. Install the scheduler below for recovery between sessions.

A request identifies one observation in one conversation. Use an opaque
question ID rather than the text of the question. Revisions are increasing
source sequence numbers within a (host, session, question) tuple. Repeating
a revision with another source is an error. Retrying the identical request
returns the existing delivery ID.

## Try a local conversation

Run these commands from the checkout after building. The optional example
uses Node.js and only its standard library. It runs in a disposable home,
does not install a timer and does not contact a chat service.

```sh
repo=$PWD
binary="$repo/target/debug/harness"
(
  scratch=$(mktemp -d)
  unset HARNESS_PROJECT HARNESS_SESSION
  export HARNESS_HOME="$scratch/home" HARNESS_ENGINEER=""
  mkdir "$scratch/project" && cd "$scratch/project" || exit 1
  "$binary" init --id demo --name Demo || exit 1
  d="$HARNESS_HOME/engineers/default/projects/demo/followup"
  mkdir -p "$d"
  cp "$repo/examples/followup-local.cjs" "$d/adapter"
  chmod 700 "$d/adapter"
  echo '[{"host":"local","session":"A","question":"q","revision":1,"source":"check","allow":true,"major":false,"text":"Two blockers remain."}]' > "$d/observations.json"
  echo '{"op":"worker.enqueue","host":"local","session":"A","question":"q","revision":1,"source":"check"}' | "$binary" followup request
  "$binary" followup tick
  "$d/adapter" --read B
  "$d/adapter" --read A
  echo '{"op":"worker.inbox","host":"local","session":"A","question":"q"}' | "$binary" followup request
)
```

Enqueue starts a separate process when an adapter exists. If that process
still owns the claim, run the read commands again after it finishes.
Only A should receive the message. A receipt check runs after 30 seconds
on the next tick. The example records a receipt for writing to the local
terminal, which cannot establish delivery to a third-party chat.
Use immutable observation versions. Changing the allow flag to false
before reading prevents the example from displaying that observation.

## Adapter protocol

Install a trusted executable named `adapter` in the selected engineer's
private `projects/<project-id>/followup` directory. The worker runs that
executable directly, in that directory, with a 15-second timeout. No request
can choose a program. The executable receives JSON in `HARNESS_FOLLOWUP`
and writes a single JSON object on stdout. The input contains action, id,
host, session, question, source, revision, major and changes. The ID is the
idempotency key. Treat all IDs as untrusted data. Never use them as shell
commands. Bind each source and destination to an authenticated identity.

| Action | Expected reply |
| --- | --- |
| verify | Store the authorized observation under the ID, then return `{"status":"verified","major":false}`. Use true for an independent critical event. |
| deliver | Recheck permission, submit to the original session using the ID, and return `accepted` or `shown` in the status field. Only return `offline` when no submission was made. |
| receipt | Look up the same ID without sending. Return `shown` for confirmed display, `accepted` for a pending submission or `absent` for confirmed non-submission. |

Return `{"status":"denied"}` after revocation. An unavailable permission
provider must never cause a send. An uncertain delivery stays unconfirmed
until the adapter reconciles the receipt. Acknowledgement by a queue
alone cannot establish that the user saw the reply.

The private outbox keeps references and delivery states. Pending ordinary
observations coalesce by source revision, with changes counting the
observations represented. Critical observations have independent delivery
IDs. A claim expires after 60 seconds. Network calls run outside the lock.
The adapter must deduplicate by ID even across restarts.

The host must also coalesce ordinary updates that were accepted but have
not yet been displayed. At display time recheck access and show only the
newest revision per host, session and question, summing the represented
counts. Return `merged` for a superseded delivery and `shown` only for an
actual display. A late, older revision cannot supersede a displayed one.
Never merge critical events. The demo assumes one terminal reader per
session. Run `node --test examples/followup-local.test.cjs` to exercise it.

## Recovery

Pass `{"op":"worker.schedule"}` to `harness followup request` from the project.
The reply contains a label, a launchd plist and a systemd user service and
timer. The operating system must load the plist or enable the corresponding
timer for automatic recovery after login. Generation makes no system
changes. Keep the binary and project paths stable and ensure the adapter
can resolve its dependencies in the scheduler environment. Without a
scheduler, `harness followup tick` processes up to 64 due actions per call.
Missing adapters leave the work pending. Verify live scheduler and
chat delivery separately for each host.
