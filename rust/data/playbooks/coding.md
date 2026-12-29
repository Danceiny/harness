---
name: coding
title: Faithful, Expressive, Elegant Code
load_when: writing or editing code, reviewing a diff, or optimizing performance
---
# Faithful, Expressive, Elegant Code

Hold code to the translator's standard (xin-da-ya): faithful to the requirement and nothing more, expressive enough that a reader gets the intent on the first pass, elegant through the least mechanism that works. Make bounded, non-blocking, timed-out work the default, and measure before you optimize.

## Method
1. **Faithful.** Restate the requirement as acceptance bullets and map every planned change to one bullet; a change that maps to none is out. Produces: change-to-requirement map.
2. **Copy the house style.** Find two existing examples of the same kind of code in this repo (handler, repository, job, test) and follow their naming, error handling, logging and layout. Produces: the two reference paths.
3. **Expressive.** Name things in the domain's language (`refund_amount`, not `amt2`); one job per function (aim for ≤ 40 lines); early returns instead of nesting (≤ 3 levels); no boolean parameters that switch behavior; comments say why, not what. Produces: the implementation.
4. **Elegant.** Before adding a helper, layer, interface, config option or dependency, try deleting or reusing. One implementation needs no interface; build no extension points for imagined futures; add no dependency unless requested. Produces: the smallest diff that meets the bullets.
5. **Performance defaults**, applied while writing, not after. Produces: code that holds at 100× today's input.
   - Bounded work: no query or remote call inside a per-row loop; batch by IDs within the callee's limit; paginate; cap result sizes.
   - Nothing blocking on hot paths: no synchronous call to a non-essential service, no lock held across I/O, no sleeps.
   - Every network call has an explicit timeout and propagates cancellation.
   - Allocate and copy deliberately: a builder for strings assembled in loops, pre-sized collections when the size is known, large structures passed by reference.
6. **Measure before optimizing.** Profile or benchmark first, through `harness prove --label bench -- <command>` so both runs are kept, then report before and after numbers (p50/p99 latency, allocations, queries per request) with the input size and the two evidence ids. A task that promises a gain owes that pair (`measured`): once on the tree it began with, once at the end. For material results, put the numbers in the PR body under `## Before / After` (`harness report --pr`), in the table it prints: one metric a row, so the two number columns are read against each other at a glance. Include the unit, revisions, workload, machine, repetitions, command, spread and limits. Without a comparable baseline, give the observation and the reason, never a gain. Link the PR from the handoff and release notes.
7. **Make errors explicit**: wrap with context; keep not-found, invalid-input and dependency-failure distinguishable; log once at the boundary; never swallow. Produces: error paths a test can assert.
8. **Keep the diff small and reversible**: one concern per commit, no drive-by reformatting or renames; every changed line traces to the request or to a defect found on the way. Produces: focused commits.
9. **Fix what you find on the way**: a defect, dead code, a stale test or a misleading comment in code you touched is fixed in the same delivery (its own commit), or filed if it needs an owner's decision (`harness task new "<title>" --no-focus`). Do not widen into unrelated refactors. Produces: fix commits or filed tasks.
10. **Self-review**: read the whole diff as a reviewer; for each hunk ask "does the requirement need this?"; delete what fails. A change to data structure, a contract, money or access is also read by another session (`reviewed`); each finding or pull request comment becomes an item (`harness dod add`). Produces: final diff.

## Checks
- Does every changed line trace to the requirement or to a defect found on the way?
- Would a new teammate get each function's intent on the first read?
- Do names come from the domain glossary?
- Is the diff free of per-row queries in loops, unbounded reads and network calls without timeouts?
- Did I avoid abstractions with one implementation and options nobody asked for?
- Does every performance claim have measured before and after numbers?
- Did I follow an existing pattern instead of inventing a new one?

## Anti-patterns
- A "while I'm here" refactor of untouched code → a separate task.
- A clever one-liner → straight-line code a reviewer can follow.
- Names like `data`, `info`, `handle`, `process`, `manager` → domain names.
- An interface or factory for one implementation → concrete code; extract at the second use.
- Optimizing by intuition → profile first and state the numbers.
- Catch-and-ignore → handle the error or propagate it with context.
- Judging a command through `| tail` → the status is the tail's and the rest went unread; read the
  status, then narrow.
- A new dependency for ten lines of code → write the ten lines.
- Pasting the same block a third time → extract it.
- A defect you found left in a "not in scope" note → fix it in this delivery or file it.
