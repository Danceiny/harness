#!/bin/sh
# Local end-to-end exercise after cargo build. No network, real home or agent runner.
set -eu
bin=${HARNESS_BIN:-"$(cd "$(dirname "$0")/.." && pwd)/target/debug/harness"}
scratch=$(mktemp -d "${TMPDIR:-/tmp}/harness-rules.XXXXXX") # a bare `mktemp -d` ignores TMPDIR on a Mac
trap 'rm -rf "$scratch"' EXIT
export HOME="$scratch/a" HARNESS_HOME="$scratch/a/.harness" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
unset HARNESS_PROJECT HARNESS_ENGINEER HARNESS_SESSION CODEX_HOME CLAUDE_CONFIG_DIR
export GIT_AUTHOR_NAME=test GIT_COMMITTER_NAME=test GIT_AUTHOR_EMAIL=test@example.invalid GIT_COMMITTER_EMAIL=test@example.invalid
mkdir -p "$HOME" "$scratch/repo"
export CODEX_HOME="$HOME/.codex" CLAUDE_CONFIG_DIR="$HOME/.claude"
cd "$scratch/repo"
git init -qb main
"$bin" setup --id author
mkdir -p "$CODEX_HOME" "$CLAUDE_CONFIG_DIR" "$HOME/.zcode"
for entry in .codex/AGENTS.md .claude/CLAUDE.md .zcode/AGENTS.md; do
  printf 'Keep this instruction.\n\n<!-- harness:begin -->\nOld guidance\n<!-- harness:end -->\n' >"$HOME/$entry"
done
"$bin" integrate codex claude zcode
"$bin" integrate codex claude zcode
for entry in .codex/AGENTS.md .claude/CLAUDE.md .zcode/AGENTS.md; do
  grep -q 'Keep this instruction' "$HOME/$entry"
  test "$(grep -c 'Project rules first' "$HOME/$entry")" = 1
  grep -q 'regression test for checkable rules' "$HOME/$entry"
  grep -q 'show a violation fails' "$HOME/${entry%/*}/skills/harness/SKILL.md"
  grep -q -- '--scope project' "$HOME/${entry%/*}/skills/harness/SKILL.md"
done
"$bin" init --verify "sh tests/sample.sh"
mkdir -p tests docs
printf 'sku\n' >fields
cp fields example
echo 'cmp fields example' >tests/sample.sh
git add -A
git commit -qm baseline
"$bin" task new "Keep examples current" --due 1h --dod "Sample matches"
refuse() {
  if "$bin" "$@" >"$scratch/out" 2>&1; then echo "Unexpected success: $*"; exit 1; fi
  grep -Ei 'project|scope|triage|reference|shared' "$scratch/out"
}
"$bin" inbox add --summary "Team rule: always update export examples when adding fields. Reply to me briefly. private-fixture-marker"
refuse memory add --type feedback --from M-1 "Update samples"
refuse memory add --type feedback "Update samples"
refuse memory add --type project "Team rule: always update export examples."
refuse inbox triage M-1 --kind feedback --scope personal
refuse inbox triage M-1 --kind change
refuse inbox triage M-1 --kind other
"$bin" inbox triage M-1 --kind feedback --scope project
refuse memory add --type feedback --from M-1 "Update samples"
refuse memory add --type reference --from M-1
export HARNESS_SESSION=after-interruption
"$bin" dod check --no-run >"$scratch/check" || :
grep 'FAIL.*rule-M-1' "$scratch/check"
printf '[Export](export.md)\n' >docs/ENTRY.md
ln -s docs/ENTRY.md AGENTS.md
ln -s docs/ENTRY.md CLAUDE.md
echo "Update samples when fields change" >docs/export.md
git add -A
git commit -qm "Document export rule"
"$bin" inbox triage M-1 --kind feedback --scope project \
  --rule 'AGENTS.md>docs/export.md#Update samples' --rule 'tests/sample.sh#cmp fields example'
"$bin" dod check --no-run >"$scratch/check" || :
grep 'PASS.*rule-M-1' "$scratch/check"

refuse memory add --type feedback --from M-1 "Update samples"
"$bin" memory add --type reference --from M-1
"$bin" inbox add --summary "Reply to me briefly"
"$bin" inbox triage M-2 --kind feedback --scope personal
"$bin" memory add --type feedback --from M-2 "Brief replies"
"$bin" inbox add --summary "For this task only, run the example"
"$bin" inbox triage M-3 --kind change --scope task
refuse memory add --from M-3
"$bin" inbox add --summary "团队规定：每次关闭缺陷前验证部署版本。"
refuse inbox triage M-4 --kind change
refuse inbox triage M-4 --kind feedback --scope personal
"$bin" task new "Verify deployed build" --from M-4 --no-focus --due 1h --dod "Revision verified"
"$bin" inbox show M-4 | grep -F "Scope: project"
"$bin" inbox list --all | grep -F 'awaiting Git evidence'
"$bin" inbox add --summary "Does the project rule apply here?"
"$bin" inbox triage M-5 --kind question --note "Asked about current behavior without a new requirement"
refuse memory add --type feedback --from M-5
memory="$HARNESS_HOME/engineers/default/memory"
grep -r -F 'Project guidance: docs/export.md, tests/sample.sh' "$memory"
grep -r -F 'Brief replies' "$memory"
if grep -r -E 'private-fixture-marker|Update samples|run the example' "$memory"; then exit 1; fi
export HOME="$scratch/b" HARNESS_HOME="$scratch/b/.harness"
mkdir -p "$HOME"
git clone -q --no-local . "$scratch/clone"
cd "$scratch/clone"
if git grep -q -E 'private-fixture-marker|Brief replies|run the example'; then exit 1; fi
for entry in CLAUDE.md AGENTS.md; do
  grep -F export.md "$entry"
done
grep -F 'Update samples' docs/export.md
echo price >> fields
if sh tests/sample.sh; then echo 'Stale example passed' >&2; exit 1; fi
cp fields example
sh tests/sample.sh
echo 'PASS: memory alone blocked, rule found from both entries, stale example detected and repaired'
