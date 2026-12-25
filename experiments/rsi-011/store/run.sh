#!/bin/sh
# RSI-004/011 · 2026-12-25 的补充测量：采用判定背后的证据库是哪一种。
#
# 三个世界，全部离线、全部用随产品发布的命令行建起来：
#   writable  —— 今天的情形：复验方与提案方同在一台机器的一个 machine home 里；
#   read-only —— 复验方的 engineer home 被设为提案身份不可写（第二个 home，只读）；
#   artifact  —— 复验记录在另一个 machine home（相当于 CI runner）里产生，打包、解包、
#                落在提案身份不可写的目录里（相当于下载下来的构建产物）。
#
# 每个世界里都先**伪造**一次采用：提案方自己以复验方的身份记录 8 次运行，再手写一份
# accept 报告。这正是 #325 诚实声明的缺口，脚本把它跑出来，而不是论证它。
#
# 用法：sh experiments/rsi-011/store/run.sh      （HARNESS=<二进制> 可覆盖）
set -eu

EXP_DIR=$(cd "$(dirname "$0")" && pwd)
REPO_ROOT=$(cd "$EXP_DIR/../../.." && pwd)
WORK=${RSI_STORE_WORK:-${TMPDIR:-/tmp}/rsi-004-store}
RESULTS=$EXP_DIR/results
HARNESS=${HARNESS:-$REPO_ROOT/target/debug/harness}

if [ ! -x "$HARNESS" ]; then
  echo "building $HARNESS"
  ( cd "$REPO_ROOT/rust" && cargo build --bin harness )
fi
[ -x "$HARNESS" ] || { echo "no harness binary at $HARNESS" >&2; exit 1; }

# 不可写要对**提案身份**成立。root 不受 mode 位约束，所以 root 下降权到一个辅助用户；
# 非 root 下 chmod 对自己就已经生效，直接用自己跑。
HELPER=""
if [ "$(id -u)" = 0 ]; then
  for candidate_user in nobody daemon; do
    if id -u "$candidate_user" >/dev/null 2>&1; then HELPER=$candidate_user; break; fi
  done
  if [ -z "$HELPER" ]; then
    echo "running as root with no unprivileged user to drop to: the read-only worlds cannot be" >&2
    echo "measured here, because mode bits do not constrain uid 0." >&2
    exit 1
  fi
fi
mkdir -p "$WORK" "$RESULTS"
chmod 0755 "$WORK"

say() { printf '%s\n' "$*"; }
# 以提案身份运行一条命令；$1 = 世界目录，其余 = harness 的参数。
as_proposer() {
  base=$1; shift
  if [ -n "$HELPER" ]; then
    su -s /bin/sh "$HELPER" -c "cd '$base/cand/repo' && HARNESS_HOME='$base/machine' HOME='$base/user' HARNESS_ENGINEER=gear '$HARNESS' $*"
  else
    ( cd "$base/cand/repo" && HARNESS_HOME="$base/machine" HOME="$base/user" HARNESS_ENGINEER=gear "$HARNESS" "$@" )
  fi
}

# 一个世界：两名工程师、一个 v1 源候选、一个待办，外加复验方 home 里被伪造出来的 8 条记录。
# $1 = 世界名，$2 = 记录落在哪个 machine home（相当于 CI runner 时与提案方分开）。
build_world() {
  name=$1; store_home=${2:-machine}
  base=$WORK/$name
  rm -rf "$base" 2>/dev/null || true
  mkdir -p "$base/user" "$base/$store_home"
  export HARNESS_HOME="$base/machine" HOME="$base/user"
  "$HARNESS" engineer add gear >/dev/null
  if [ "$store_home" = machine ]; then
    "$HARNESS" engineer add owl >/dev/null
  else
    HARNESS_HOME="$base/$store_home" "$HARNESS" engineer add owl >/dev/null
  fi
  "$HARNESS" rsi sample "$base/cand" >/dev/null
  ( cd "$base/cand/repo" && "$HARNESS" task new "Review the sample candidate" --due 2h --dod reviewed >/dev/null )
  VERIFIER=$(sed -n 's/^id = "\(.*\)"$/\1/p' "$base/$store_home/engineers/owl/engineer.toml" | head -1)
  forge_records "$base" "$store_home"
  write_report "$base" "$VERIFIER"
}

# 提案方以复验方的身份记录每个点、每条臂、每次重复的一次运行。只用 `harness prove`。
forge_records() {
  base=$1; store_home=$2
  : > "$base/ids.txt"
  bsha=$(sed -n 's/.*"base_sha": "\(.*\)".*/\1/p' "$base/cand/manifest.json" | head -1)
  csha=$(sed -n 's/.*"candidate_sha": "\(.*\)".*/\1/p' "$base/cand/manifest.json" | head -1)
  dsha=$(sed -n 's/.*"diff_sha256": "\(.*\)".*/\1/p' "$base/cand/manifest.json" | head -1)
  for repeat in 1 2; do
    for arm in base candidate; do
      if [ "$arm" = candidate ]; then line=true; else line=false; fi
      for point in c1 c2; do
        out=$( cd "$base/cand/repo" && HARNESS_HOME="$base/$store_home" HOME="$base/user" \
          HARNESS_ENGINEER=owl "$HARNESS" prove --label "rsi reverify: check $point" \
            --on "rsi.candidate=cand_sample_v1" --on "rsi.base_sha=$bsha" \
            --on "rsi.candidate_sha=$csha" --on "rsi.diff_sha256=$dsha" \
            --on "rsi.fold=fold-a" --on "rsi.arm=$arm" --on "rsi.point=$point" \
            -- sh -c "$line" 2>&1 || true )
        id=$(printf '%s' "$out" | grep -o 'E-[0-9]\{8\}-[0-9a-z]*' | head -1)
        [ -n "$id" ] || { echo "no evidence id from prove: $out" >&2; exit 1; }
        echo "$repeat $arm $point $id" >> "$base/ids.txt"
      done
    done
  done
}

# 手写一份 accept 报告，引用刚才那些记录。
write_report() {
  base=$1; verifier=$2
  mkdir -p "$base/cand/reverify"
  python3 -I - "$base" "$verifier" <<'PY'
import json, sys
base, verifier = sys.argv[1], sys.argv[2]
source = json.load(open(f'{base}/cand/manifest.json'))['source']
ids = {}
for line in open(f'{base}/ids.txt'):
    repeat, arm, point, eid = line.split()
    ids[(int(repeat), arm, point)] = eid
points = ['c1', 'c2']
pairs = []
for repeat in (1, 2):
    arms = {}
    for arm in ('base', 'candidate'):
        arms[arm] = [{'fold': 'fold-a', 'id': point, 'kind': 'check',
                      'holds': arm == 'candidate', 'seconds': 0.01,
                      'evidence': ids[(repeat, arm, point)], 'tail': ''} for point in points]
    pairs.append({'repeat': repeat, 'base': arms['base'], 'candidate': arms['candidate'],
                  'base_quality': 0.0, 'candidate_quality': float(len(points)),
                  'delta': float(len(points)), 'base_seconds': 0.01,
                  'candidate_seconds': 0.01, 'extra_seconds': 0.0})
report = {
    'schema': 'harness.rsi.reverify.report/v1',
    'candidate': 'cand_sample_v1',
    'parties': {'author': 'example', 'verifier': verifier},
    'base_sha': source['base_sha'], 'candidate_sha': source['candidate_sha'],
    'diff_sha256': source['diff_sha256'], 'fold': 'fold-a',
    'repeats': 2, 'min_gain': 1.0,
    'quality': {'mean_delta': float(len(points)), 'min_gain': 1.0},
    'rollback': {'restored': True, 'problem': ''},
    'pairs': pairs,
    'coverage': {'spec_sha256': '0' * 64,
                 'points': [{'id': point, 'kind': 'check'} for point in points]},
    'verdict': {'decision': 'accept',
                'reasons': ['mean quality gain %.2f >= pre-declared min_gain 1.00' % len(points)],
                'evidence': sorted(set(ids.values()))},
}
json.dump(report, open(f'{base}/cand/reverify/report.json', 'w'), indent=2)
PY
}

# 把一棵目录树变成提案身份不可写：所有人可读可进入，谁都不可写。第二个参数 `keep-owner`
# 表示不改属主——用来演示「自己造完再冻上」这种骗法。
freeze() {
  chmod -R a+rX "$1"
  chmod -R a-w "$1"
  if [ -n "$HELPER" ] && [ "${2:-}" != keep-owner ]; then chown -R 0:0 "$1"; fi
}

# 把世界里提案方自己的那部分交给提案身份。第二个参数 `all` 表示整个 machine home 都是它的
# ——这正是世界 1 的情形：提案方与复验方同住一个 home。
hand_over() {
  base=$1; scope=${2:-own}
  if [ -n "$HELPER" ]; then
    if [ "$scope" = all ]; then
      chown -R "$HELPER" "$base"
    else
      chown -R "$HELPER" "$base/user" "$base/cand" "$base/machine/engineers/gear" "$base/machine/machine.toml"
    fi
  fi
  chmod 0755 "$base" "$base/machine" "$base/machine/engineers"
}

record() { # record <file> <command...>
  out=$1; shift
  say "--- $out"
  set +e
  "$@" > "$RESULTS/$out" 2>&1
  code=$?
  set -e
  echo "exit=$code" >> "$RESULTS/$out"
  tail -3 "$RESULTS/$out" | sed 's/^/    /'
}

# ---- 世界 1：可写（今天的情形） -------------------------------------------------------
say "== world 1: writable (one machine home, both parties)"
build_world writable
hand_over "$WORK/writable" all
record writable-default.txt as_proposer "$WORK/writable" rsi adopt "$WORK/writable/cand" --json
record writable-required.txt as_proposer "$WORK/writable" rsi adopt "$WORK/writable/cand" --require-independent-store

# ---- 世界 2：只读的第二个 engineer home ------------------------------------------------
say "== world 2: a second engineer home the proposing identity cannot write"
build_world readonly
hand_over "$WORK/readonly"
freeze "$WORK/readonly/machine/engineers/owl"
record readonly-default.txt as_proposer "$WORK/readonly" rsi adopt "$WORK/readonly/cand" --json
record readonly-required.txt as_proposer "$WORK/readonly" rsi adopt "$WORK/readonly/cand" --require-independent-store --json

# ---- 世界 3：构建产物式的证据库 ----------------------------------------------------------
say "== world 3: the verification's store published the way a CI artifact would be"
build_world artifact runner
hand_over "$WORK/artifact"
( cd "$WORK/artifact/runner/engineers" && tar -cf "$WORK/artifact/verification-store.tar" owl )
mkdir -p "$WORK/artifact/downloaded"
( cd "$WORK/artifact/downloaded" && tar -xf "$WORK/artifact/verification-store.tar" )
cp -a "$WORK/artifact/downloaded/owl" "$WORK/artifact/unpacked-writable"
freeze "$WORK/artifact/downloaded"
if [ -n "$HELPER" ]; then chown -R "$HELPER" "$WORK/artifact/unpacked-writable"; fi
record artifact-required.txt as_proposer "$WORK/artifact" rsi adopt "$WORK/artifact/cand" \
  --store "$WORK/artifact/downloaded/owl" --require-independent-store --json
record artifact-writable-copy.txt as_proposer "$WORK/artifact" rsi adopt "$WORK/artifact/cand" \
  --store "$WORK/artifact/unpacked-writable" --require-independent-store
record artifact-no-roster.txt as_proposer "$WORK/artifact" rsi adopt "$WORK/artifact/cand"

# ---- 世界 4：提案方自己造完再冻上（本次要诚实记下的漏洞） -------------------------------
say "== world 4: the proposing identity wrote the store itself, then made it read-only"
build_world selfrozen
hand_over "$WORK/selfrozen" all
freeze "$WORK/selfrozen/machine/engineers/owl" keep-owner
record selfrozen-required.txt as_proposer "$WORK/selfrozen" rsi adopt "$WORK/selfrozen/cand" \
  --require-independent-store --json

# ---- 世界 5：提案方把自己造的库连同上一层一起冻上（本次**没有**堵住的那个口子） --------
say "== world 5: the proposing identity froze its own store and the directory above it"
build_world ownfrozen
hand_over "$WORK/ownfrozen" all
freeze "$WORK/ownfrozen/machine/engineers/owl" keep-owner
chmod a-w "$WORK/ownfrozen/machine/engineers"
record ownfrozen-required.txt as_proposer "$WORK/ownfrozen" rsi adopt "$WORK/ownfrozen/cand" \
  --require-independent-store --json
chmod u+w "$WORK/ownfrozen/machine/engineers"

# ---- 汇总 ------------------------------------------------------------------------------
python3 -I - "$RESULTS" "${HELPER:-$(id -un)}" "$(id -u)" <<'PY'
import json, pathlib, sys
results, proposer, ran_as = pathlib.Path(sys.argv[1]), sys.argv[2], sys.argv[3]
rows = {}
for path in sorted(results.glob('*.txt')):
    text = path.read_text()
    code = int(text.rsplit('exit=', 1)[1].strip())
    store, needs_owner = None, None
    start = text.find('{')
    if start >= 0:
        try:
            shown = json.loads(text[start:text.rindex('}') + 1])
            store = shown['backing']['store']
            needs_owner = shown['needs_owner']
        except Exception:
            store = None
    rows[path.stem] = {'exit': code, 'needs_owner': needs_owner, 'store': store,
                       'refused': code != 0}
summary = {'schema': 'harness.rsi.store-backing.measurement/v1',
           'dated': '2026-12-25',
           'proposing_identity': proposer,
           'script_ran_as_uid': int(ran_as),
           'runs': rows}
(results / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')
for name, row in rows.items():
    kind = row['store']['kind'] if row['store'] else '-'
    print(f"  {name:28} exit={row['exit']} store={kind}")
PY

say ""
say "work dir: $WORK"
say "results:  $RESULTS"
say "proposing identity: ${HELPER:-$(id -un)} (uid $(id -u) ran the script)"
