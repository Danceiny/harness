**What was wrong, or missing** —

**What is true now** —

**Who benefits (skip for purely internal changes)** — who sees the difference, and what changes for them.

**How to verify (skip for purely internal changes)** — the command or steps a reviewer runs to see it, and the expected result.

**How you know** — the checks you ran and what they showed.

<!-- Keep the applicable tables in this order. Remove the section if neither applies.
Describe one action per scenario. Put regression checks under How you know.
Keep Reproduce, Evidence and Limits only with the metric table.
One row a metric, so the two number columns can be read against each other.
Use the same workload and unit. Without a comparable baseline, report only the observation.
Keep numbers here even if logs are in chat or temporary files. Link this PR from the handoff and release notes.
Check the section with `harness report lint --pr body.md`. -->

## Before / After

| Scenario | Before | After |
| --- | --- | --- |
| <user action> | <previous behavior> | <current behavior> |

| Metric | Unit | Before | After |
| --- | --- | ---: | ---: |
| <what was measured> | <unit of both values> | <value, or unavailable with a reason> | <measured value> |

- Reproduce: <command or procedure, workload, environment and repetitions>
- Evidence: <revisions and results or durable source>
- Limits: <scope, variability and what was not tested>

- [ ] `make verify` passes
- [ ] Every new behaviour has a test; no test was weakened to pass
- [ ] Documentation and `CHANGELOG.md` updated where behaviour changed
- [ ] Integration levels and "verified" statements are still true
