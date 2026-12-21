# Task brief — what to settle before work starts

**Outcome** — one sentence: what is true for the user or the business when this is done.

**Why now (Context)** — the problem, the evidence, and what it costs to wait. Urgent? Important? (That is the priority; nothing else is.)

**Deadline** — a time, not "soon". It decides how to work: `harness clock`.

**Done means** — each line checkable, by a command where possible.

- [ ] …  `check: <command>`
- [ ] …  `check: <command>`
- [ ] …  (attested: what will be observed, and where)

**Out of scope (Non-goals)** — what this task will not touch, so nobody assumes it does.

**Autonomy & cannot be undone** — reversible choices inside scope run without asking (Context, not Control). Anything that spends money, reaches outside people, deletes real data, exposes data, publishes, or is the owner's call needs approval before it happens — escalate early with facts, options, and `--recommend`.

**Unknowns** — what could change the plan, and the cheapest way to find out.

```
harness task new "<outcome>" --due <when> --goal "<why now>" \
  --check "<done means> :: <command>" --dod "<done means, attested>"
```
