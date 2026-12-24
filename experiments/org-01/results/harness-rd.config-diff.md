# Proposed config against the current one: harness-rd

`experiments/org-01/drafts/harness-rd/site.project.toml` is a whole proposed project config. Applying it as written replaces `.harness/project.toml`: what is listed under **Drop** is lost unless the reviewer carries it over. Comments are not compared. Written by `diff_drafts.py --against`; `rust/tests/org_packs.rs` fails when this no longer matches the two files.

Add 4 · change 0 · drop 6.

## Add

| Path | Proposed |
|---|---|
| `dod.item[allowed-paths]` | `{"id": "allowed-paths", "run": "sh -c 'test -z \"$(git diff --name-only origin/main...HEAD \| grep -vE \"^(rust/\|docs/\|experiments/\|examples/\|CHANGELOG\\.md)\")\"'", "text": "Changed paths are only under rust/, docs/, experiments/, examples/, or CHANGELOG.md"}` |
| `domains` | `{"ids": ["review-gate", "release-safety", "data-boundaries", "kernel-boundary", "rd-delivery", "rd-experiments"]}` |
| `packs` | `{"remote": "https://github.com/Danceiny/harness-org.git", "rev": "draft"}` |
| `stacks` | `{"ids": ["rust-1-85", "make-verify"]}` |

## Change

None.

## Drop

| Path | Current |
|---|---|
| `dod.item[installer]` | `{"id": "installer", "run": "sh tests/installer.sh --fast", "text": "The installer passes its tests (without building from source)", "when": ["install.sh", "bin/harness", "tests/installer.sh"]}` |
| `dod.item[plugin-manifest]` | `{"id": "plugin-manifest", "run": "make plugin-check", "text": "The Claude Code plugin manifest validates", "when": [".claude-plugin/**", "hooks/**", "skills/**"]}` |
| `gates.part[code]` | `{"id": "code", "reads": ["**", "!docs/**", "!*.md"], "run": "make verify"}` |
| `gates.part[docs]` | `{"id": "docs", "reads": ["**"], "run": "make docs-check"}` |
| `gates.timeout_minutes` | `30` |
| `project` | `{"id": "harness", "name": "harness"}` |
