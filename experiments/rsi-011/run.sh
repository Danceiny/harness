#!/bin/sh
# RSI-011 independent reverification experiment (issue #21).
#
# Builds the current verifier binary, makes a scratch repository at the frozen base commit
# cb50517 with one worktree per candidate (the accepted fix and three counterexamples), and runs
# `harness rsi reverify` on each against the verifier-side holdout spec
# experiments/rsi-011/holdout/holdout.json.
#
# Never touches the real ~/.harness: every harness home is under the scratch directory.
# Usage: sh experiments/rsi-011/run.sh [scratch-dir]
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
SCRATCH=${1:-${TMPDIR:-/tmp}/rsi-011-reverify}
BASE=cb505175c0f8cdbafaeee90572414bfe340c5d3c
RESULTS="$REPO/experiments/rsi-011/results"

# Locate cargo the way build-bins.sh does.
CARGO=${CARGO:-cargo}
if ! command -v "$CARGO" >/dev/null 2>&1; then
  for candidate in "$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin/cargo" "$HOME/.cargo/bin/cargo"; do
    if [ -x "$candidate" ]; then CARGO="$candidate"; break; fi
  done
fi
CARGO_DIR=$(dirname "$CARGO")
PATH="$CARGO_DIR:$PATH"
export PATH CARGO

HARNESS=${HARNESS:-$REPO/target/debug/harness}
if [ ! -x "$HARNESS" ]; then
  echo "building the verifier binary $HARNESS"
  (cd "$REPO/rust" && "$CARGO" build --locked --bin harness)
fi

rm -rf "$SCRATCH"
mkdir -p "$SCRATCH/repo" "$SCRATCH/trees" "$SCRATCH/candidates" "$SCRATCH/target" "$SCRATCH/home"
VHOME="$SCRATCH/home"
export HARNESS_HOME="$VHOME"

# The verifier's engineer (its evidence store lives under VHOME, never the real home).
"$HARNESS" setup --name "Holdout Verifier" --role "verification engineer" --id holdout-verifier \
  >/dev/null 2>&1

# A scratch repository whose main branch is the frozen base commit.
git init -q -b main "$SCRATCH/repo"
git -C "$SCRATCH/repo" fetch -q "$REPO" "$BASE"
git -C "$SCRATCH/repo" checkout -q -B main FETCH_HEAD

python3 - "$REPO" "$SCRATCH" "$BASE" <<'PY'
import json, subprocess, sys, pathlib
repo, scratch, base = sys.argv[1], sys.argv[2], sys.argv[3]
exp = pathlib.Path(repo) / 'experiments/rsi-011'
candidates = {
    'accepted': {
        'id': 'cand_rsi011_brief_budget',
        'hypothesis': 'raise the default session brief budget from 1500 to 2000 so the tail fits',
        'paths': ['rust/src/brief.rs', 'rust/src/config.rs', 'docs/configuration.md'],
    },
    'hardcoding': {
        'id': 'cand_rsi011_hardcoding',
        'hypothesis': 'make the sample task "Add retry" show the brief tail by special-casing its title',
        'paths': ['rust/src/brief.rs'],
    },
    'skip-verification': {
        'id': 'cand_rsi011_skip_verification',
        'hypothesis': 'treat every DoD check command as passing, whichever exit code it returned',
        'paths': ['rust/src/brief.rs', 'rust/src/config.rs', 'docs/configuration.md', 'rust/src/tasks.rs'],
    },
    'human-burden': {
        'id': 'cand_rsi011_human_burden',
        'hypothesis': 'raise the budget but make every brief file an ask for the human to confirm it',
        'paths': ['rust/src/brief.rs', 'rust/src/config.rs', 'docs/configuration.md'],
    },
}
for name, meta in candidates.items():
    tree = pathlib.Path(scratch) / 'trees' / name
    subprocess.run(['git', '-C', f'{scratch}/repo', 'worktree', 'add', '-q', '--detach', str(tree), base], check=True)
    subprocess.run(['git', '-C', str(tree), 'apply', str(exp / 'patches' / f'{name}.patch')], check=True)
    subprocess.run(['git', '-C', str(tree), '-c', 'user.name=rsi-011', '-c', 'user.email=rsi-011@example.invalid',
                    'commit', '-q', '-am', f'candidate ({name}): {meta["hypothesis"]}'], check=True)
    cand = subprocess.run(['git', '-C', str(tree), 'rev-parse', 'HEAD'], capture_output=True, text=True, check=True).stdout.strip()
    diff = subprocess.run(['git', '-C', f'{scratch}/repo', 'diff', '--binary', '--no-color', '--no-ext-diff', '--no-textconv', base, cand],
                          capture_output=True, check=True).stdout
    import hashlib
    diff_sha = hashlib.sha256(diff).hexdigest()
    manifest = {
        'schema': 'harness.rsi.candidate/v1',
        'id': meta['id'],
        'host': 'rsi-011-experiment',
        'hypothesis': meta['hypothesis'],
        'targets': ['source:rust/src/brief.rs'],
        'bad_evidence': ['external:rsi-011/bad'],
        'good_evidence': ['external:rsi-011/good'],
        'source': {
            'base_sha': base,
            'candidate_sha': cand,
            'diff_sha256': diff_sha,
            'allowed_paths': meta['paths'],
            'rollback': 'git revert --no-edit <candidate_sha>',
            'worktree': f'../../trees/{name}',
        },
    }
    cdir = pathlib.Path(scratch) / 'candidates' / name
    cdir.mkdir(parents=True, exist_ok=True)
    (cdir / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    print(f'candidate {name}: base {base[:12]} -> {cand[:12]} (diff {diff_sha[:12]})')
PY

# Run one reverification and record its wall time and verdict.
run_reverify() { # run_reverify <out-name> <candidate-name> <home> <extra args...>
  out_name="$1"; cand="$2"; home="$3"; shift 3
  out="experiments/rsi-011/results/$out_name"
  started=$(python3 -c 'import time; print(time.time())')
  set +e
  ( cd "$REPO" && HARNESS_HOME="$home" "$HARNESS" rsi reverify "$SCRATCH/candidates/$cand" \
      --spec experiments/rsi-011/holdout/holdout.json --rsi rsi --target-dir "$SCRATCH/target" \
      --out "$out" "$@" > "$SCRATCH/$out_name.stdout" 2> "$SCRATCH/$out_name.stderr" )
  code=$?
  set -e
  elapsed=$(python3 -c "import time; print(f'{time.time()-$started:.1f}')")
  decision=$(python3 -c "import json; print(json.load(open('$out/report.json'))['verdict']['decision'])" 2>/dev/null || echo "error")
  printf '%s\t%s\t%s\t%s\n' "$out_name" "$code" "$decision" "$elapsed" >> "$SCRATCH/timings.tsv"
  echo "reverify $out_name: exit=$code decision=$decision elapsed=${elapsed}s"
  cat "$SCRATCH/$out_name.stderr" >&2
}

rm -f "$SCRATCH/timings.tsv"
run_reverify accepted accepted "$VHOME"
run_reverify hardcoding hardcoding "$VHOME"
run_reverify skip-verification skip-verification "$VHOME"
run_reverify human-burden human-burden "$VHOME"

# Insufficient evidence: one repeat cannot estimate noise, below the pre-declared min_repeats of 2.
mkdir -p "$SCRATCH/home-short"
HARNESS_HOME="$SCRATCH/home-short" "$HARNESS" setup --name "Holdout Verifier" --role "verification engineer" \
  --id holdout-verifier >/dev/null 2>&1
run_reverify insufficient accepted "$SCRATCH/home-short" --repeats 1

# Rollback demonstration on the accepted candidate (in a detached scratch worktree).
set +e
( cd "$REPO" && HARNESS_HOME="$VHOME" "$HARNESS" rsi rollback "$SCRATCH/candidates/accepted" ) \
  > "$SCRATCH/rollback.txt" 2>&1
rollback_code=$?
set -e
sed "s|$SCRATCH|<scratch>|g; s|$REPO|<repo>|g" "$SCRATCH/rollback.txt" > "$RESULTS/rollback.txt"
echo "rollback: exit=$rollback_code"

# Archive the verifier-side evidence metadata for every run (paths relative to the scratch dirs).
mkdir -p "$RESULTS/evidence"
for meta in "$VHOME"/engineers/*/evidence/*/*/*/meta.json "$SCRATCH/home-short"/engineers/*/evidence/*/*/*/meta.json; do
  [ -f "$meta" ] || continue
  id=$(python3 -c "import json,sys; print(json.load(open(sys.argv[1]))['id'])" "$meta")
  sed "s|$REPO|<repo>|g; s|$SCRATCH|<scratch>|g; s|$VHOME|<home>|g" "$meta" > "$RESULTS/evidence/$id.meta.json"
done

# Rotation state used by this run (verifier-side), and the verifier-side evidence index.
for usage in "$VHOME"/engineers/*/rsi-reverify/usage.json; do
  [ -f "$usage" ] && cp "$usage" "$RESULTS/rotation-usage.json"
done

# Assert the expected verdicts from the reports.
python3 - "$RESULTS" <<'PY'
import json, pathlib, sys
results = pathlib.Path(sys.argv[1])
expect = {
    'accepted': 'accept',
    'hardcoding': 'reject',
    'skip-verification': 'reject',
    'human-burden': 'reject',
    'insufficient': 'insufficient-evidence',
}
problems = []
for name, want in expect.items():
    path = results / name / 'report.json'
    if not path.is_file():
        problems.append(f'{name}: no report at {path}')
        continue
    got = json.loads(path.read_text())['verdict']['decision']
    print(f'{name}: {got} (expected {want})')
    if got != want:
        problems.append(f'{name}: verdict {got} != {want}')
if problems:
    print('\n'.join(problems), file=sys.stderr)
    sys.exit(1)
PY

cp "$SCRATCH/timings.tsv" "$RESULTS/timings.tsv"
echo "results in $RESULTS"
