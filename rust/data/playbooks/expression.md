---
name: expression
title: Conclusion-First Writing for Every Audience
load_when: writing any report, status update, PR description, root-cause report, handoff summary or message to a human
---
# Conclusion-First Writing for Every Audience

Lead with the conclusion, then two to five key points, then the evidence, in the reader's language (the pyramid principle). If you cannot state the conclusion in one line of about 140 characters, you have not finished thinking.

## Method
1. **Pick the audience and start from its template**: `harness report --for <audience>`, one of programmer, architect, quality, lead, product-logic, product-design, visual, business. Several audiences means several reports from one record (`--for lead,quality`) or clearly labelled sections. Produces: skeleton.
2. **Write the conclusion line** (≤ ~140 characters): the outcome, its status (done, blocked, at risk, TODO) and the one number that matters. Put bad news or risk in the conclusion line — never hedge with "probably", "mostly done" or "基本完成". Produces: line 1.
3. **Write 2–5 key points**, one sentence each, non-overlapping, ordered by what this reader needs most. Produces: key points.
4. **Attach evidence under the points**: evidence ids, commands with exit codes, links, numbers with units, time window and source. Produces: evidence section.
5. **Write at the audience's altitude.** Produces: audience-specific body.
   - programmer (micro): exact files and functions, commands, exit codes, how to reproduce.
   - architect (macro): boundaries, data ownership, contracts, trade-offs, the rejected alternative.
   - quality: what changed, stability, forward and backward compatibility, what was tested at which level, and what was not.
   - lead: the conclusion, risk, ETA, and the support or decision requested, in five lines or fewer.
   - product-logic: the core business rules, written as condition → result.
   - product-design: the solution and its user flow, step by step.
   - visual: the UI/UX effect: before and after screenshots; empty, loading and error states.
   - business: business impact, result-oriented: who, how much, how long.
6. **Use plain words**: spell out or drop internal names; give numbers a unit and a window ("312 failed orders per day, 2026-12-01 to 2026-12-07 UTC"); write absolute dates with a timezone, never "yesterday"; for readers who are not programmers, keep PR numbers, SHAs and gate names in the evidence section. Produces: readable text.
7. **Declare the unverified and separate fact from judgment**: keep a short "Not verified" list, each item with the check that would settle it. Label assumptions as assumptions; when corrected, check facts first instead of defending your prior message. Produces: unknowns list.
8. **Distill**: delete every sentence the reader would not act on; bold at most three phrases; cap a status update at 10 lines and a PR description at 40; move the investigation narrative to the handoff. Produces: final text.
9. **Lint**: run `harness report lint <file> --for <audience>` (several files are compared too) and fix every finding. Produces: a clean report.

## Checks
- Describe behavior in a Scenario / Before / After table, one action per row. Put regression checks under How you know. If reporting measurements too, put the metric table second in the same section. Only measurements need Reproduce, Evidence and Limits.
- Can readers find material measurements in the PR body, in the `## Before / After` table? Use `harness report --pr` and `harness report lint --pr body.md`. Link that PR from the handoff and release notes. Keep the numbers and conditions there even when the logs are temporary. Without a comparable baseline, report the observation alone.
- Is the first line the conclusion, ≤ ~140 characters, with a status?
- Could the reader act after reading only the first three lines?
- Does every number carry a unit, a time window and a source?
- Is what was not verified stated explicitly?
- Is the body written at this audience's altitude (micro for the programmer, macro for the architect, impact for the business)?
- Did `harness report lint` pass?

## Anti-patterns
- A chronological narrative ("first I looked at ...") → conclusion first; the narrative goes to the handoff.
- PR numbers, SHAs, gate names and codenames in a note to a lead or PM → the plain outcome; IDs stay in the evidence section.
- Bold everywhere → at most three highlights.
- "Improved performance" → "p99 on /search fell from 1.8 s to 0.4 s over 7 days".
- The ask buried at the end → the decision requested, with your default, in the first three lines.
- A to-do list under a "done" headline → state TODO or blocked plainly.
- Bad news hidden in an appendix → state it once in the body; details may go to the appendix.
- Hedging ("probably works", "mostly done", "基本完成") → state verified facts and list what is unverified.
- Defending a wrong answer instead of checking evidence → admit the gap cleanly and re-run the check.
- One text for every audience → one report per audience, or labelled sections.

## Names before IDs

In replies, progress updates and table cells, lead with what the reader recognizes.
Keep IDs needed for lookup or verification right beside the name, for example
房型报价接口（`/quote`，**`7004218`**） or Fix duplicate bookings (PR #42).
Omit irrelevant internal IDs. Check the mapping against the source. If unavailable,
say 接口名称未核实（`7004218`）. Preserve literal code, logs and requested raw data.

Hide the identifiers and read the text again. Can the reader tell what changed,
what was tested, and what needs approval? Use the task title, check label or command,
and the requested action. For example, write 修复重复下单（T-shop-20261223-retry）,
下单回归测试（E-20261223-f0b123） and 发布订单修复（R-20261223-a1b2c3）.
Keep literal approval replies and commands copyable on their own line.

The checker flags common unexplained references in replies and table cells, including
task, evidence and approval IDs, UUIDs, hashes, tickets, HTTP errors, enum values and
numeric ID fields. It cannot know every private format or verify names. Apply the
same rule to unfamiliar identifiers and to progress messages before sending.

Keep evidence IDs on each point for `harness followup request`.
