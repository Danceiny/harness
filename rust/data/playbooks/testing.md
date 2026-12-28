---
name: testing
title: The Testing Ladder
load_when: planning, writing or reviewing tests, choosing how to verify a change, or before claiming that a change works
---
# The Testing Ladder

Pick the lowest test level that can fail for the right reason, then add the smallest real end-to-end path when the change is user-facing or high-risk. A test is evidence only if you saw it fail without the change and it passed under `harness prove` (or the project gate, `harness verify`) on the final tree.

## Method
1. **Write the claim** to prove in one sentence ("a cancellation inside the free window refunds the full amount"). Produces: claim.
2. **Choose the level** that can fail for the right reason. Produces: chosen levels with a one-line reason each.
   - Unit: proves logic, branches and edge values; cannot prove wiring, SQL, serialization, config or contracts.
   - Integration: proves code against a real dependency (database, cache, queue): queries, transactions, migrations; cannot prove the HTTP contract or auth middleware.
   - Backend API: proves routing, auth, validation, serialization and persistence as a client sees them; cannot prove the UI sends that request or renders the answer.
   - Front-end/back-end end-to-end: proves a user can finish the flow on running code; slow and flake-prone, so keep it to critical paths.
   - A project can ask for the level: `level = "integration"` on a `[[dod.item]]` and in `[risk.high]`. When the `risk` item names a missing level, write that test; `harness bootstrap --environments` shows what the repository has. Do not relabel a unit test.
3. **Add one real end-to-end path** when the change is user-facing or touches money, auth or permissions, schema or migrations, or shared code with many callers: one happy path through the real stack, no mocks of your own services. Produces: end-to-end case.
4. **Add failure-path tests** for what the change could plausibly break; at minimum the main failure path. Produces: failure case list.
   - Error injection: dependency timeout, 5xx, malformed response.
   - Concurrency and duplicates: the same request twice, two writers, a retry after a timeout.
   - Limits: 0, 1, max, max + 1, empty, a page larger than the cap.
   - Bad input and permissions: missing fields, wrong types, unicode, another tenant's ID.
5. **Run a negative probe**: revert the fix or break the behavior (for new behavior, run the test before implementing), run it with `harness prove --label red-before -- <command>`, and confirm it fails for the expected reason; then restore and run the same command again. A task that fixes a defect owes this pair (`reproduced`). Produces: red-before evidence id.
6. **Keep tests deterministic**: fixed clock, seeded randomness, unique temp dirs and ports, no shared remote state, no dependence on test order; fake only the external boundary, never the unit under test. Run tests that touch concurrency or time 10 times; one failure is a bug. Produces: stable tests.
   - When one does fail, read the shape before the cause: a rate (3 in 100) is a race, but every time, or only under your own launcher, is your harness — a detached launcher whose ancestry ends at init, or parallel copies of a part that writes one fixed path in the checkout, costs more to clear than a real race costs to find. Keep the whole log, not a tail.
7. **Run on the final tree**: after the last edit, run the suite with `harness prove --label <name> -- <command>` and the project gate with `harness verify`, and bind them to the DoD, preferably as a check that `harness done` re-runs (`harness dod add "<item>" --check "<command>"`), otherwise `harness dod attest <id> --evidence "<evidence id>"`. Produces: evidence ids at the final SHA. If the gate is slow, propose `[[gates.part]]` in `.harness/project.toml`: `harness verify` then runs only the parts whose files changed. The human accepts it.
8. **On red, fix the cause**: correct the code, or correct a wrong expectation and write down why it was wrong. Never loosen an assertion, add a retry, skip a test, raise a threshold or mute an alert to get green. Produces: a green run, or an honest red reported as TODO.

## Checks
- Did each new test fail for the expected reason without my change?
- Is each test at the lowest level that can catch this defect?
- For money, auth, schema, shared-code or user-facing changes, is there one real end-to-end path?
- Is at least the main failure path tested?
- Did the final results come from `harness verify` or `harness prove` on the final commit?
- Is every existing assertion, skip list, timeout and alert threshold unchanged, or changed with a stated, correct reason?
- If someone legitimately changed a value this test names, would it go red for the wrong reason?
- If a test's name states a condition ("even with X"), does it read X back, or is that decoration?

## Anti-patterns
- Asserting that a mock returns what you told it to → mock only the boundary and assert observable behavior.
- Restating a value the test does not own (a default copied from the file it guards, a literal from a config) → assert the relation ("the generated plan equals the template") or read the value from its source. A negative probe passes happily.
- Happy path only → add the main failure path.
- End-to-end tests for every branch → push branches down to unit tests; keep one end-to-end per critical flow.
- A unit test offered as proof of a query or serialization change → an integration or API test.
- "Green" from an earlier run or another SHA → re-run with `harness verify` or `harness prove` on the final tree. Two branches that pass alone have not tested the tree that merges them, above all where both edit a file git merged with no conflict.
- Weakening an assertion, adding a retry or a skip to pass → fix the cause or report red.
- Muting a noisy alert → fix its cause or retune it with a stated reason; a removed alert is a blind spot.
- Tests sharing a fixed temp path, port or database → isolate per test.
