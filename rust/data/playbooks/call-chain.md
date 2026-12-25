---
name: call-chain
title: End-to-End Call-Chain Analysis
load_when: changing or debugging code on a request path, adding a remote call or dependency, setting timeouts or retries, reviewing for scale, or explaining slowness or partial failures
---
# End-to-End Call-Chain Analysis

Trace one real request from its entry point through every hop to storage and back, and record at each hop the timeout, retry, idempotency and failure semantics. Classify every dependency as strong or weak, then make the code agree.

## Method
1. **Pick one real request**: a concrete entry (UI action, API route, job, queue consumer, webhook) with real parameters, preferably with a trace or log id. Produces: entry point and sample request.
2. **Trace every hop** from the entry handler through middleware, services, caches, queries, remote calls, queues and callbacks, back to the response. Read the code, then confirm with the real request's logs or trace: code shows what can happen, traces show what did. Produces: ordered hop list.
3. **Record each hop.** Produces: hop table, one row per hop.
   - Caller → callee, and protocol (in-process, HTTP, gRPC, SQL, queue).
   - Timeout value and where it is set; "none" is a finding.
   - Retries: count, backoff, on which errors.
   - Idempotency: the key, or why a repeat is harmless.
   - Failure semantics: fail, fall back, default, or swallow.
   - Sequential or parallel, and whether the trace id propagates.
4. **Classify each dependency.** Strong: the request cannot be correct without it (charge the card, write the order); its failure must fail the request with a distinct error, never a silent default. Weak: enrichment, recommendations, analytics, notifications, caches; it must time out fast, degrade (omit or fall back), never block or fail the core path, and run asynchronously where possible. Produces: S/W column in the hop table.
5. **Check the code against the class.** Weak: explicit timeout well under the caller's budget, a fallback, the error logged and counted, a circuit breaker or rate limit if high-volume. Strong: explicit timeout, retries only if idempotent, error propagated. Queue consumers: delivery is at-least-once, so handlers must be idempotent. Produces: mismatch list, each item fixed or filed.
6. **Do the timeout arithmetic.** Sum the sequential hops, counting each retried hop as timeout × (retries + 1). The sum must fit the entry's deadline and the client's timeout, or the client gives up while the server keeps working and the client's retry duplicates the work. Produces: a budget line such as `3 × 2 s + 1 s = 7 s > 5 s client timeout`.
7. **Check retry layering.** Retries at several layers multiply (three layers × three tries = 27 calls to the deepest hop). Retry at one layer only, and only idempotent operations or calls that carry an idempotency key. Produces: retry map.
8. **Bound quantities at 10× and 100×.** For every loop and fan-out, write calls per request as a function of N (items, pages, tenants, partners). Flag per-row queries in loops (N+1), unbounded fan-out, unpaginated reads, full scans (read the query plan) and unbounded in-memory collections. Scale the cost: 50 rows × 1 query × 5 ms = 250 ms today, 25 s at 100×. Produces: table `quantity | today | 10× | 100× | limit`.
9. **Prove the risky hop**: for each fix, add a test that injects a timeout or error at that hop and asserts the classified behavior (see `harness playbook testing`); run it with `harness prove -- <test command>`. Produces: evidence id.
10. **Record** the hop table under `## Call chain` in the handoff: `Entry: <the request>, limit 3 s`, then `| hop | from → to | group | strength | timeout | retries | on failure | basis |`, one row per call that leaves the process. `basis` is the run that shows the hop, or the file it was read in. `harness chain` draws the table and does steps 6 and 7 on it; `harness chain --from <file.py>:<function>` drafts it from Python. Produces: a table with nothing wrong.

## Checks
- Did I trace a real request rather than only read the happy-path code?
- Does every remote hop have an explicit timeout, and does the sequential sum fit the caller's budget?
- Is every dependency labelled strong or weak, with error handling that matches the label?
- Does the core request still succeed, degraded, when each weak dependency times out?
- Does exactly one layer retry, and only idempotent operations?
- Did I compute calls per request at 10× and 100× of today's N?
- Is there a test that injects failure at the riskiest hop?

## Anti-patterns
- Reading the handler and assuming the rest → follow every hop to storage and confirm with a trace.
- Default client timeouts (often infinite, or 30–60 s) → an explicit per-hop timeout below the caller's.
- An email, analytics or recommendation call inline before the response → make it asynchronous or bounded; the core path does not wait.
- A weak dependency's error surfacing as a 500 → degrade, then log and count it.
- A strong dependency's error swallowed into a default value → fail with a distinct error the caller can act on.
- Retrying a non-idempotent write such as a payment or booking → add an idempotency key or do not retry.
- One query per row inside a loop → batch by IDs, chunked to the callee's limit.
- "Fast on my machine" with 10 rows → measure with production-scale N.
