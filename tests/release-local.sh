#!/bin/sh
# scripts/release-local.sh, scripts/release-tag.sh, scripts/release-publish.sh,
# scripts/release-local-remote.sh and the Release workflow's `what is released` job, run against
# stub tools in disposable git repositories: preflight refusals, the workflow fail-fast, target
# list and asset names, pack layout and SHA256SUMS, reuse of verified products, --dry-run,
# --no-publish and the publish path. No real compiler, macOS tool or network is used.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd -P)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/release-local-test.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR RELEASE_LINUX_HOST RELEASE_LOCAL_WORK_DIR \
  RELEASE_LOCAL_REMOTE_DIR RELEASE_LOCAL_JOBS RELEASE_LOCAL_RUN_WAIT
export HOME="$tmp/home" HARNESS_HOME="$tmp/home/.harness" GIT_CONFIG_NOSYSTEM=1
export GIT_CONFIG_GLOBAL=/dev/null GIT_TEMPLATE_DIR=''
export GIT_AUTHOR_NAME=test GIT_COMMITTER_NAME=test
export GIT_AUTHOR_EMAIL=test@example.invalid GIT_COMMITTER_EMAIL=test@example.invalid
export STUB_VERSION=9.8.7 STUB_SYSROOT="$tmp/sysroot"
export STUB_LOG="$tmp/log/calls" STUB_MKTEMP_N="$tmp/log/mktemp-n" STUB_HOME="$tmp"
export RELEASE_LOCAL_RUN_WAIT=0
mkdir -p "$HOME" "$HARNESS_HOME" "$tmp/bin" "$tmp/log" "$STUB_SYSROOT/lib/rustlib/x86_64-apple-darwin/lib" "$STUB_SYSROOT/bin"
: > "$STUB_LOG"
fail() { echo "release-local test: $*" >&2; exit 1; }
called() { grep -F -- "$1" "$STUB_LOG" >/dev/null 2>&1; }

# --- stub tools -------------------------------------------------------------------------------
cat > "$tmp/bin/cargo" <<'STUB'
#!/bin/sh
echo "cargo $*" >> "$STUB_LOG"
case "$1" in
  --version) echo "cargo 1.96.0 (30a34c682 2026-05-25)"; exit 0 ;;
  test)
    case "$*" in *"--test distribution"*) ;; *) echo "cargo stub: unexpected test $*" >&2; exit 2 ;; esac
    [ -z "${FAIL_DISTRIBUTION:-}" ] || { echo "distribution test failed" >&2; exit 101; }
    exit 0 ;;
  build) ;;
  *) echo "cargo stub: unexpected $*" >&2; exit 2 ;;
esac
target="" prev=""
for a in "$@"; do [ "$prev" = "--target" ] && target="$a"; prev=$a; done
[ -n "$target" ] && [ -n "${CARGO_TARGET_DIR:-}" ] || { echo "cargo stub: no target or CARGO_TARGET_DIR" >&2; exit 2; }
dir="$CARGO_TARGET_DIR/$target/release"
mkdir -p "$dir"
case "$target" in
  aarch64-apple-darwin)
    # Linkers sign an arm64 Mach-O by themselves.
    printf '#!/bin/sh\n# arch=arm64\n# signed\necho "harness %s"\n' "$STUB_VERSION" > "$dir/harness" ;;
  x86_64-apple-darwin)
    printf '#!/bin/sh\n# arch=x86_64\necho "harness %s"\n' "$STUB_VERSION" > "$dir/harness" ;;
  x86_64-unknown-linux-musl)
    printf '#!/bin/sh\necho "harness %s"\n# arch=X86-64\n' "$STUB_VERSION" > "$dir/harness" ;;
  aarch64-unknown-linux-musl)
    printf '#!/bin/sh\necho "harness %s"\n# arch=AArch64\n' "$STUB_VERSION" > "$dir/harness" ;;
  *) echo "cargo stub: unknown target $target" >&2; exit 2 ;;
esac
chmod +x "$dir/harness"
STUB
cat > "$tmp/bin/rustc" <<'STUB'
#!/bin/sh
echo "rustc $*" >> "$STUB_LOG"
case "$1" in
  --version) echo "rustc 1.96.0 (ac68faa20 2026-05-25)" ;;
  --print) [ "$2" = sysroot ] && echo "$STUB_SYSROOT" ;;
  *) exit 0 ;;
esac
STUB
cat > "$tmp/bin/rustup" <<'STUB'
#!/bin/sh
echo "rustup $*" >> "$STUB_LOG"
case "$1 $2" in
  "target list")
    case "$*" in
      *--installed*) printf '%s\n' x86_64-unknown-linux-musl aarch64-unknown-linux-musl ;;
      *) printf '%s\n' x86_64-unknown-linux-musl aarch64-unknown-linux-musl ;;
    esac ;;
  *) exit 0 ;;
esac
STUB
cat > "$tmp/bin/curl" <<'STUB'
#!/bin/sh
echo "curl $*" >> "$STUB_LOG"
exit 99
STUB
cat > "$tmp/bin/lipo" <<'STUB'
#!/bin/sh
[ "$1" = -archs ] || { echo "lipo stub: unexpected $*" >&2; exit 1; }
grep -q '^# arch=arm64' "$2" && { echo arm64; exit 0; }
grep -q '^# arch=x86_64' "$2" && { echo x86_64; exit 0; }
echo unknown; exit 1
STUB
cat > "$tmp/bin/codesign" <<'STUB'
#!/bin/sh
echo "codesign $*" >> "$STUB_LOG"
case "$1" in
  --verify)
    grep -q '^# signed' "$4" || { echo "$4: code object is not signed at all" >&2; exit 1; } ;;
  --force)
    grep -q '^# signed' "$4" || printf '# signed\n' >> "$4" ;;
  *) exit 1 ;;
esac
STUB
cat > "$tmp/bin/arch" <<'STUB'
#!/bin/sh
[ "$1" = -x86_64 ] || { echo "arch stub: unexpected $*" >&2; exit 1; }
shift
exec "$@"
STUB
cat > "$tmp/bin/musl-gcc" <<'STUB'
#!/bin/sh
exit 0
STUB
cp "$tmp/bin/musl-gcc" "$tmp/bin/aarch64-linux-gnu-gcc"
cp "$tmp/bin/musl-gcc" "$tmp/bin/sudo"
cat > "$tmp/bin/sha256sum" <<'STUB'
#!/bin/sh
python3 -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest()+"  "+sys.argv[1])' "$1"
STUB
cat > "$tmp/bin/readelf" <<'STUB'
#!/bin/sh
[ "$1" = -h ] || { echo "readelf stub: unexpected $*" >&2; exit 1; }
if grep -q 'arch=AArch64' "$2"; then
  echo "  Machine:                           AArch64"
else
  echo "  Machine:                           Advanced Micro Devices X86-64"
fi
STUB
cat > "$tmp/bin/gh" <<'STUB'
#!/bin/sh
echo "gh $*" >> "$STUB_LOG"
case "$1" in
  repo) echo owner/repo ;;
  run)
    case "$2" in
      list) [ -z "${STUB_RUN_ID:-}" ] || printf '%s\n' "$STUB_RUN_ID" ;;
      cancel) echo "cancelled $3" >> "$STUB_LOG" ;;
    esac ;;
  release)
    case "$2" in
      view) exit "${STUB_RELEASE_VIEW_EXIT:-1}" ;;
      create) echo "created $3" >> "$STUB_LOG" ;;
    esac ;;
  api)
    case "$*" in
      *"--paginate"*)
        if [ -n "${STUB_RELEASED+x}" ]; then printf '%s\n' "$STUB_RELEASED"; else printf '%s\n' v9.8.6 v9.8.5; fi ;;
      *"/generate-notes"*)
        printf 'notes %s\n' "${STUB_URL:-https://github.com/owner/repo/compare/v9.8.6...v9.8.7}" ;;
    esac ;;
esac
STUB
cat > "$tmp/bin/mktemp" <<'STUB'
#!/bin/sh
echo "mktemp $*" >> "$STUB_LOG"
# Only a release-local template is handled here (a fixed six-character suffix is enough for the
# test); everything else goes to the system mktemp.
case "$*" in
  *release-local.XXXXXX*)
    if [ "$1" = -d ]; then
      n=0
      [ ! -f "$STUB_MKTEMP_N" ] || n=$(cat "$STUB_MKTEMP_N")
      n=$((n + 1))
      printf '%s' "$n" > "$STUB_MKTEMP_N"
      dir="${2%XXXXXX}abc00$n"
      mkdir -p "$dir"
      printf '%s\n' "$dir"
      exit 0
    fi ;;
esac
exec /usr/bin/mktemp "$@"
STUB
# Inside the stubbed remote shell no GITHUB_* variable is inherited: the stub runs `sh -c "$*"`
# in this test's environment, and the remote commands must not depend on the runner's.
cat > "$tmp/bin/ssh" <<'STUB'
#!/bin/sh
echo "ssh $*" >> "$STUB_LOG"
while [ "$#" -gt 0 ]; do
  case "$1" in
    -o) shift 2 ;;
    -*) shift ;;
    *) break ;;
  esac
done
host=$1; shift
case "$host" in
  fake-linux | fake-home | fake-space | fake-bad) ;;
  *) echo "ssh stub: unknown host $host" >&2; exit 255 ;;
esac
if [ "$host" = fake-bad ] && [ "$(printf '%s' "$*" | sed -n 's/.*\(mktemp\) -d.*/yes/p')" = yes ]; then
  # A host that answers with a path outside the base it was asked for.
  echo "/elsewhere/release-local.abc123"
  exit 0
fi
exec env -u GITHUB_REF -u GITHUB_REF_TYPE -u GITHUB_REF_NAME -u GITHUB_SHA -u GITHUB_OUTPUT \
  -u GITHUB_REPOSITORY -u GITHUB_WORKSPACE sh -c "$*"
STUB
chmod +x "$tmp/bin/"*
export PATH="$tmp/bin:$PATH"

# --- disposable repositories; origin is a bare repository beside them ------------------------
git init -q --bare "$tmp/origin.git"
git init -q "$tmp/repo"
cd "$tmp/repo"
git checkout -q -b main
mkdir -p scripts rust .github/workflows experiments orca/src orca/assets skills/harness hooks .claude-plugin \
  rust/src rust/crates/harness-bridge rust/tests rust/.cargo
cp "$root"/scripts/release-local.sh "$root"/scripts/release-local-remote.sh "$root"/scripts/release-tag.sh \
  "$root"/scripts/release-publish.sh "$root"/scripts/orca-release-tree.sh scripts/
# The stub stands in for the real check-patch: it logs the call and fails when FAIL_CHECK_PATCH exists.
cat > scripts/check-patch.py <<'PY'
import os, sys
log = os.environ.get("STUB_LOG")
if log:
    with open(log, "a") as f:
        f.write("check-patch " + " ".join(sys.argv[1:]) + "\n")
sys.exit(1 if os.path.exists("FAIL_CHECK_PATCH") else 0)
PY
cat > rust/Cargo.toml <<'TOML'
[package]
name = "harness"
version = "9.8.7"
TOML
printf 'name: CI\n' > .github/workflows/ci.yml
printf 'name: Release\n' > .github/workflows/release.yml
for f in LICENSE install.sh orca-plugin.json orca/src/commands.ts orca/src/panel.tsx orca/src/worker.ts \
  orca/src/version.ts orca/assets/cover.jpg rust/Cargo.lock rust/build.rs rust/src/main.rs rust/src/lib.rs \
  rust/.cargo/config.toml rust/crates/harness-bridge/Cargo.toml rust/tests/distribution.rs \
  .claude-plugin/plugin.json skills/harness/SKILL.md hooks/hooks.json hooks/register.tsx; do
  printf 'placeholder for %s\n' "$f" > "$f"
done
printf 'not in the release.\n' > experiments/fixture.txt
git add -A
git commit -qm base
git remote add origin "$tmp/origin.git"
git push -q origin main
# The reviewed source commit: .github/workflows agrees with main at this point.
printf 'more\n' >> rust/src/lib.rs
git commit -qam 'source for 9.8.7'
source_commit=$(git rev-parse HEAD)
# A later merge on main changes a workflow file: the workflow-token tag push would now be refused.
printf 'name: CI\non: [push]\n' > .github/workflows/ci.yml
git commit -qam 'later workflow change'
tip_commit=$(git rev-parse HEAD)
git push -q origin main
# A commit on another branch is not on main.
git checkout -q -b side "$source_commit"
printf 'version = "9.8.8"\n' >> rust/Cargo.toml
git commit -qam 'side branch'
side_commit=$(git rev-parse HEAD)
git checkout -q main
git worktree prune

script="$tmp/repo/scripts/release-local.sh"
work="$tmp/work"
host_args="--linux-host fake-linux --work-dir $work"
run() { sh "$script" "$@"; }

# --- --help -----------------------------------------------------------------------------------
run --help > "$tmp/help"
for word in --dry-run --no-publish --linux-host --work-dir Prerequisites 'static.rust-lang.org' 'git worktree' \
  'musl-tools gcc-aarch64-linux-gnu'; do
  grep -F -- "$word" "$tmp/help" >/dev/null || fail "--help does not mention: $word"
done

# --- preflight refusals -----------------------------------------------------------------------
refuse() {
  what=$1; shift
  : > "$STUB_LOG"
  if run "$@" > "$tmp/out" 2> "$tmp/err"; then cat "$tmp/out" "$tmp/err" >&2; fail "unexpectedly accepted: $what"; fi
  grep -F -- "$what" "$tmp/err" >/dev/null || { cat "$tmp/err" >&2; fail "wrong refusal for: $what"; }
  ! called "cargo build" || fail "built before refusing: $what"
  ! called "ssh " || fail "connected before refusing: $what"
}
refuse 'not the full id of a commit' abc123 $host_args
refuse 'no such commit' 0000000000000000000000000000000000000000 $host_args
refuse 'is not on origin/main' "$side_commit" $host_args
refuse 'no Linux host' "$tip_commit" --work-dir "$work"
touch FAIL_CHECK_PATCH
refuse 'check-patch' "$tip_commit" $host_args
rm -f FAIL_CHECK_PATCH
# a tag that already exists on origin is refused before check-patch runs
git tag v9.8.7 "$source_commit"
git push -q origin refs/tags/v9.8.7
: > "$STUB_LOG"
if run "$tip_commit" $host_args > "$tmp/out" 2> "$tmp/err"; then fail "accepted an existing tag"; fi
grep -F 'v9.8.7 already exists' "$tmp/err" >/dev/null || { cat "$tmp/err" >&2; fail "wrong refusal for an existing tag"; }
! called "check-patch " || fail "check-patch ran although the tag exists"
git push -q origin :refs/tags/v9.8.7
git tag -d v9.8.7 >/dev/null
[ -z "$(git ls-remote --tags origin refs/tags/v9.8.7)" ] || fail 'tag was not removed'
# the distribution test runs inside the clean checkout of $commit
: > "$STUB_LOG"
if ( FAIL_DISTRIBUTION=1; export FAIL_DISTRIBUTION; run "$tip_commit" $host_args ) > "$tmp/out" 2> "$tmp/err"; then
  fail "accepted a commit whose distribution test fails"
fi
grep -F 'distribution test failed' "$tmp/err" >/dev/null || { cat "$tmp/err" >&2; fail "wrong refusal for a failing distribution test"; }
! called "cargo build" || fail "built although the distribution test failed"
called "cargo test --quiet --locked --test distribution" || fail "distribution test not run in the preflight"

# --- --dry-run: validates, lists products, builds nothing, connects nowhere -------------------
: > "$STUB_LOG"; rm -rf "$work"
run "$tip_commit" --dry-run $host_args > "$tmp/dry"
for word in "commit: $tip_commit" "tag: v9.8.7" "linux host: fake-linux" aarch64-apple-darwin \
  x86_64-apple-darwin x86_64-unknown-linux-musl aarch64-unknown-linux-musl 'not built yet' \
  'nothing built, nothing published'; do
  grep -F -- "$word" "$tmp/dry" >/dev/null || { cat "$tmp/dry" >&2; fail "dry run output lacks: $word"; }
done
[ "$(grep -c 'not built yet' "$tmp/dry")" = 4 ] || { cat "$tmp/dry" >&2; fail "dry run does not list four missing products"; }
! called "cargo build" || fail "dry run built"
! called "cargo test" || fail "dry run ran tests"
! called "ssh " || fail "dry run connected over ssh"
called "check-patch $tip_commit cli" || fail "dry run skipped the preflight check-patch"
[ ! -e "$work/dist" ] || fail "dry run wrote dist"
[ ! -e "$work/src" ] || fail "dry run created the checkout"

# --- --no-publish: build, verify, pack; stop before the release commit, tag and release -------
: > "$STUB_LOG"
run "$tip_commit" --no-publish $host_args > "$tmp/nopub" 2>&1 || { cat "$tmp/nopub" >&2; fail "--no-publish failed"; }
called "cargo test --quiet --locked --test distribution" || fail "distribution test not run"
called "cargo test --manifest-path" && fail "the distribution test should run from inside the clean checkout" || true
for t in aarch64-apple-darwin x86_64-apple-darwin; do
  called "cargo build --release --locked --target $t" || fail "macOS target not built: $t"
done
grep -F "ssh -o BatchMode=yes fake-linux mkdir -p '/tmp' && mktemp -d '/tmp/release-local.XXXXXX'" "$STUB_LOG" >/dev/null ||
  { cat "$STUB_LOG" >&2; fail "no remote temp dir under the default base /tmp"; }
grep -E "release-local-remote\.sh' '/tmp/release-local\.[^']+' 'v9\.8\.7' '1\.96\.0' '2' x86_64-unknown-linux-musl aarch64-unknown-linux-musl" "$STUB_LOG" >/dev/null ||
  { cat "$STUB_LOG" >&2; fail "remote script not given dir, tag, rust version, jobs and both targets"; }
# the default base dir is cleaned up on the host: the script removes only its own release-local dir
grep -F "rm -rf -- '/tmp/release-local.abc001'" "$STUB_LOG" >/dev/null ||
  { cat "$STUB_LOG" >&2; fail "default remote temp dir was not removed"; }
[ ! -e /tmp/release-local.abc001 ] || fail "default remote temp dir was left behind"
called "codesign --force --sign - " || fail "unsigned x86_64 binary was not signed ad hoc"
grep -F "aarch64-apple-darwin: harness 9.8.7; lipo -archs: arm64; codesign: valid" "$tmp/nopub" >/dev/null ||
  { cat "$tmp/nopub" >&2; fail "arm64 checks not reported"; }
grep -F "x86_64-apple-darwin: harness 9.8.7" "$tmp/nopub" >/dev/null || { cat "$tmp/nopub" >&2; fail "Rosetta run not reported"; }
grep -F "aarch64-unknown-linux-musl machine: AArch64" "$tmp/nopub" >/dev/null ||
  { cat "$tmp/nopub" >&2; fail "ELF machine check not reported"; }
grep -F "x86_64-unknown-linux-musl version: harness 9.8.7" "$tmp/nopub" >/dev/null ||
  { cat "$tmp/nopub" >&2; fail "x86_64 Linux run not reported"; }
# pack layout and checksums, the same rules as release.yml
names="aarch64-apple-darwin aarch64-unknown-linux-musl x86_64-apple-darwin x86_64-unknown-linux-musl"
for t in $names; do
  asset="harness-v9.8.7-$t.tar.gz"
  [ "$(tar -tzf "$work/dist/$asset" | tr '\n' ' ')" = "harness " ] || fail "$asset does not hold only harness at the root"
  mkdir -p "$tmp/unpack"
  tar -xzf "$work/dist/$asset" -C "$tmp/unpack" harness
  [ -x "$tmp/unpack/harness" ] || fail "$asset: harness is not executable"
  "$tmp/unpack/harness" | grep -qx 'harness 9.8.7' || fail "$asset: harness does not print its version"
  rm -rf "$tmp/unpack"
  line="$(cat "$work/dist/$asset.sha256")"
  [ "$(printf '%s' "$line" | awk '{ print $2 }')" = "$asset" ] || fail "$asset.sha256 does not name $asset"
  want="$(python3 -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$work/dist/$asset")"
  [ "$(printf '%s' "$line" | awk '{ print $1 }')" = "$want" ] || fail "$asset.sha256 has the wrong sum"
  [ "$(wc -l < "$work/dist/$asset.sha256" | tr -d ' ')" = 1 ] || fail "$asset.sha256 is not one line"
done
[ "$(awk '{ print $2 }' "$work/dist/SHA256SUMS" | tr '\n' ' ')" = \
  "harness-v9.8.7-aarch64-apple-darwin.tar.gz harness-v9.8.7-aarch64-unknown-linux-musl.tar.gz harness-v9.8.7-x86_64-apple-darwin.tar.gz harness-v9.8.7-x86_64-unknown-linux-musl.tar.gz " ] ||
  { cat "$work/dist/SHA256SUMS" >&2; fail "SHA256SUMS order or names wrong"; }
( cd "$work/dist" && cat harness-v9.8.7-*.tar.gz.sha256 ) | cmp -s - "$work/dist/SHA256SUMS" ||
  fail "SHA256SUMS is not the four .sha256 files concatenated"
grep -F 'dist ready' "$tmp/nopub" >/dev/null || fail "the dist dir was not printed"
grep -F 'stopping before the release commit' "$tmp/nopub" >/dev/null || fail "--no-publish did not say it stopped"
! called "release create" || fail "--no-publish created a release"
! called "git push" || fail "--no-publish pushed"
[ -z "$(git ls-remote --tags origin refs/tags/v9.8.7)" ] || fail "--no-publish pushed a tag"
[ "$(git worktree list | wc -l | tr -d ' ')" = 1 ] || fail "the clean checkout worktree was left behind"
[ -z "$(find /tmp -maxdepth 1 -name 'release-local.*' -user "$(id -un)" 2>/dev/null)" ] || echo "note: a /tmp/release-local.* dir is left" >&2

# --- reuse: a verified product is kept; a tampered one is rebuilt ----------------------------
: > "$STUB_LOG"
run "$tip_commit" --no-publish $host_args > "$tmp/again" 2>&1 || { cat "$tmp/again" >&2; fail "second run failed"; }
grep -F "aarch64-apple-darwin: kept existing" "$tmp/again" >/dev/null || fail "valid macOS product was not kept"
grep -F "aarch64-unknown-linux-musl: kept existing" "$tmp/again" >/dev/null || fail "valid Linux product was not kept"
! called "cargo build " || fail "second run rebuilt a verified product"
! called "ssh " || fail "second run connected although every Linux product was valid"
: > "$STUB_LOG"
run "$tip_commit" --dry-run $host_args > "$tmp/dry2"
[ "$(grep -c 'built and valid' "$tmp/dry2")" = 4 ] || { cat "$tmp/dry2" >&2; fail "dry run does not report four valid products"; }
# an archive that no longer matches its .sha256 is rebuilt; the other platforms are kept
printf 'x' >> "$work/dist/harness-v9.8.7-x86_64-unknown-linux-musl.tar.gz"
: > "$STUB_LOG"
run "$tip_commit" --no-publish $host_args > "$tmp/tampered" 2>&1 || { cat "$tmp/tampered" >&2; fail "rebuild after tamper failed"; }
grep -F "x86_64-apple-darwin: kept existing" "$tmp/tampered" >/dev/null || fail "untouched macOS product was not kept"
grep -E "release-local-remote\.sh' '[^']+' 'v9\.8\.7' '[^']+' '[^']+' x86_64-unknown-linux-musl$" "$STUB_LOG" >/dev/null ||
  { cat "$STUB_LOG" >&2; fail "tampered Linux product was not the only one rebuilt"; }
grep -E "cargo build --release --locked --target x86_64-unknown-linux-musl" "$STUB_LOG" >/dev/null ||
  { cat "$STUB_LOG" >&2; fail "tampered Linux product was not rebuilt"; }
! called "cargo build --release --locked --target aarch64-apple-darwin" || fail "untouched arm64 product rebuilt"
# a .sha256 naming another asset makes that product invalid too
rm -f "$work/dist/harness-v9.8.7-aarch64-apple-darwin.tar.gz.sha256"
printf '%s  harness-other.tar.gz\n' 0000000000000000000000000000000000000000000000000000000000000000 \
  > "$work/dist/harness-v9.8.7-aarch64-apple-darwin.tar.gz.sha256"
: > "$STUB_LOG"
run "$tip_commit" --no-publish $host_args > "$tmp/tampered2" 2>&1 || { cat "$tmp/tampered2" >&2; fail "rebuild after sha mismatch failed"; }
called "cargo build --release --locked --target aarch64-apple-darwin" || fail "product with a bad .sha256 was not rebuilt"
called "gh release create" && fail "no-publish created a release" || true

# --- --linux-dir / RELEASE_LOCAL_REMOTE_DIR: the remote base directory ------------------------
# --help names it; --dry-run prints the resolved base; a bad base is refused before any ssh.
grep -F -- '--linux-dir' "$tmp/help" >/dev/null || fail "--help does not mention --linux-dir"
grep -F 'RELEASE_LOCAL_REMOTE_DIR' "$tmp/help" >/dev/null || fail "--help does not mention RELEASE_LOCAL_REMOTE_DIR"
: > "$STUB_LOG"
run "$tip_commit" --dry-run --linux-host fake-linux --linux-dir "$tmp/home/release-local" --work-dir "$work" > "$tmp/dry-dir"
grep -F "linux dir: $tmp/home/release-local" "$tmp/dry-dir" >/dev/null || { cat "$tmp/dry-dir" >&2; fail "dry run does not print --linux-dir"; }
! called "ssh " || fail "dry run connected"
for bad in relative/path ""; do
  if run "$tip_commit" --dry-run --linux-host fake-linux --linux-dir "$bad" --work-dir "$work" > "$tmp/out" 2> "$tmp/err"; then
    fail "accepted --linux-dir '$bad'"
  fi
  grep -F -- '--linux-dir' "$tmp/err" >/dev/null || { cat "$tmp/err" >&2; fail "wrong refusal for --linux-dir '$bad'"; }
done
if run "$tip_commit" --dry-run --linux-host fake-linux --linux-dir "/tmp/a'b" --work-dir "$work" > "$tmp/out" 2> "$tmp/err"; then
  fail "accepted a --linux-dir with a single quote"
fi
grep -F 'single quote' "$tmp/err" >/dev/null || { cat "$tmp/err" >&2; fail "wrong refusal for a single quote in --linux-dir"; }
# an explicit base (under $HOME on the host) is created, used and only its own dir is removed
rm -rf "$tmp/home/release-local" "$work"
: > "$STUB_LOG"
run "$tip_commit" --no-publish --linux-host fake-home --linux-dir "$tmp/home/release-local" --work-dir "$work" > "$tmp/dir-home" 2>&1 ||
  { cat "$tmp/dir-home" >&2; fail "--linux-dir under HOME failed"; }
grep -F "ssh -o BatchMode=yes fake-home mkdir -p '$tmp/home/release-local' && mktemp -d '$tmp/home/release-local/release-local.XXXXXX'" "$STUB_LOG" >/dev/null ||
  { cat "$STUB_LOG" >&2; fail "explicit base not created and templated under"; }
grep -E "release-local-remote\.sh' '$tmp/home/release-local/release-local\.[^']+' 'v9\.8\.7'" "$STUB_LOG" >/dev/null ||
  { cat "$STUB_LOG" >&2; fail "remote script not given the dir under the explicit base"; }
grep -F "rm -rf -- '$tmp/home/release-local/release-local." "$STUB_LOG" >/dev/null ||
  { cat "$STUB_LOG" >&2; fail "explicit-base remote dir was not removed"; }
[ -d "$tmp/home/release-local" ] || fail "the base dir itself must be left in place"
[ -z "$(find "$tmp/home/release-local" -mindepth 1 2>/dev/null)" ] || fail "a release-local dir was left under the explicit base"
# the same base through the environment variable
rm -rf "$tmp/home/release-local" "$work"
: > "$STUB_LOG"
RELEASE_LOCAL_REMOTE_DIR="$tmp/home/release-local" run "$tip_commit" --no-publish --linux-host fake-home --work-dir "$work" > "$tmp/dir-env" 2>&1 ||
  { cat "$tmp/dir-env" >&2; fail "RELEASE_LOCAL_REMOTE_DIR failed"; }
grep -F "mktemp -d '$tmp/home/release-local/release-local.XXXXXX'" "$STUB_LOG" >/dev/null ||
  { cat "$STUB_LOG" >&2; fail "RELEASE_LOCAL_REMOTE_DIR was not used as the base"; }
# --linux-dir wins over the environment
rm -rf "$tmp/home/release-local" "$tmp/home/other-base" "$work"
: > "$STUB_LOG"
RELEASE_LOCAL_REMOTE_DIR="$tmp/home/release-local" run "$tip_commit" --no-publish --linux-host fake-home --linux-dir "$tmp/home/other-base" --work-dir "$work" > "$tmp/dir-both" 2>&1 ||
  { cat "$tmp/dir-both" >&2; fail "--linux-dir over the env failed"; }
grep -F "mktemp -d '$tmp/home/other-base/release-local.XXXXXX'" "$STUB_LOG" >/dev/null ||
  { cat "$STUB_LOG" >&2; fail "--linux-dir did not win over RELEASE_LOCAL_REMOTE_DIR"; }
! grep -F "$tmp/home/release-local" "$STUB_LOG" >/dev/null || fail "the env base was used although --linux-dir was given"
# a base with a space is quoted as one word on every ssh command
rm -rf "$tmp/home/release local" "$work"
: > "$STUB_LOG"
run "$tip_commit" --no-publish --linux-host fake-space --linux-dir "$tmp/home/release local" --work-dir "$work" > "$tmp/dir-space" 2>&1 ||
  { cat "$tmp/dir-space" >&2; fail "--linux-dir with a space failed"; }
grep -F "mkdir -p '$tmp/home/release local' && mktemp -d '$tmp/home/release local/release-local.XXXXXX'" "$STUB_LOG" >/dev/null ||
  { cat "$STUB_LOG" >&2; fail "base with a space was not single-quoted"; }
grep -E "release-local-remote\.sh' '$tmp/home/release local/release-local\.[^']+' 'v9\.8\.7'" "$STUB_LOG" >/dev/null ||
  { cat "$STUB_LOG" >&2; fail "remote dir with a space was not single-quoted"; }
grep -F "cat '$tmp/home/release local/release-local." "$STUB_LOG" >/dev/null ||
  { cat "$STUB_LOG" >&2; fail "fetch did not quote the path with a space"; }
[ -f "$work/dist/harness-v9.8.7-x86_64-unknown-linux-musl.tar.gz" ] || fail "fetch from a base with a space produced no archive"
[ -z "$(find "$tmp/home/release local" -mindepth 1 2>/dev/null)" ] || fail "a release-local dir was left under the base with a space"
# a host that answers with a path outside the base is refused, and nothing under it is removed
rm -rf "$work"
: > "$STUB_LOG"
if run "$tip_commit" --no-publish --linux-host fake-bad --linux-dir "$tmp/home/release-local" --work-dir "$work" > "$tmp/out" 2> "$tmp/err"; then
  fail "accepted a remote dir outside --linux-dir"
fi
grep -F "unexpected remote temp dir" "$tmp/err" >/dev/null || { cat "$tmp/err" >&2; fail "wrong refusal for a remote dir outside the base"; }
! grep -F "rm -rf -- /elsewhere" "$STUB_LOG" >/dev/null || fail "removed a dir outside the base"
rm -rf "$tmp/home/release-local" "$tmp/home/other-base" "$tmp/home/release local" "$work"

# --- release-local-remote.sh refuses a host without the memory the build needs ---------------
rm -rf "$tmp/guard"
mkdir -p "$tmp/guard/src/rust"
printf 'MemTotal:        8000000 kB\nMemAvailable:    1200000 kB\n' > "$tmp/guard/low"
printf 'MemTotal:        8000000 kB\nMemAvailable:    8000000 kB\n' > "$tmp/guard/high"
: > "$STUB_LOG"
if RELEASE_LOCAL_MEMINFO="$tmp/guard/low" sh "$root/scripts/release-local-remote.sh" "$tmp/guard" v9.8.7 1.96.0 1 x86_64-unknown-linux-musl > "$tmp/out" 2> "$tmp/err"; then
  fail "remote script started on 1.2 GB MemAvailable"
fi
grep -F '1171 MB of memory is available' "$tmp/err" >/dev/null || { cat "$tmp/err" >&2; fail "memory guard message wrong"; }
grep -F 'about 5120 MB' "$tmp/err" >/dev/null || fail "memory guard did not account for jobs"
! called "cargo build" || fail "remote script built although memory was short"
# the same file says plenty: the guard passes and the build is attempted
: > "$STUB_LOG"
RELEASE_LOCAL_MEMINFO="$tmp/guard/high" sh "$root/scripts/release-local-remote.sh" "$tmp/guard" v9.8.7 1.96.0 1 x86_64-unknown-linux-musl > "$tmp/out" 2> "$tmp/err" || true
called "cargo build" || { cat "$tmp/err" >&2; fail "memory guard blocked a host with 8 GB"; }
rm -rf "$tmp/guard"

# --- release.yml's `what is released` job, run against the same repositories -----------------
workflow="$root/.github/workflows/release.yml"
job="$tmp/source-job"
awk '/- id: source/ { found=1 } found && /run: \|/ { grab=1; next } grab && /^          / { sub(/^          /, ""); print; next } grab { exit }' \
  "$workflow" > "$job"
grep -F 'git diff --name-only "$commit" origin/main -- .github/workflows' "$job" >/dev/null ||
  { cat "$job" >&2; fail "source job has no workflow-diff fail-fast"; }
source_job() {
  # $1: the dispatch commit (empty when started by a tag push)
  : > "$tmp/GITHUB_OUTPUT"
  # Only this test's own STUB_ names are read: a runner sets GITHUB_REF, GITHUB_REF_TYPE,
  # GITHUB_REF_NAME and GITHUB_SHA on every job, and falling back to those put the runner's real
  # commit and ref into a job that can only see this sandbox, where that commit does not exist.
  env COMMIT="$1" GITHUB_REF="${STUB_REF:-refs/heads/main}" \
    GITHUB_REF_TYPE="${STUB_REF_TYPE:-branch}" \
    GITHUB_REF_NAME="${STUB_REF_NAME:-main}" GITHUB_SHA="${STUB_SHA:-$tip_commit}" \
    GITHUB_OUTPUT="$tmp/GITHUB_OUTPUT" GITHUB_REPOSITORY=owner/repo \
    PATH="$tmp/bin:$PATH" \
    bash -ec "$(cat "$job")" > "$tmp/job.out" 2> "$tmp/job.err"
}
[ -n "$(cat "$job")" ] || fail "could not read the source job script"
# $source_commit predates the workflow change on main: fail fast, naming the file and the two ways forward
if source_job "$source_commit"; then cat "$tmp/job.out" "$tmp/GITHUB_OUTPUT" >&2; fail "accepted a commit whose .github/workflows differs from main"; fi
grep -F '.github/workflows/ci.yml' "$tmp/job.err" "$tmp/job.out" >/dev/null ||
  { cat "$tmp/job.err" >&2; fail "fail-fast does not name the changed workflow file"; }
grep -F 'workflows permission' "$tmp/job.err" "$tmp/job.out" >/dev/null || fail "fail-fast does not give the reason"
grep -F 'scripts/release-local.sh' "$tmp/job.err" "$tmp/job.out" >/dev/null || fail "fail-fast does not name the local path"
grep -F "origin/main's full id $tip_commit" "$tmp/job.err" "$tmp/job.out" >/dev/null || fail "fail-fast does not name main's id"
# current main: accepted, publish=true
if ! source_job "$tip_commit"; then cat "$tmp/job.err" >&2; fail "rejected current origin/main"; fi
grep -qx 'publish=true' "$tmp/GITHUB_OUTPUT" || { cat "$tmp/GITHUB_OUTPUT" >&2; fail "publish not set for main"; }
grep -qx 'skip=false' "$tmp/GITHUB_OUTPUT" || fail "skip should be false for main"
# a tag push whose release already exists builds and publishes nothing; one without a release publishes
STUB_REF_TYPE=tag STUB_REF_NAME=v9.8.7 STUB_RELEASE_VIEW_EXIT=0 source_job "" ||
  { cat "$tmp/job.err" >&2; fail "rejected a tag whose release exists"; }
grep -qx 'skip=true' "$tmp/GITHUB_OUTPUT" && grep -qx 'publish=false' "$tmp/GITHUB_OUTPUT" ||
  { cat "$tmp/GITHUB_OUTPUT" >&2; fail "a tag with an existing release must set publish=false skip=true"; }
STUB_REF_TYPE=tag STUB_REF_NAME=v9.8.7 STUB_RELEASE_VIEW_EXIT=1 source_job "" ||
  { cat "$tmp/job.err" >&2; fail "rejected a tag without a release"; }
grep -qx 'publish=true' "$tmp/GITHUB_OUTPUT" || { cat "$tmp/GITHUB_OUTPUT" >&2; fail "a tag without a release must publish"; }
# the existing checks still hold
if source_job router; then fail "accepted a non-hex commit"; fi
grep -F 'not the full id of a commit' "$tmp/job.out" "$tmp/job.err" >/dev/null || fail "bad sha check changed"
if STUB_REF=refs/heads/other source_job "$tip_commit"; then fail "accepted a dispatch from a branch other than main"; fi
grep -F 'start it from main' "$tmp/job.out" "$tmp/job.err" >/dev/null || fail "branch check changed"

# --- release-publish.sh on its own: wrong generated range and first release -------------------
mkdir -p "$tmp/pubdir/dist" "$tmp/pubdir/scripts"
cp "$root/scripts/release-publish.sh" "$tmp/pubdir/scripts/"
printf 'x' > "$tmp/pubdir/dist/harness-v9.8.7-aarch64-apple-darwin.tar.gz"
printf 'x' > "$tmp/pubdir/dist/SHA256SUMS"
: > "$STUB_LOG"
if ( cd "$tmp/pubdir" && TAG=v9.8.7 GH_REPO=owner/repo STUB_URL="https://github.com/owner/repo/compare/v9.8.5...v9.8.7" \
  sh scripts/release-publish.sh > "$tmp/pub.out" 2> "$tmp/pub.err" ); then
  fail "release-publish published with the wrong generated range"
fi
grep -F 'Expected release notes for v9.8.6...v9.8.7' "$tmp/pub.err" >/dev/null || { cat "$tmp/pub.err" >&2; fail "range check message changed"; }
! called "release create" || fail "release created although the range check failed"
: > "$STUB_LOG"
( cd "$tmp/pubdir" && TAG=v9.8.7 GH_REPO=owner/repo STUB_RELEASED="" \
  sh scripts/release-publish.sh > "$tmp/pub.out" 2>&1 ) || { cat "$tmp/pub.out" >&2; fail "first release failed"; }
! called "releases/generate-notes" || fail "no previous release should not call generate-notes"
called "release create v9.8.7 --title harness v9.8.7 --generate-notes dist/harness-v9.8.7-aarch64-apple-darwin.tar.gz dist/SHA256SUMS" ||
  { cat "$STUB_LOG" >&2; fail "first release arguments wrong"; }

# --- publish: release commit, tag push, notes, release create, cancel the triggered run ------
: > "$STUB_LOG"
STUB_RUN_ID=12345 run "$tip_commit" $host_args > "$tmp/pub" 2>&1 || { cat "$tmp/pub" >&2; fail "publish run failed"; }
tag_sha="$(git ls-remote --tags origin refs/tags/v9.8.7 | awk '{ print $1 }')"
[ -n "$tag_sha" ] || { cat "$tmp/pub" >&2; fail "no tag v9.8.7 on origin"; }
[ "$(git cat-file -t "$tag_sha")" = commit ] || fail "the tag does not point at a commit object"
[ "$(git log -1 --format=%s "$tag_sha")" = 'Package Harness 9.8.7 without experiments and the Android app' ] ||
  fail "release commit message: $(git log -1 --format=%s "$tag_sha")"
[ "$(git rev-parse "$tag_sha^")" = "$tip_commit" ] || fail "release commit parent is not $tip_commit"
git ls-tree -r --name-only "$tag_sha" | grep -q '^experiments/' && fail "release tree still has experiments" || true
git diff-tree --quiet -r "$tip_commit" "$tag_sha" -- . ':(exclude,top)experiments/**' || fail "release tree differs outside experiments"
grep -F "release commit $tag_sha (parent $tip_commit" "$tmp/pub" >/dev/null || fail "publish did not report the release commit"
grep -F "pushed tag v9.8.7 -> $tag_sha" "$tmp/pub" >/dev/null || fail "publish did not report the tag push"
called "gh api repos/owner/repo/releases/generate-notes -f tag_name=v9.8.7 -f previous_tag_name=v9.8.6 --jq .body" ||
  { cat "$STUB_LOG" >&2; fail "notes not generated from the previous version"; }
called "release create v9.8.7 --title harness v9.8.7 --notes-file release-notes.md dist/harness-v9.8.7-aarch64-apple-darwin.tar.gz dist/harness-v9.8.7-aarch64-unknown-linux-musl.tar.gz dist/harness-v9.8.7-x86_64-apple-darwin.tar.gz dist/harness-v9.8.7-x86_64-unknown-linux-musl.tar.gz dist/SHA256SUMS" ||
  { cat "$STUB_LOG" >&2; fail "gh release create arguments differ from release.yml"; }
grep -F 'compare/v9.8.6...v9.8.7' "$work/release-notes.md" >/dev/null || fail "release-notes.md does not hold the generated notes"
called "gh run list --repo owner/repo --branch v9.8.7 --event push --workflow Release" || fail "did not look for the triggered run"
called "cancelled 12345" || fail "did not cancel the Release run started by the tag push"
grep -F 'cancelled Release run 12345' "$tmp/pub" >/dev/null || fail "cancellation not reported"
grep -F "done: https://github.com/owner/repo/releases/tag/v9.8.7" "$tmp/pub" >/dev/null || fail "done line missing"

# --- scripts/release-tag.sh alone: exact message and parent, refuses a bad id -----------------
bad=""
if bad=$(sh "$tmp/repo/scripts/release-tag.sh" not-a-sha 2>&1); then fail "release-tag accepted a bad id"; fi
case "$bad" in *'not the full id of a commit'*) ;; *) fail "release-tag refusal: $bad" ;; esac

echo 'Release local passed'
