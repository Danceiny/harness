# PR template snippet — SELL-05

The snippet added to `.github/PULL_REQUEST_TEMPLATE.md` for user-visible changes. Purely internal
changes (refactors, tests, internal docs) may skip both lines; say "internal only" if unsure.

```markdown
**Who benefits (skip for purely internal changes)** — who sees the difference, and what changes for them.

**How to verify (skip for purely internal changes)** — the command or steps a reviewer runs to see it, and the expected result.
```

## Where it sits in the template

The two lines go directly after `**What is true now** —` and before `**How you know** —`:

```markdown
**What was wrong, or missing** —

**What is true now** —

**Who benefits (skip for purely internal changes)** — who sees the difference, and what changes for them.

**How to verify (skip for purely internal changes)** — the command or steps a reviewer runs to see it, and the expected result.

**How you know** — the checks you ran and what they showed.
```

## Rules

- **User-visible change** (copy, behaviour, a command, an install step): fill both lines. "Who benefits"
  names the reader or user, not the team; "How to verify" gives a command or concrete steps and the
  expected output.
- **Purely internal change** (refactor, test-only, internal docs): write `skip — internal only` on
  both lines, or leave them out.
- A performance claim in a PR description follows the same rule as the SELL-05 copy: bind it to a
  version or commit and an evidence id, or mark it as a hypothesis.
