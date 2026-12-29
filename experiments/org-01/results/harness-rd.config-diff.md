# Proposed config against the current one: harness-rd

`experiments/org-01/drafts/harness-rd/site.project.toml` is a whole proposed project config. Applying it as written replaces `.harness/project.toml`: what is listed under **Drop** is lost unless the reviewer carries it over. Comments are not compared. Written by `diff_drafts.py --against`; `rust/tests/org_packs.rs` fails when this no longer matches the two files.

Add 4 · change 0 · drop 11.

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
| `dod.item[base-modules]` | `{"bad": "tests/layers/bad.rs", "good": "tests/layers/good.rs", "id": "base-modules", "path": "rust/src/util.rs", "run": "sh examples/architecture/forbid.sh 'crate::(cli\|commands\|hooks\|tasks)\\b' {path}", "text": "The modules everything uses do not use what stands on them", "when": ["rust/src/util.rs"]}` |
| `dod.item[installer]` | `{"id": "installer", "run": "sh tests/installer.sh --fast", "text": "The installer passes its tests (without building from source)", "when": ["install.sh", "bin/harness", "tests/installer.sh"]}` |
| `dod.item[plugin-manifest]` | `{"id": "plugin-manifest", "run": "make plugin-check", "text": "The Claude Code plugin manifest validates", "when": [".claude-plugin/**", "hooks/**", "skills/**"]}` |
| `gates.part[code]` | `{"id": "code", "reads": ["**", "!docs/**", "!*.md", "!rust/tests/*.rs", "!rust/tests/support/**", "!rust/tests/golden/cases/*.json", "!rust/tests/golden/expected/*.json", "!rust/tests/golden/README.md", "!.github/workflows/release.yml", "!examples/plan-adapter/**", "!experiments/plan-quality/**"], "run": "make verify"}` |
| `gates.part[corpus]` | `{"id": "corpus", "reads": ["rust/tests/golden/cases/*.json", "rust/tests/golden/expected/*.json", "rust/src/**", "rust/data/**", "rust/Cargo.*", "scripts/rust-test.sh"], "run": "sh scripts/rust-test.sh --corpus"}` |
| `gates.part[docs]` | `{"id": "docs", "reads": ["**"], "run": "make docs-check"}` |
| `gates.part[integration]` | `{"id": "integration", "reads": ["**", "!docs/**", "!*.md", "!rust/tests/golden/cases/*.json", "!rust/tests/golden/expected/*.json", "!rust/tests/golden/README.md", "!.github/workflows/release.yml", "!examples/plan-adapter/**", "!experiments/plan-quality/**"], "run": "sh scripts/rust-test.sh --integration"}` |
| `gates.part[planning-tools]` | `{"id": "planning-tools", "reads": ["examples/plan-adapter/**", "experiments/plan-quality/**", "scripts/planning-tools-test.sh"], "run": "sh scripts/planning-tools-test.sh"}` |
| `gates.timeout_minutes` | `30` |
| `owners` | `{"area": [{"owner": "core", "path": ["rust/src/**", "rust/data/**"]}, {"owner": "desktop", "path": ["apps/desktop/**"]}]}` |
| `project` | `{"id": "harness", "name": "harness"}` |
