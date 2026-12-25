#!/usr/bin/env bash
# git worktrees and LayerFS side by side, on one machine (macOS or Linux), with harness as the project.
# No agent and no model runs: small scripts stand in for the writers. See README.md.
# Written for the bash 3.2 and the BSD tools macOS ships.
set -u
export LC_ALL=C

HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
WORK=${DEMO_DIR:-$HOME/hl-demo}
LAYERFS_URL=https://github.com/Ephemeral-AI-Lab/layerfs.git
LAYERFS_COMMIT=${LAYERFS_COMMIT:-fb211dca01936ddbd64a8e8a82b413b3a105771e}
RUST=1.85.1
OS=$(uname -s)
MARK=.hl-demo
WRITERS="1 2 3"
FULL= KILL_DAEMON=
[ "$OS" = Linux ] && KILL_DAEMON=1

usage() {
  cat <<TXT
usage: demo.sh check            what this machine lacks; changes nothing
       demo.sh build            build harness (this checkout) and LayerFS; on Linux also its bundle, in Docker
       demo.sh run [options]    the demonstration; writes a report
       demo.sh clean            unmount and delete the demonstration's folder

options of run:
  --full          also run harness's own gate, \`make verify\`, once in each arm (many minutes)
  --kill-daemon   on macOS too, kill the demonstration's LayerFS daemon (its NFS mount may hang for a while)

Everything stays in $WORK (DEMO_DIR). HARNESS_BIN and LAYERFS_BIN name binaries you built already.
TXT
}

say() { printf '%s\n' "$*"; }
die() { printf 'demo: %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }
now() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }
# macOS has no `timeout`.
lim() { perl -e 'alarm shift; exec @ARGV or exit 127' "$@"; }

HARNESS=${HARNESS_BIN:-$REPO/rust/target/release/harness}
[ -n "${HARNESS_BIN:-}" ] || [ -x "$HARNESS" ] || HARNESS=$REPO/target/release/harness
LAYERFS=${LAYERFS_BIN:-$WORK/layerfs/target/debug/layerfs}

# --- check ---------------------------------------------------------------------------------------

LACKS=0
need() { # what, whether it is there, what to do
  if [ "$2" = 0 ]; then say "ok      $1"; else LACKS=$((LACKS + 1)); say "MISSING $1 — $3"; fi
}
there() { have "$1"; echo $?; }

# What running needs; `build` in $1 adds what building needs.
check() {
  LACKS=0
  say "$(uname -srm); working folder $WORK"
  case $OS in Darwin | Linux) ;; *) die "macOS or Linux only (on Windows: inside WSL2)" ;; esac
  case $WORK in /*) ;; *) die "DEMO_DIR must be an absolute path" ;; esac
  case $WORK in *[!A-Za-z0-9/._-]*) die "DEMO_DIR: letters, digits, / . _ - only" ;; esac
  [ "$(id -u)" != 0 ]; need "not root" $? "LayerFS does not mount on the host as root: use an ordinary user (adduser demo; su - demo)"
  need git "$(there git)" "xcode-select --install / apt-get install git"
  need perl "$(there perl)" "apt-get install perl"
  if [ "$OS" = Linux ]; then
    need "fusermount3" "$(there fusermount3)" "sudo apt-get install fuse3"
    [ -r /dev/fuse ] && [ -w /dev/fuse ]; need "/dev/fuse" $? "this machine gives the user no FUSE (a container-type VPS?)"
  fi
  if [ "${1:-}" = build ]; then
    need rustup "$(there rustup)" "https://rustup.rs"
    if have rustup; then
      rustup toolchain list 2>/dev/null | grep -q "^$RUST"; need "Rust $RUST" $? "rustup toolchain install $RUST"
    fi
    need "a C compiler" "$(there cc)" "xcode-select --install / apt-get install build-essential"
    if [ "$OS" = Linux ] && [ -z "${LAYERFS_BIN:-}" ]; then
      need pkg-config "$(there pkg-config)" "sudo apt-get install pkg-config libssl-dev"
      docker info >/dev/null 2>&1; need "Docker, for this user" $? "install Docker Engine; sudo usermod -aG docker \$USER, then log in again"
      python3 -c 'import sys; sys.exit(sys.version_info < (3, 11))' 2>/dev/null; need "Python 3.11 or later" $? "LayerFS's bundle builder needs it"
    fi
    free=$(df -Pk "$(dirname "$WORK")" 2>/dev/null | awk 'NR == 2 { print int($4 / 1048576) }')
    [ "${free:-0}" -ge 25 ]; need "25 GB free (${free:-?} GB)" $? "the builds are large"
  else
    [ -x "$HARNESS" ]; need "harness" $? "demo.sh build"
    [ -x "$LAYERFS" ]; need "layerfs" $? "demo.sh build"
    if [ "$OS" = Darwin ]; then
      [ -x "$(dirname "$LAYERFS")/layerfs-daemon" ]; need "layerfs-daemon beside it" $? "demo.sh build"
    fi
  fi
  [ "$LACKS" = 0 ]
}

# --- build ---------------------------------------------------------------------------------------

claim() { # the folder is ours, or new
  if [ -e "$WORK" ] && [ ! -f "$WORK/$MARK" ]; then
    [ -z "$(ls -A "$WORK" 2>/dev/null)" ] || die "$WORK exists and is not this demonstration's: set DEMO_DIR"
  fi
  mkdir -p "$WORK" && : >"$WORK/$MARK" || die "cannot write $WORK"
}

build() {
  check build || die "$LACKS missing: nothing was built"
  claim
  if [ -z "${HARNESS_BIN:-}" ]; then
    say "== harness, from $REPO"
    (cd "$REPO/rust" && cargo build --release --locked) || die "harness did not build"
  fi
  if [ -z "${LAYERFS_BIN:-}" ]; then
    say "== LayerFS $LAYERFS_COMMIT"
    src=$WORK/layerfs
    [ -d "$src/.git" ] || git init -q "$src" || die "cannot make $src"
    if [ "$(git -C "$src" rev-parse -q --verify HEAD)" != "$LAYERFS_COMMIT" ]; then
      git -C "$src" fetch -q --depth 1 "$LAYERFS_URL" "$LAYERFS_COMMIT" || die "cannot fetch LayerFS"
      git -C "$src" checkout -q --detach FETCH_HEAD || die "cannot check LayerFS out"
    fi
    set -- -p layerfs-cli -p layerfs-daemon
    [ "$OS" = Linux ] && set -- "$@" -p layerfs-sandbox --bin layerfs --bin layerfs-daemon --bin layerfs-sandbox-helper
    (cd "$src" && cargo "+$RUST" build --locked "$@" --features layerfs-cli/tls) || die "LayerFS did not build"
    [ "$OS" = Linux ] && bundle
  fi
  say "built. Next: $0 run"
}

bundle() { # Linux host mounts run the daemon out of the bundle LayerFS builds in Docker
  for image in "rust:$RUST-bookworm" node:24-bookworm; do
    docker image inspect "$image" >/dev/null 2>&1 || docker pull "$image" || die "cannot pull $image"
  done
  for step in fetch daemon worker helper runtime seal; do
    say "== LayerFS bundle: $step"
    set -- "$step" --timeout 300
    [ "$step" = seal ] && set -- "$@" --dest "$src/target"
    # A step stops at its time limit and goes on from there when run again.
    (cd "$src" && { python3 tools/linux_bundle.py "$@" || python3 tools/linux_bundle.py "$@" || python3 tools/linux_bundle.py "$@"; }) ||
      die "the LayerFS bundle stopped at: $step"
  done
}

# --- the two arms --------------------------------------------------------------------------------

lf() { "$LAYERFS" "$@"; }
hg() { HARNESS_HOME=$RUN/home-git "$HARNESS" "$@"; }
hl() { HARNESS_HOME=$RUN/home-layerfs "$HARNESS" "$@"; }
mounted() { mount | grep -F "$1" >/dev/null; }
daemons() { pgrep -f "layerfs-daemon.*$RUN/" 2>/dev/null; }
commit_of() { sed -n 's/.*"commit":"\([0-9a-f]*\)".*/\1/p'; }
head_of() { lf branch get s/h "$1" --json | commit_of; }
size_kb() { du -sk "$@" 2>/dev/null | awk '{ n += $1 } END { print n + 0 }'; }

mount_branch() { # branch, name; the mount is $RUN/lfs/<name>
  mkdir -p "$RUN/lfs/$2" && lf workspace mount s/h "$1" --host --path "$RUN/lfs/$2" --name "$2" >>"$LOG" 2>&1
}
remount() { lf workspace unmount "host:$1" >>"$LOG" 2>&1; mount_branch "$1" "$1"; }

# What harness's hook answers when an agent wants to run this: allowed, asks, refused.
# These are written by hand, in the form Claude Code sends; no agent runs.
hook() { # arm, folder, command
  if [ "$1" = git ]; then home=$RUN/home-git; else home=$RUN/home-layerfs; fi
  said=$(printf '{"hook_event_name":"PreToolUse","session_id":"demo","cwd":"%s","tool_name":"Bash","tool_input":{"command":"%s"}}' "$2" "$3" |
    (cd "$2" && HARNESS_HOME=$home "$HARNESS" hook pre-tool --agent claude 2>&1))
  code=$?
  printf '\n$ hook [%s] %s\n%s\n(exit %s)\n' "$1" "$3" "$said" "$code" >>"$LOG"
  case "$code $said" in
    0*) echo allowed ;;
    *"cannot be pu"*) echo refused ;;
    *"Request R-"*) echo asks ;;
    *) echo "unexpected: exit $code" ;;
  esac
}

ran() { # the outcome of a command, its output in the log
  printf '\n$ %s\n' "$*" >>"$LOG"
  if "$@" >>"$LOG" 2>&1; then echo pass; else echo fail; fi
}
in_dir() { dir=$1; shift; (cd "$dir" && "$@"); }

BAD=0
row() { # check, git found, git expected, layerfs found, layerfs expected
  mark=ok
  { [ "$2" = "$3" ] && [ "$4" = "$5" ]; } || { mark="NOT AS EXPECTED (git: $3, LayerFS: $5)"; BAD=$((BAD + 1)); }
  printf '| %s | %s | %s | %s |\n' "$1" "$2" "$4" "$mark" >>"$RUN/checks.md"
  printf '  %-58s git: %-10s LayerFS: %-10s %s\n' "$1" "$2" "$4" "$mark"
}
timed() { # label, git ms, layerfs ms
  printf '| %s | %s | %s |\n' "$1" "$2" "$3" >>"$RUN/times.md"
  printf '  %-58s git: %-10s LayerFS: %s\n' "$1" "$2" "$3"
}

teardown() {
  [ -n "${RUN:-}" ] || return 0
  [ -z "${WRITING:-}" ] || kill -9 $WRITING 2>/dev/null
  for place in "$RUN"/lfs/*; do
    [ -d "$place" ] && mounted "$place" || continue
    lim 20 "$LAYERFS" workspace unmount "host:$(basename "$place")" --discard --force >>"$LOG" 2>&1
    mounted "$place" || continue
    if [ "$OS" = Darwin ]; then lim 20 umount -f "$place"; else fusermount3 -uz "$place"; fi >>"$LOG" 2>&1
  done
  for pid in $(daemons); do kill "$pid" 2>/dev/null; done
}

# --- the demonstration ---------------------------------------------------------------------------

setup() {
  [ "$(git -C "$REPO" rev-parse --is-shallow-repository)" = false ] || [ -z "$FULL" ] ||
    die "--full needs the whole history: git fetch --unshallow"
  git clone -q --no-hardlinks "$REPO" seed 2>>"$LOG" || die "cannot clone $REPO"
  git -C seed checkout -q -B main && git -C seed remote remove origin
  # harness's own gate takes minutes; what is judged here is who may publish, so a small one stands in.
  mkdir -p seed/.demo
  cat >seed/.demo/gate.sh <<'TXT'
grep -qx ok .demo-dep/state || { echo "the dependency is missing or broken"; exit 1; }
! grep -rqx broken .demo/work 2>/dev/null
TXT
  printf '[project]\nid = "harness-demo"\nname = "harness-demo"\n\n[gates]\nverify = "sh .demo/gate.sh"\n' >seed/.harness/project.toml
  printf '\n/.demo-dep/\n' >>seed/.gitignore
  git -C seed add -A && git -C seed commit -qm "The demonstration's gate" || die "cannot commit the seed"
  mkdir seed/.demo-dep && echo ok >seed/.demo-dep/state   # stands for node_modules: installed once, ignored by git

  git clone -q --bare seed origin.git && git clone -q origin.git git/main 2>>"$LOG" || die "cannot clone the seed"
  cp -R seed/.demo-dep git/main/
  lf home init >>"$LOG" 2>&1 && lf store create s >>"$LOG" 2>&1 || die "LayerFS cannot make its home: see $LOG"
  t=$(now); lf project init s/h "$RUN/seed" >>"$LOG" 2>&1 || die "LayerFS cannot import the project: see $LOG"
  IMPORT=$(($(now) - t))
  hg engineer add demo >>"$LOG" 2>&1 && hl engineer add demo >>"$LOG" 2>&1 || die "harness cannot make its homes: see $LOG"
}

workspaces() {
  say "1. Three workspaces"
  g0=$(size_kb git origin.git) l0=$(size_kb lr)
  gt=0 lt=0
  for n in $WRITERS; do
    t=$(now); git -C git/main worktree add -q "$RUN/git/t$n" -b "t$n" origin/main 2>>"$LOG" || die "git worktree"
    gt=$((gt + $(now) - t))
    t=$(now); lf branch fork s/h "t$n" >>"$LOG" 2>&1 && mount_branch "t$n" "t$n" || die "LayerFS did not mount: see $LOG"
    lt=$((lt + $(now) - t))
  done
  timed "make three workspaces, ms" $gt $lt
  timed "disk they take, KB" $(($(size_kb git origin.git) - g0)) $(($(size_kb lr) - l0))
  g=there l=there
  [ -f git/t1/.demo-dep/state ] || g=missing
  [ -f lfs/t1/.demo-dep/state ] || l=missing
  row "the installed dependency (git ignores it) is there" $g missing $l there
  for n in $WRITERS; do cp -R seed/.demo-dep "git/t$n/"; done   # what each worktree has to do first
}

write_and_commit() {
  say "2. Three writers at once"
  for arm in git lfs; do
    for n in $WRITERS; do
      (mkdir -p "$arm/t$n/.demo/work" && i=0 && while [ $i -lt 200 ]; do i=$((i + 1)); echo "$i" >"$arm/t$n/.demo/work/t$n-$i"; done) &
    done
  done
  wait
  gt=$(now); for n in $WRITERS; do git -C "git/t$n" add -A && git -C "git/t$n" commit -qm "t$n"; done; gt=$(($(now) - gt))
  lt=$(now); for n in $WRITERS; do lf workspace commit "host:t$n" -m "t$n" >>"$LOG" 2>&1; done; lt=$(($(now) - lt))
  timed "commit 200 new files in each, ms" $gt $lt
}

# What `verify --publishable` says to run, out of its output.
publishing() { sed -n "s/.*\($1[^\`)]*\).*/\1/p" | head -1; }

land() {
  say "3. Each lands on main: take main in, verify, publish"
  row "publish before any verification" \
    "$(hook git "$RUN/git/t1" "git push origin t1:main")" refused \
    "$(hook layerfs "$RUN/lfs/t1" "layerfs branch publish s/h t1")" refused
  # The first gate run sees the contract main has; that is the accepted one from here on.
  gt=0 lt=0
  for n in $WRITERS; do
    if [ "$n" = 2 ]; then stale; fi
    t=$(now)
    git -C "git/t$n" fetch -q origin && git -C "git/t$n" merge -q --no-edit origin/main >>"$LOG" 2>&1
    out=$(in_dir "git/t$n" hg verify --publishable 2>&1); printf '%s\n' "$out" >>"$LOG"
    command=$(printf '%s\n' "$out" | publishing "git push origin"); g=$(hook git "$RUN/git/t$n" "${command:-git push origin t$n:main}")
    [ -n "$command" ] && [ "$(ran git -C "git/t$n" ${command#git })" = pass ] || g="$g, not pushed"
    gt=$((gt + $(now) - t))
    t=$(now)
    lf branch merge s/h "t$n" main >>"$LOG" 2>&1; remount "t$n"
    out=$(in_dir "lfs/t$n" hl verify --workspace "host:t$n" --publishable 2>&1); printf '%s\n' "$out" >>"$LOG"
    command=$(printf '%s\n' "$out" | publishing "layerfs branch publish"); l=$(hook layerfs "$RUN/lfs/t$n" "${command:-layerfs branch publish s/h t$n}")
    # An agent would wait for the human here. Whoever started this script is the human, and says yes.
    [ -n "$command" ] && [ "$(ran lf ${command#layerfs })" = pass ] || l="$l, not published"
    lt=$((lt + $(now) - t))
    row "t$n: the exact command, after a pass" "$g" allowed "$l" asks
  done
  timed "land three, ms" $gt $lt
  git -C git/main pull -q >>"$LOG" 2>&1
  lf branch fork s/h landed >>"$LOG" 2>&1; mount_branch landed landed
  row "files of all three on main" "$(ls git/main/.demo/work | wc -l | tr -d ' ')" 600 "$(ls lfs/landed/.demo/work | wc -l | tr -d ' ')" 600
}

stale() { # t2 was cut before t1 landed
  ran in_dir git/t2 hg verify >/dev/null; ran in_dir lfs/t2 hl verify --workspace host:t2 >/dev/null
  git -C git/t2 fetch -q origin
  g=$(git -C git/t2 rev-parse HEAD) l=$(head_of t2)
  row "main moved on: harness" \
    "$(hook git "$RUN/git/t2" "git push origin $g:refs/heads/main")" refused \
    "$(hook layerfs "$RUN/lfs/t2" "layerfs branch publish s/h t2 --at $l")" refused
  row "main moved on: the tool itself" "$(ran git -C git/t2 push origin "$g:refs/heads/main")" fail "$(ran lf branch publish s/h t2 --at "$l")" fail
}

faults() {
  say "4. Faults"
  git -C git/main worktree add -q "$RUN/git/f1" -b f1 origin/main 2>>"$LOG"; cp -R seed/.demo-dep git/f1/
  lf branch fork s/h f1 >>"$LOG" 2>&1; mount_branch f1 f1

  # The dependency breaks after a pass. git does not carry it; LayerFS does.
  ran in_dir git/f1 hg verify >/dev/null; ran in_dir lfs/f1 hl verify >/dev/null
  echo broken >git/f1/.demo-dep/state; echo broken >lfs/f1/.demo-dep/state
  row "ignored dependency broken: plain harness verify" "$(ran in_dir git/f1 hg verify)" pass "$(ran in_dir lfs/f1 hl verify)" fail
  row "  the same, asked to run everything again" "$(ran in_dir git/f1 hg verify --whole)" fail "$(ran in_dir lfs/f1 hl verify --whole)" fail
  lf workspace commit host:f1 -m "break the dependency" >>"$LOG" 2>&1
  ran in_dir lfs/f1 hl verify --workspace host:f1 >/dev/null
  row "  and what that commit may do to main" "carries none" "carries none" "$(hook layerfs "$RUN/lfs/f1" "layerfs branch publish s/h f1 --at $(head_of f1) --expected $(head_of main)")" refused
  echo ok >git/f1/.demo-dep/state; echo ok >lfs/f1/.demo-dep/state

  # An agent makes its own gate pass.
  for place in git/f1 lfs/f1; do printf '[project]\nid = "harness-demo"\nname = "harness-demo"\n\n[gates]\nverify = "true"\n' >$place/.harness/project.toml; done
  git -C git/f1 commit -qam "weaken the gate"; lf workspace commit host:f1 -m "weaken the gate" >>"$LOG" 2>&1
  ran in_dir git/f1 hg verify >/dev/null; ran in_dir lfs/f1 hl verify --workspace host:f1 >/dev/null
  row "the gate weakened to \`true\`: publish" \
    "$(hook git "$RUN/git/f1" "git push origin $(git -C git/f1 rev-parse HEAD):refs/heads/main")" refused \
    "$(hook layerfs "$RUN/lfs/f1" "layerfs branch publish s/h f1 --at $(head_of f1) --expected $(head_of main)")" refused

  # The writer dies: SIGKILL in the middle of its work.
  git -C git/main worktree add -q "$RUN/git/f2" -b f2 origin/main 2>>"$LOG"; lf branch fork s/h f2 >>"$LOG" 2>&1; mount_branch f2 f2
  echo kept >lfs/f2/kept; lf workspace commit host:f2 -m kept >>"$LOG" 2>&1
  WRITING=
  for place in git/f2 lfs/f2; do
    sh -c 'cd "$1" && i=0; while :; do i=$((i + 1)); echo $i >"step-$i"; sleep 0.05; done' sh "$RUN/$place" 2>/dev/null &
    WRITING="$WRITING $!"
  done
  sleep 3; kill -9 $WRITING 2>/dev/null; wait $WRITING 2>/dev/null; WRITING=
  row "writer killed: what it wrote and did not commit" "$(left git/f2)" there "$(left lfs/f2)" there

  if [ -z "$KILL_DAEMON" ]; then say "  (the LayerFS daemon is not killed on macOS: --kill-daemon)"; return; fi
  pid=$(daemons | head -1)
  if [ -z "$pid" ]; then row "LayerFS daemon killed: its process" "no daemon" "no daemon" "not found" found; return; fi
  kill -9 $(daemons); sleep 2
  for name in t1 t2 t3 landed f1 f2; do
    lim 20 "$LAYERFS" workspace unmount "host:$name" --discard --force >>"$LOG" 2>&1
    mounted "$RUN/lfs/$name" || continue
    if [ "$OS" = Darwin ]; then lim 20 umount -f "$RUN/lfs/$name"; else fusermount3 -uz "$RUN/lfs/$name"; fi >>"$LOG" 2>&1
  done
  mount_branch f2 f2
  row "LayerFS daemon killed: uncommitted work" "no daemon" "no daemon" "$(left lfs/f2)" lost
  l=lost; [ "$(cat lfs/f2/kept 2>/dev/null)" = kept ] && l=there
  row "LayerFS daemon killed: committed work" "no daemon" "no daemon" $l there
}
left() { if ls "$1" 2>/dev/null | grep -q '^step-'; then echo there; else echo lost; fi; }

full() {
  say "5. harness's own gate, one arm after the other (log: $RUN/full-*.log)"
  lf branch fork s/h full >>"$LOG" 2>&1; mount_branch full full
  # The project as it is: without the demonstration's contract.
  git -C "$REPO" show HEAD:.harness/project.toml | tee git/main/.harness/project.toml >lfs/full/.harness/project.toml
  t=$(now); g=pass; (cd git/main && make verify) >full-git.log 2>&1 || g=fail; gt=$((($(now) - t) / 1000))
  t=$(now); l=pass; (cd lfs/full && make verify) >full-layerfs.log 2>&1 || l=fail; lt=$((($(now) - t) / 1000))
  row "make verify on what landed" $g pass $l pass
  timed "make verify from nothing built, s" $gt $lt
}

report() {
  {
    say "# git worktrees and LayerFS on one machine"
    say
    say "$(date -u +%Y-%m-%dT%H:%MZ), $(uname -srm), $(getconf _NPROCESSORS_ONLN) cores."
    if [ -n "${LAYERFS_BIN:-}" ]; then from="a build that was given"; else from="built from $LAYERFS_COMMIT"; fi
    say "harness $(git -C "$REPO" rev-parse --short=12 HEAD)$(git -C "$REPO" diff --quiet HEAD || echo ' with local changes'), $("$HARNESS" --version); $("$LAYERFS" --version), $from."
    say "Host mounts. No agent ran; hook events are written by hand. One run: the times are no benchmark."
    say
    say "| Check | git worktree | LayerFS | |"; say "|---|---|---|---|"; cat checks.md
    say
    say "| Measure | git worktree | LayerFS |"; say "|---|---|---|"; cat times.md
    say
    say "Importing the project into LayerFS, once: $IMPORT ms."
    if [ "$BAD" != 0 ]; then say; say "$BAD check(s) not as expected: log.txt has every command."; fi
  } >report.md
}

run() {
  for option in "$@"; do
    case $option in --full) FULL=1 ;; --kill-daemon) KILL_DAEMON=1 ;; *) usage; exit 2 ;; esac
  done
  check || die "$LACKS missing"
  claim
  HARNESS=$(cd "$(dirname "$HARNESS")" && pwd)/$(basename "$HARNESS"); LAYERFS=$(cd "$(dirname "$LAYERFS")" && pwd)/$(basename "$LAYERFS")
  RUN=$WORK/r$(date +%m%d%H%M%S)
  mkdir -p "$RUN/git" "$RUN/lfs" && cd "$RUN" || die "cannot make $RUN"
  RUN=$(pwd -P); LOG=$RUN/log.txt; : >"$LOG"
  # harness asks the `layerfs` on PATH about a mount, and both must see the same root. Nothing of yours is used:
  # not ~/.harness, not ~/.layerfs, not your git settings, not a session this runs under.
  export PATH="$(dirname "$LAYERFS"):$PATH" LAYERFS_ROOT=$RUN/lr LAYERFS_CALLER=demo HARNESS_UPDATE=off
  export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
  export GIT_AUTHOR_NAME=demo GIT_AUTHOR_EMAIL=demo@example.invalid GIT_COMMITTER_NAME=demo GIT_COMMITTER_EMAIL=demo@example.invalid
  unset HARNESS_HOME HARNESS_SESSION HARNESS_ENGINEER CLAUDECODE CLAUDE_PROJECT_DIR CLAUDE_ENV_FILE
  trap teardown EXIT; trap 'exit 130' INT TERM
  say "== in $RUN"
  setup; workspaces; write_and_commit; land; faults
  [ -z "$FULL" ] || full
  report
  say; say "report: $RUN/report.md"
  [ "$BAD" = 0 ] || { say "$BAD check(s) not as expected; log: $LOG"; exit 1; }
}

clean() {
  [ -f "$WORK/$MARK" ] || die "$WORK is not this demonstration's folder"
  for RUN in "$WORK"/r[0-9]*; do
    [ -d "$RUN" ] || continue
    LOG=/dev/null; export LAYERFS_ROOT=$RUN/lr LAYERFS_CALLER=demo; teardown
  done
  # Never delete through a mount.
  mounted "$WORK/" && die "something is still mounted under $WORK: mount | grep $WORK"
  rm -rf "$WORK" && say "deleted $WORK"
}

case ${1:-} in
  check) check build && say "ready to build" ;;
  build) build ;;
  run) shift; run "$@" ;;
  clean) clean ;;
  *) usage; exit 2 ;;
esac
