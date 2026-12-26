---
name: verifiable-environment
title: Finding and Building a Verifiable Environment
load_when: deciding where a claim can be checked, before setting up a test environment, service, fixture or staging run, when the real check seems out of reach, or when a result might come from the wrong environment
---
# Finding and Building a Verifiable Environment

Start from the claim, not from the environment you happen to have: find the cheapest place where the claim, if false, visibly fails, prove the check reached what you changed, and when that place belongs to someone else, ask for it on the first turn instead of piling checks where you can reach.

## Method
1. **Write the claim and its counterexample** in one line each ("a cancellation in the free window refunds in full" / "refunds nothing, part, or twice"). Produces: claim and counterexample.
2. **Find the rung where the counterexample first shows** (`harness playbook testing`): logic → unit; SQL, transactions, serialization → integration against the real dependency; routing, auth, the HTTP contract → API; a user finishing the flow → end to end. Produces: the rung, with a one-line reason.
3. **Ask who holds that rung's reality.** If you do, go on. If someone else does (a supplier account, a shared route, a real order, production-only data), file it now: `harness ask add "<what you need>" --who <owner> --why "<the claim it proves>"`, and make it a DoD item that stays open until it is checked. Produces: the rung is yours, or an ask sent in the first minutes.
4. **Find before you build**: `harness bootstrap --environments` lists the test levels, CI pipelines, compose services and fixtures the repository already describes. Read the CI pipeline first: it is the one environment that runs on every change, so it is the setup that does not rot. Then `harness tools` for registered operations. Produces: the existing environment to reuse, or the gap.
5. **Build only the missing rung, at the lowest cost that can still fail**:
   - Fake only the boundary you do not own; never your own services or the unit under test.
   - Real dependencies in containers at pinned versions; per test its own port, temp dir and database name.
   - Fixed clock, seeded randomness, no dependence on test order.
   - Across services, one shared fixture per contract: the upstream's output sample is the downstream's input sample.
   - Check the data premise: a query showing the test data contains a case that reaches the path.
   Produces: a command someone else can paste from the repository root.
6. **Prove the check reached its target**: before the assertion, read the commit the target is running (a version endpoint, an image digest, `git rev-parse` in the deployed tree) and compare it with yours; where it can write, send a unique marker and read it back through the path under test. Put both on the run: `harness prove --on-read commit='<command that prints it>' --on env=<name> -- <command>`; a value a command reads beats one you state. When an item depends on the target, make it `harness dod add "<claim>" --on env=<name>`, so a run elsewhere cannot attest it. Produces: evidence that says where it ran.
7. **Prove the check can fail**: break the behaviour (or run before implementing) under `harness prove --label red-before -- <command>`, see it fail for the expected reason, restore, run again. Produces: a red and a green evidence id.
8. **When the rung cannot be had, shrink and name the seam**: verify everything up to the request leaving your side in the right shape, and leave the rest as a blocked DoD item naming the ask. Never close it with checks from a lower rung. Produces: the smallest unverified seam, stated as such.
9. **Make the environment learned, then give it back**: a setup you fixed by hand goes into the repository's tools (`harness tool learn`); a quirk goes into `harness memory add`; every container, service and worktree you started gets `harness lease add` when it starts and `harness gc` at close. Produces: a setup the next session does not rediscover, and a clean machine.

## Checks
- Can I say, for each claim, the rung where it fails and why a lower rung cannot show it?
- Did I read the repository's CI and `harness bootstrap --environments` before building anything?
- Does each cited run show which environment and which commit it reached?
- Did each new check fail once without the change?
- Is every rung I could not reach an ask with an owner, sent early, and an open DoD item, not a pile of lower-rung checks?
- Can a reviewer paste each verification command from the repository root?

## Anti-patterns
- Hundreds of synthetic cases while the one real check is impossible → name the real check, ask for it, cap the rest.
- Results from a default or shared environment taken as results from yours → compare the running commit first.
- A count of zero read as absence → show the search can see what you are counting, then believe the zero. A binary that is not installed, a shallow clone without tags, a glob that is not recursive and a pattern that excludes the shape it counts all answer zero without looking.
- Mocking your own downstream service → a shared fixture, or the real one in a container.
- A new environment hand-built beside a CI pipeline that already starts the same services → reuse the pipeline's setup.
- "Works on staging" with no record of what staging ran → the environment and commit in the evidence.
- A fixed setup left in scrollback → `harness tool learn`, so it is learned once.
- A dev stack left running after the task → lease it when it starts.
