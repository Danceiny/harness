---
name: call-chain
title: End-to-End Call-Chain Analysis
load_when: changing or debugging code on a request path, adding a remote call or dependency, setting timeouts or retries, reviewing for scale, explaining slowness or partial failures
---
# End-to-End Call-Chain Analysis

Trace one real request from its entry point through every hop to storage and back, recording at each hop the timeout, retry, idempotency and failure semantics. Classify every dependency as strong or weak — from the code — then make the code agree. Name what you could not follow.

## Method
1. **Pick one real request**: a concrete entry (UI action, API route, job, queue consumer, webhook), real parameters, ideally a trace id. Produces: entry point and sample request.
2. **Trace every hop** from the entry handler through middleware, services, caches, queries, remote calls, queues and callbacks, back to the response. Read the code, then confirm with logs or a trace: code shows what can happen, traces what did. Produces: ordered hop list.
3. **Record each hop.** Produces: hop table, one row per hop.
   - Caller → callee, and protocol (in-process, HTTP, gRPC, SQL, queue).
   - Timeout value and where it is set; "none" is a finding.
   - Retries: count, backoff, on which errors.
   - Idempotency: the key, or why a repeat is harmless.
   - Failure semantics, sequential or parallel, and whether the trace id propagates.
4. **Classify each dependency**, from the code, not from taste. **Weak**: something on the way from the entry to the call catches its failure and the request still answers — a handler that does not raise again, a fallback, a default. **Strong**: nothing does, so its failure becomes the request's. Read the call *and every caller above it*: a guard one frame up makes the hop weak whatever the callee intended. The other half is intent — enrichment, analytics, notifications and caches *should* be weak (fast timeout, degrade, never block the core path); charging the card *should* be strong, with a distinct error. Produces: S/W column, each cell answerable from a named line.
5. **Check the code against the class.** The two halves disagreeing is the finding: meant-to-be-weak whose failure nothing catches takes the request down; meant-to-be-strong whose failure is swallowed answers with a quiet lie. On Python, `harness chain --against <file.py>:<function>` names every row the code contradicts, every hop the table lacks and every place it could not follow. Weak wants a timeout well under the caller's budget, a fallback, the error logged and counted, a breaker if high-volume; strong wants an explicit timeout, retries only if idempotent, the error propagated. Queue consumers: delivery is at-least-once, so handlers must be idempotent. Produces: mismatch list, each item fixed or filed.
6. **Do the timeout arithmetic.** Sum the sequential hops, each retried one as timeout × (retries + 1). The sum must fit the entry's deadline and the client's timeout, or the client gives up while the server works on and its retry duplicates the work. Produces: a budget line such as `3 × 2 s + 1 s = 7 s > 5 s client timeout`.
7. **Check retry layering.** Retries at several layers multiply (three layers × three tries = 27 calls to the deepest hop). Retry at one layer only, and only what is idempotent or carries an idempotency key. Produces: retry map.
8. **Bound quantities at 10× and 100×.** For every loop and fan-out, write calls per request as a function of N (items, pages, tenants, partners). Flag N+1 queries in loops, unbounded fan-out, unpaginated reads, full scans (read the query plan) and unbounded in-memory collections. Scale the cost: 50 rows × 1 query × 5 ms = 250 ms today, 25 s at 100×. Produces: table `quantity | today | 10× | 100× | limit`.
9. **Prove the risky hop**: add a test that injects a timeout or error there and asserts the classified behaviour (see `harness playbook testing`); run it with `harness prove -- <test command>`. Produces: evidence id.
10. **Record** the hop table under `## Call chain` in the handoff: `Entry: <the request>, limit 3 s`, then `| hop | from → to | group | strength | timeout | retries | on failure | basis |`, one row per call that leaves the process; `basis` is the run that shows the hop, or the file it was read in. Every hop hangs off the entry: a row whose caller nothing reaches is a break — write the hop reaching it, or give it its own `Entry:`. Where the trace stops (another team's service, an unreadable language, an injected client), one line each: `Not followed: <what> — unknown: <who knows>`; one with nobody named is a finding. `harness chain` draws the table, does steps 6 and 7, and shows where it stops; `harness chain --from <file.py>:<function>` drafts it from Python, strength included. Produces: a table with nothing wrong, every hole named.

## Checks
- Did I trace a real request rather than only read the happy-path code?
- Does every remote hop have a timeout, and does the sequential sum fit the caller's budget?
- Can I name the line that makes each strong/weak label true, does the handling match it, does every hop hang off the entry, and does every hole name somebody?
- Does the request still succeed, degraded, when each weak dependency times out, and does exactly one layer retry?

## Anti-patterns
- Reading the handler and assuming the rest → follow every hop to storage, confirm with a trace, and name the holes.
- Default client timeouts (often infinite) → an explicit per-hop timeout below the caller's.
- An email or analytics call inline before the response → make it asynchronous; the core path does not wait.
- A weak dependency's error surfacing as a 500, or a strong one's swallowed into a default → see step 5.
- Retrying a non-idempotent write (a payment, a booking) → add an idempotency key or do not retry.
- "Fast on my machine" with 10 rows → measure with production-scale N; compute calls per request at 10× and 100×.
