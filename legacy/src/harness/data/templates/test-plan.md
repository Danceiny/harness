# Test plan — the cheapest level that can fail for the right reason

**What must not break** — the behaviours, in the user's words.

| Level | Proves | Here |
|---|---|---|
| Unit | one rule, one branch, no I/O | |
| Integration | this module with its real neighbours (database, queue, cache) | |
| API | the contract a caller sees: status, shape, errors, idempotency | |
| End to end | a user finishes the job across front end and back end | |

**Cases that matter** — boundaries, the unhappy path, concurrency, the old client, the retry.

**Test data** — where it comes from, how it is rebuilt, what cleans it up.

**Not tested, and why** — said out loud.

**Run it** — the commands, in the order of cost:

```
harness prove -- <narrowest check>
harness verify
```
