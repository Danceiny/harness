#!/bin/sh
# Build, verify, pack and (unless told not to) publish a Harness release without GitHub-hosted
# runners: the two macOS binaries on this Mac (arm64; the Intel one cross-compiled and run under
# Rosetta), the two Linux binaries on one Linux host reached over ssh. Same assets, checksums,
# release commit and release notes as `.github/workflows/release.yml`.
set -eu

usage() {
  cat <<'EOF'
Usage: sh scripts/release-local.sh <commit> [options]

Release a reviewed commit of main without waiting for GitHub-hosted runners.

Arguments:
  <commit>              Full 40-hex id of a commit on origin/main whose rust/Cargo.toml version has
                        no tag yet (tag v<version>).

Options:
  --dry-run             Run the preflight checks (read-only) and print the resolved commit, tag,
                        targets, Linux host and which products are already built and valid. Builds
                        nothing, connects nowhere, publishes nothing.
  --no-publish          Build, verify and pack, write dist/SHA256SUMS, and stop before the release
                        commit, the tag push and `gh release create`.
  --linux-host <host>   ssh host for the Linux targets (default: $RELEASE_LINUX_HOST). The host
                        needs ssh access; when musl-tools or gcc-aarch64-linux-gnu are missing it
                        is installed with passwordless sudo. A minimal Rust toolchain of the same
                        version as this Mac's is installed under the temporary work directory
                        when the host has none, and that directory is removed on exit.
  --linux-dir <dir>     Base directory on the Linux host for the temporary release-local.XXXXXX
                        work directory (default: /tmp, or $RELEASE_LOCAL_REMOTE_DIR). Pass it when
                        the host's /tmp is scanned for executables or not writable. Absolute path;
                        spaces are fine. The base is created if missing and left in place; only
                        the release-local.* directory made under it is removed on exit.
  --work-dir <dir>      Work directory (default: build/release-local in the repository root, or
                        $RELEASE_LOCAL_WORK_DIR). Holds src/ (a clean git worktree), target/,
                        dist/ and pack/. Re-running reuses a tar.gz that matches its .sha256.
  --skip-verify         Skip `cargo test --test distribution` in the preflight.
  --help                Show this help.

Prerequisites:
  - Run from a clone of the repository with `origin` on GitHub and `gh` authenticated for it
    (`gh auth status`); publishing pushes the tag with your own credentials and calls
    `gh release create`.
  - This Mac: macOS on Apple Silicon with the command line tools (tar, lipo, codesign, shasum),
    Rosetta (`arch -x86_64 /usr/bin/true`), and a Rust toolchain 1.85 or later on PATH (cargo and
    rustc; a rustup toolchain under ~/.rustup/toolchains is found when they are not on PATH). When
    the x86_64-apple-darwin standard library is missing it is downloaded from
    https://static.rust-lang.org/dist/ into the work directory; ~/.rustup is never modified.
  - One Linux host with ssh, sudo (for musl-tools gcc-aarch64-linux-gnu), tar and sha256sum.
    The host is only used inside a fresh release-local.XXXXXX directory under /tmp (or --linux-dir),
    removed on exit. It needs about 4 GB plus 1 GB per cargo job of available memory (a single
    rustc of the final crate exceeded 4.3 GB before finishing); the remote script refuses to start
    when MemAvailable is lower. Use a spare host, not a production one; on a shared host cap the
    build (for example inside a systemd scope with MemoryMax) so a shortfall kills only the build.
  - python3 and git (with full history for scripts/check-patch.py).
  - Env: RELEASE_LINUX_HOST (unless --linux-host), RELEASE_LOCAL_REMOTE_DIR (unless --linux-dir),
    RELEASE_LOCAL_WORK_DIR, RELEASE_LOCAL_JOBS (parallel cargo jobs on the Linux host, default 2),
    RELEASE_LOCAL_MIN_MEMORY_MB (override the remote memory check).

Products (same names and format as release.yml):
  dist/harness-vX.Y.Z-<target>.tar.gz          holding `harness` at the archive root
  dist/harness-vX.Y.Z-<target>.tar.gz.sha256   `<sha256>  <asset>`
  dist/SHA256SUMS                              the four .sha256 lines, in glob order
  targets: aarch64-apple-darwin, x86_64-apple-darwin, x86_64-unknown-linux-musl,
           aarch64-unknown-linux-musl
EOF
}

die() { printf 'release-local: %s\n' "$*" >&2; exit 1; }
say() { printf 'release-local: %s\n' "$*"; }
now() { date +%s; }

commit="" dry_run=0 no_publish=0 skip_verify=0
linux_host="${RELEASE_LINUX_HOST:-}"
linux_dir="${RELEASE_LOCAL_REMOTE_DIR:-/tmp}"
work_dir="${RELEASE_LOCAL_WORK_DIR:-}"
while [ "$#" -gt 0 ]; do
  case "$1" in
    --help | -h) usage; exit 0 ;;
    --dry-run) dry_run=1 ;;
    --no-publish) no_publish=1 ;;
    --skip-verify) skip_verify=1 ;;
    --linux-host)
      [ "$#" -ge 2 ] || die "--linux-host needs a host"
      linux_host=$2; shift ;;
    --linux-host=*) linux_host=${1#*=} ;;
    --linux-dir)
      [ "$#" -ge 2 ] || die "--linux-dir needs a directory"
      linux_dir=$2; shift ;;
    --linux-dir=*) linux_dir=${1#*=} ;;
    --work-dir)
      [ "$#" -ge 2 ] || die "--work-dir needs a directory"
      work_dir=$2; shift ;;
    --work-dir=*) work_dir=${1#*=} ;;
    -*) die "unknown option: $1 (try --help)" ;;
    *)
      [ -z "$commit" ] || die "one commit only (got '$commit' and '$1')"
      commit=$1 ;;
  esac
  shift
done
[ -n "$commit" ] || { usage >&2; die "missing <commit>"; }
# The remote base directory: absolute, no trailing slash (except "/" itself), no single quote or
# newline so it can be single-quoted into the ssh command lines safely; spaces are allowed.
case "$linux_dir" in
  "") die "--linux-dir must not be empty" ;;
  /*) ;;
  *) die "--linux-dir must be an absolute path: $linux_dir" ;;
esac
case "$linux_dir" in
  *"'"* | *'
'*) die "--linux-dir must not contain a single quote or a newline: $linux_dir" ;;
esac
while [ "${linux_dir%/}" != "$linux_dir" ] && [ "$linux_dir" != / ]; do linux_dir=${linux_dir%/}; done

# cargo and rustc: PATH first, then a rustup toolchain directory when the Mac's home has one.
if ! command -v cargo >/dev/null 2>&1 || ! command -v rustc >/dev/null 2>&1; then
  for dir in "$HOME"/.rustup/toolchains/*/bin; do
    if [ -x "$dir/cargo" ] && [ -x "$dir/rustc" ]; then
      PATH="$dir:$PATH"
      break
    fi
  done
  export PATH
fi
command -v cargo >/dev/null 2>&1 || die "cargo not found: put a Rust toolchain on PATH (see --help)"
command -v rustc >/dev/null 2>&1 || die "rustc not found: put a Rust toolchain on PATH (see --help)"
command -v git >/dev/null 2>&1 || die "git not found"
command -v python3 >/dev/null 2>&1 || die "python3 not found"
command -v gh >/dev/null 2>&1 || die "gh not found (needed to locate the repository and publish)"

root=$(git rev-parse --show-toplevel 2>/dev/null) || die "not in a git repository"
case "$work_dir" in
  "") work_dir="$root/build/release-local" ;;
  /*) ;;
  *) work_dir="$(pwd)/$work_dir" ;;
esac
src="$work_dir/src" target_dir="$work_dir/target" dist="$work_dir/dist" pack="$work_dir/pack"
tmp_run_native="$work_dir/.version-native.out" tmp_run_x86="$work_dir/.version-x86_64.out"
version_from_commit() { git -C "$root" show "$1:rust/Cargo.toml" | sed -n 's/^version = "\(.*\)"$/\1/p'; }
targets="aarch64-apple-darwin aarch64-unknown-linux-musl x86_64-apple-darwin x86_64-unknown-linux-musl"
linux_targets_all="x86_64-unknown-linux-musl aarch64-unknown-linux-musl"
rust_version="$(rustc --version | awk '{print $2}')"
jobs="${RELEASE_LOCAL_JOBS:-2}"

# --- preflight: what release.yml's `what is released` checks --------------------------------
printf '%s' "$commit" | grep -Eqx '[0-9a-f]{40}' || die "not the full id of a commit: $commit"
git -C "$root" cat-file -e "$commit^{commit}" 2>/dev/null || die "no such commit: $commit"
say "fetching origin main"
git -C "$root" fetch --quiet origin main || die "git fetch origin main failed"
git -C "$root" merge-base --is-ancestor "$commit" origin/main || die "$commit is not on origin/main"
version="$(version_from_commit "$commit")"
[ -n "$version" ] || die "no version = \"...\" in rust/Cargo.toml at $commit"
tag="v$version"
if [ -n "$(git -C "$root" ls-remote --tags origin "refs/tags/$tag")" ]; then
  die "$tag already exists on origin"
fi
say "commit $commit -> tag $tag (rust/Cargo.toml $version)"
python3 "$root/scripts/check-patch.py" "$commit" cli >/dev/null || die "scripts/check-patch.py $commit cli failed"
say "check-patch: ok"

sha256_of() {
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{ print $1 }'
  elif command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{ print $1 }'
  else
    die "neither shasum nor sha256sum is installed"
  fi
}

# A product already in dist/ is kept when its archive matches the checksum written beside it.
asset_of() { printf 'harness-%s-%s.tar.gz\n' "$tag" "$1"; }
product_valid() {
  asset="$(asset_of "$1")"
  [ -s "$dist/$asset" ] || return 1
  [ -f "$dist/$asset.sha256" ] || return 1
  [ "$(awk '{ print $2 }' "$dist/$asset.sha256")" = "$asset" ] || return 1
  [ "$(sha256_of "$dist/$asset")" = "$(awk '{ print $1 }' "$dist/$asset.sha256")" ] || return 1
}

if [ "$dry_run" = 1 ]; then
  printf 'commit: %s\ntag: %s\nversion: %s\nrust: %s\nlinux host: %s\nlinux dir: %s\nwork dir: %s\ndist: %s\n' \
    "$commit" "$tag" "$version" "$rust_version" "${linux_host:-<unset: --linux-host or RELEASE_LINUX_HOST>}" "$linux_dir" "$work_dir" "$dist"
  echo "targets and products:"
  for t in $targets; do
    asset="$(asset_of "$t")"
    if product_valid "$t"; then
      printf '  %-30s built and valid: %s (%s)\n' "$t" "$dist/$asset" "$(awk '{ print $1 }' "$dist/$asset.sha256")"
    else
      printf '  %-30s not built yet: %s\n' "$t" "$asset"
    fi
  done
  if [ "$skip_verify" = 1 ]; then
    echo "would run (skipped by --skip-verify): cargo test --manifest-path <checkout>/rust/Cargo.toml --locked --test distribution"
  else
    echo "would run: cargo test --manifest-path <clean checkout>/rust/Cargo.toml --locked --test distribution"
  fi
  echo "would build the missing products and pack dist/SHA256SUMS; then (unless --no-publish) create the release commit, push $tag and create the GitHub release."
  echo "dry run: nothing built, nothing published"
  exit 0
fi

[ -n "$linux_host" ] || die "no Linux host: pass --linux-host <ssh-host> or set RELEASE_LINUX_HOST (see --help)"

# Single-quote a word for a remote shell: spaces stay in one word, `$` and globs stay literal.
sq() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }

# --- clean checkout ---------------------------------------------------------------------------
if [ -e "$src/.git" ]; then
  if [ "$(git -C "$src" rev-parse HEAD 2>/dev/null || true)" != "$commit" ]; then
    git -C "$root" worktree remove --force "$src" >/dev/null 2>&1 || rm -rf "$src"
  fi
fi
if [ ! -e "$src/.git" ]; then
  mkdir -p "$work_dir"
  rm -rf "$src"
  git -C "$root" worktree add --quiet --detach "$src" "$commit" || die "git worktree add failed for $commit"
fi
remote=""
cleanup() {
  code=$?
  trap - EXIT HUP INT TERM
  if [ -n "$remote" ]; then
    ssh -o BatchMode=yes "$linux_host" "rm -rf -- $(sq "$remote")" >/dev/null 2>&1 ||
      printf 'release-local: warning: could not remove %s on %s\n' "$remote" "$linux_host" >&2
  fi
  if [ -e "$src/.git" ]; then
    git -C "$root" worktree remove --force "$src" >/dev/null 2>&1 || rm -rf "$src"
  fi
  exit "$code"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
git -C "$root" worktree prune >/dev/null 2>&1 || true
say "clean checkout of $commit at $src"

if [ "$skip_verify" = 0 ]; then
  say "cargo test --manifest-path <checkout>/rust/Cargo.toml --locked --test distribution"
  started=$(now)
  ( cd "$src/rust" && CARGO_TARGET_DIR="$target_dir" cargo test --quiet --locked --test distribution ) ||
    die "the distribution test failed for $commit"
  say "distribution test: ok ($(($(now) - started))s)"
fi

mkdir -p "$dist" "$pack"
# The work dir may have been used for another version: drop products that are not this tag's, so
# SHA256SUMS and the release assets are exactly the four products of this commit.
for old in "$dist"/harness-v*-*.tar.gz "$dist"/harness-v*-*.tar.gz.sha256; do
  [ -e "$old" ] || continue
  case "$(basename "$old")" in
    "harness-$tag-"*) ;;
    *) rm -f "$old"; say "removed stale $(basename "$old") from $dist" ;;
  esac
done

# Pack exactly as release.yml's Pack step: harness at the archive root, checksum naming the asset.
pack_binary() {
  target=$1 binary=$2
  asset="$(asset_of "$target")"
  rm -rf "$pack/$target"
  mkdir -p "$pack/$target"
  cp "$binary" "$pack/$target/harness"
  tar -czf "$dist/$asset" -C "$pack/$target" harness
  printf '%s  %s\n' "$(sha256_of "$dist/$asset")" "$asset" > "$dist/$asset.sha256"
  cat "$dist/$asset.sha256"
}

# --- macOS targets ----------------------------------------------------------------------------
build_mac() {
  target=$1
  asset="$(asset_of "$target")"
  if product_valid "$target"; then
    say "$target: kept existing $dist/$asset ($(awk '{ print $1 }' "$dist/$asset.sha256"))"
    return 0
  fi
  started=$(now)
  say "$target: cargo build --release --locked --target $target"
  if [ "$target" = x86_64-apple-darwin ]; then
    sysroot="$(rustc --print sysroot)"
    if [ ! -d "$sysroot/lib/rustlib/x86_64-apple-darwin/lib" ]; then
      # No rustup on this Mac: take the x86_64 standard library for this rustc's exact version
      # into the work directory and point a wrapper rustc at a temporary sysroot. ~/.rustup is
      # never written.
      std="$work_dir/rust-std"
      if [ "$(cat "$work_dir/sysroot.version" 2>/dev/null || true)" != "$rust_version" ] ||
        [ ! -x "$work_dir/rustc-x86_64" ] || [ ! -d "$work_dir/sysroot/lib/rustlib/x86_64-apple-darwin/lib" ]; then
        mkdir -p "$std"
        url="https://static.rust-lang.org/dist/rust-std-$rust_version-x86_64-apple-darwin.tar.gz"
        say "-- x86_64-apple-darwin rust-std missing in $sysroot; downloading $url"
        curl -fsSL "$url" -o "$std/rust-std.tar.gz" || die "could not download $url"
        curl -fsSL "$url.sha256" -o "$std/rust-std.tar.gz.sha256" || die "could not download $url.sha256"
        want_sum="$(awk '{ print $1 }' "$std/rust-std.tar.gz.sha256")"
        got_sum="$(sha256_of "$std/rust-std.tar.gz")"
        [ "$want_sum" = "$got_sum" ] || die "rust-std checksum mismatch: $got_sum, expected $want_sum"
        rm -rf "$std/unpacked"
        mkdir -p "$std/unpacked"
        tar -xzf "$std/rust-std.tar.gz" -C "$std/unpacked"
        std_dir="$(find "$std/unpacked" -type d -path '*/lib/rustlib/x86_64-apple-darwin' | head -n 1)"
        [ -n "$std_dir" ] || die "unexpected layout in rust-std-$rust_version-x86_64-apple-darwin.tar.gz"
        rm -rf "$work_dir/sysroot"
        mkdir -p "$work_dir/sysroot/bin" "$work_dir/sysroot/lib/rustlib"
        for sub in bin etc libexec share; do
          [ -d "$sysroot/$sub" ] || continue
          for entry in "$sysroot/$sub"/*; do
            [ -e "$entry" ] && ln -s "$entry" "$work_dir/sysroot/$sub/$(basename "$entry")"
          done
        done
        for entry in "$sysroot"/lib/*.dylib; do
          [ -e "$entry" ] && ln -s "$entry" "$work_dir/sysroot/lib/$(basename "$entry")"
        done
        for entry in "$sysroot"/lib/rustlib/*; do
          [ "$(basename "$entry")" = x86_64-apple-darwin ] && continue
          ln -s "$entry" "$work_dir/sysroot/lib/rustlib/$(basename "$entry")"
        done
        cp -R "$std_dir" "$work_dir/sysroot/lib/rustlib/x86_64-apple-darwin"
        {
          printf '#!/bin/sh\nexec "%s/bin/rustc" --sysroot "%s" "$@"\n' "$sysroot" "$work_dir/sysroot"
        } > "$work_dir/rustc-x86_64"
        chmod +x "$work_dir/rustc-x86_64"
        printf '%s\n' "$rust_version" > "$work_dir/sysroot.version"
      fi
      say "$target: using temporary sysroot $work_dir/sysroot (real $sysroot untouched)"
      ( cd "$src/rust" && CARGO_TARGET_DIR="$target_dir" RUSTC="$work_dir/rustc-x86_64" \
          cargo build --release --locked --target "$target" ) || die "cargo build failed for $target"
    else
      ( cd "$src/rust" && CARGO_TARGET_DIR="$target_dir" \
          cargo build --release --locked --target "$target" ) || die "cargo build failed for $target"
    fi
  else
    ( cd "$src/rust" && CARGO_TARGET_DIR="$target_dir" \
        cargo build --release --locked --target "$target" ) || die "cargo build failed for $target"
  fi
  binary="$target_dir/$target/release/harness"
  [ -f "$binary" ] || die "no binary was built at $binary"
  case "$target" in
    aarch64-apple-darwin) want_arch=arm64 ;;
    x86_64-apple-darwin) want_arch=x86_64 ;;
  esac
  got_arch="$(lipo -archs "$binary")"
  [ "$got_arch" = "$want_arch" ] || die "$target: lipo -archs says '$got_arch', expected '$want_arch'"
  if ! codesign --verify --strict --verbose=2 "$binary" >/dev/null 2>&1; then
    say "$target: not signed by the linker; signing ad hoc"
    codesign --force --sign - "$binary" >/dev/null 2>&1 || die "$target: codesign --sign - failed"
  fi
  codesign --verify --strict --verbose=2 "$binary" >&2 || die "$target: codesign --verify failed"
  home="$work_dir/home-$target"
  rm -rf "$home"
  mkdir -p "$home"
  started_run=$(now)
  if [ "$target" = x86_64-apple-darwin ]; then
    run_out="$tmp_run_x86"
    HARNESS_HOME="$home" arch -x86_64 "$binary" version > "$run_out" 2>&1 || {
      cat "$run_out" >&2; die "$target: binary did not start under Rosetta (arch -x86_64)"; }
  else
    run_out="$tmp_run_native"
    HARNESS_HOME="$home" "$binary" version > "$run_out" 2>&1 || {
      cat "$run_out" >&2; die "$target: binary did not start"; }
  fi
  out="$(cat "$run_out")"
  rm -f "$run_out"
  [ "$out" = "harness $version" ] || die "$target: binary prints '$out', expected 'harness $version'"
  rm -rf "$home"
  say "$target: $out; lipo -archs: $got_arch; codesign: valid; started in $(($(now) - started_run))s"
  pack_binary "$target" "$binary"
  say "$target: built and packed in $(($(now) - started))s"
}

build_mac aarch64-apple-darwin
build_mac x86_64-apple-darwin

# --- Linux targets, on the ssh host ---------------------------------------------------------
missing_linux=""
for t in $linux_targets_all; do
  if product_valid "$t"; then
    say "$t: kept existing $dist/$(asset_of "$t") ($(awk '{ print $1 }' "$dist/$(asset_of "$t").sha256"))"
  else
    missing_linux="$missing_linux $t"
  fi
done
if [ -n "$missing_linux" ]; then
  started=$(now)
  say "Linux host $linux_host: ssh check ($linux_dir)"
  ssh_err="$work_dir/.remote-ssh.err"
  remote_tpl="$linux_dir/release-local.XXXXXX"
  [ "$linux_dir" != / ] || remote_tpl="/release-local.XXXXXX"
  if ! remote="$(ssh -o BatchMode=yes "$linux_host" "mkdir -p $(sq "$linux_dir") && mktemp -d $(sq "$remote_tpl")" 2> "$ssh_err")"; then
    remote=""
    cat "$ssh_err" >&2
    die "cannot ssh to $linux_host or create a temp dir under $linux_dir there (passwordless key expected; check --linux-dir)"
  fi
  rm -f "$ssh_err"
  # The path the host printed must be one mktemp made under the base: <base>/release-local.XXXXXX.
  expect_prefix="$linux_dir/"
  [ "$linux_dir" != / ] || expect_prefix="/"
  case "$remote" in
    "$expect_prefix"release-local.??????) ;;
    *) remote=""; die "unexpected remote temp dir from $linux_host (expected under $linux_dir): '$remote'" ;;
  esac
  case "$remote" in
    *"'"* | *'
'*) remote=""; die "unexpected remote temp dir name from $linux_host" ;;
  esac
  say "Linux host $linux_host: $remote"
  # Compressed: a drop in a long connection (a busy laptop's Wi-Fi, a host's ssh timeout) broke
  # the plain 40 MB tar mid-stream on a real run.
  git -C "$root" archive --format=tar.gz "$commit" |
    ssh -o BatchMode=yes -o ServerAliveInterval=10 -o ServerAliveCountMax=6 "$linux_host" \
      "mkdir -p $(sq "$remote/src") && tar -xzf - -C $(sq "$remote/src")" ||
    die "could not copy the source archive to $linux_host"
  ssh -o BatchMode=yes "$linux_host" "cat > $(sq "$remote/release-local-remote.sh")" < "$root/scripts/release-local-remote.sh" ||
    die "could not copy scripts/release-local-remote.sh to $linux_host"
  say "Linux host $linux_host: building$missing_linux"
  # Keepalives: a jump host between this Mac and the build host dropped a plain ssh session that
  # was quiet for about 30 seconds (compiling sends nothing on the wire), killing the build with it.
  # shellcheck disable=SC2086
  ssh -o BatchMode=yes -o ServerAliveInterval=10 -o ServerAliveCountMax=6 "$linux_host" \
    "sh $(sq "$remote/release-local-remote.sh") $(sq "$remote") $(sq "$tag") $(sq "$rust_version") $(sq "$jobs")$missing_linux" ||
    die "the Linux build failed on $linux_host"
  for t in $missing_linux; do
    asset="$(asset_of "$t")"
    part="$dist/.$asset.part"
    ssh -o BatchMode=yes "$linux_host" "cat $(sq "$remote/dist/$asset")" > "$part" ||
      { rm -f "$part"; die "$linux_host did not produce $asset"; }
    mv "$part" "$dist/$asset"
    ssh -o BatchMode=yes "$linux_host" "cat $(sq "$remote/dist/$asset.sha256")" > "$dist/$asset.sha256" ||
      die "$linux_host did not produce $asset.sha256"
    [ "$(awk '{ print $2 }' "$dist/$asset.sha256")" = "$asset" ] ||
      die "$asset.sha256 does not name $asset"
    [ "$(sha256_of "$dist/$asset")" = "$(awk '{ print $1 }' "$dist/$asset.sha256")" ] ||
      die "$asset does not match the checksum $linux_host reported"
    say "$t: fetched and verified $asset ($(awk '{ print $1 }' "$dist/$asset.sha256"))"
  done
  say "Linux host $linux_host: built and fetched in $(($(now) - started))s"
fi

# --- checksums --------------------------------------------------------------------------------
for t in $targets; do
  product_valid "$t" || die "missing or invalid product for $t in $dist"
done
( LC_ALL=C; for t in $targets; do cat "$dist/$(asset_of "$t").sha256"; done ) > "$dist/SHA256SUMS"
[ "$(wc -l < "$dist/SHA256SUMS" | tr -d ' ')" = 4 ] || die "SHA256SUMS has $(wc -l < "$dist/SHA256SUMS") lines, expected 4"
while read -r sum name; do
  [ "$(sha256_of "$dist/$name")" = "$sum" ] || die "SHA256SUMS: $name does not match $sum"
done < "$dist/SHA256SUMS"
say "dist ready at $dist:"
cat "$dist/SHA256SUMS"

if [ "$no_publish" = 1 ]; then
  say "--no-publish: stopping before the release commit, tag push and GitHub release"
  exit 0
fi

# --- publish ----------------------------------------------------------------------------------
repo="${GH_REPO:-$(gh repo view --json nameWithOwner -q .nameWithOwner 2>/dev/null || true)}"
[ -n "$repo" ] || die "cannot tell the GitHub repository: set GH_REPO=owner/repo"
release="$(sh "$root/scripts/release-tag.sh" "$commit")" || die "could not create the release commit"
say "release commit $release (parent $commit, tree from scripts/orca-release-tree.sh)"
git -C "$root" push origin "$release:refs/tags/$tag" || die "git push of $tag failed"
say "pushed tag $tag -> $release"

# Pushing the tag with the maintainer's credentials starts the Release workflow on that tag. The
# release it would build is created here, so cancel that run rather than spend runners on it (the
# workflow's source job also skips a tag whose release already exists).
cancel_triggered_runs() {
  ids="$(gh run list --repo "$repo" --branch "$tag" --event push --workflow Release \
    --json databaseId,status --jq '.[] | select(.status != "completed") | .databaseId' 2>/dev/null || true)"
  for id in $ids; do
    if gh run cancel "$id" --repo "$repo" >/dev/null 2>&1; then
      say "cancelled Release run $id started by the tag push"
    fi
  done
}
wait_secs="${RELEASE_LOCAL_RUN_WAIT:-4}"
[ "$wait_secs" = 0 ] || sleep "$wait_secs"
cancel_triggered_runs

( cd "$work_dir" && TAG="$tag" GH_REPO="$repo" sh "$root/scripts/release-publish.sh" ) ||
  die "gh release create failed for $tag (the tag $tag is pushed; finish with scripts/release-publish.sh)"
say "published release harness $tag for $repo"
cancel_triggered_runs
say "done: https://github.com/$repo/releases/tag/$tag"
