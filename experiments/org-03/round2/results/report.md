# ORG-03 round 2 — one Org Pack candidate, two publish paths (2026-12-25)

Offline, synthetic (one fictional organization), real harness binary (harness 0.2.8); not market validation.

| variant | repository | false blocks | missed reviews | unrelated change (item) |
|---|---|---|---|---|
| v0_round1_as_is | field-notes (`releases/`) | 0/6 | 0/8 | skip, closed=True |
| v0_round1_as_is | almanac (`notes/`) | 5/6 | 0/8 | skip, closed=True |
| v1_shared_when | field-notes (`releases/`) | 0/6 | 0/8 | skip, closed=True |
| v1_shared_when | almanac (`notes/`) | 0/6 | 0/8 | skip, closed=True |
| v1_no_when | field-notes (`releases/`) | 1/6 | 0/8 | fail, closed=False |
| v1_no_when | almanac (`notes/`) | 1/6 | 0/8 | fail, closed=False |

Negative branch (Almanac loop, `harness correct` red/green replay):

| candidate check | bad exit | good exit | verified | outcome |
|---|---|---|---|---|
| `true` | 0 | 0 | False | refused; `correct --promote` exit 1; contract unchanged=True; still a lesson=True |
| `sh scripts/vacuous-check.sh` | 0 | 0 | False | refused; `correct --promote` exit 1; contract unchanged=True; still a lesson=True |
| `false` | 1 | 1 | False | refused; `correct --promote` exit 1; contract unchanged=True; still a lesson=True |
| `sh scripts/review-check-r1.sh` | 1 | 1 | False | refused; `correct --promote` exit 1; contract unchanged=True; still a lesson=True |
| `sh scripts/review-check.sh --subjects releases --subjects notes` | 1 | 0 | True | promoted (release-second-review) |

Tokens: 0 (no model call). Human minutes: estimated 1.0 (one scripted owner correction), not measured.
