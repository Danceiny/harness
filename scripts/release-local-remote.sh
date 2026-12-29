#!/bin/sh
# Runs on the Linux host reached over ssh by scripts/release-local.sh: builds the Linux targets
# from the archive the local script unpacked in <dir>/src, checks each binary, and packs
# harness-<tag>-<target>.tar.gz and its .sha256 under <dir>/dist, in the format release.yml uses.
# Everything it installs (rustup, cargo) lives under <dir>; the host's home is not touched, and
# the caller removes <dir> when it is done.
#
# Usage: sh release-local-remote.sh <dir> <tag> <rust-version> <jobs> <target>...
set -eu
die() { printf 'release-local-remote: %s\n' "$*" >&2; exit 1; }
[ "$#" -ge 5 ] || die "usage: $0 <dir> <tag> <rust-version> <jobs> <target>..."
dir=$1 tag=$2 rust_version=$3 jobs=$4
shift 4
version=${tag#v}
[ -d "$dir/src/rust" ] || die "no source checkout at $dir/src"
for target in "$@"; do
  case "$target" in
    x86_64-unknown-linux-musl | aarch64-unknown-linux-musl) ;;
    *) die "not a Linux release target: $target" ;;
  esac
done

# The verification run and anything cargo might write stay under <dir>; rustup and cargo get their
# own homes under <dir> only when the host's toolchain is not used.
mkdir -p "$dir/home"

# One release build of the harness crate (opt-level 3, lto=thin, codegen-units=1) took more than
# 4.3 GB in a single rustc before it finished: on Ubuntu 24.04, one job, 2026-12-29, it was
# OOM-killed at 3.17 GB on a host where kernel OOM was global (which also hit a resident service)
# and at 4.33 GB inside a 4.3 GB cgroup cap (which killed only the build). On a host with other
# services a shortfall does not slow the build down: the killer takes rustc or somebody else's
# process. Refuse to start unless about 4 GB plus 1 GB per cargo job is available.
# RELEASE_LOCAL_MIN_MEMORY_MB overrides it, and a test can point RELEASE_LOCAL_MEMINFO at a file
# instead of /proc/meminfo.
need_mb="${RELEASE_LOCAL_MIN_MEMORY_MB:-$((4096 + 1024 * jobs))}"
meminfo="${RELEASE_LOCAL_MEMINFO:-/proc/meminfo}"
if [ -r "$meminfo" ]; then
  avail_mb="$(awk '/^MemAvailable:/ { printf "%d", $2 / 1024 }' "$meminfo" 2>/dev/null || true)"
  if [ -n "$avail_mb" ] && [ "$avail_mb" -lt "$need_mb" ]; then
    die "only ${avail_mb} MB of memory is available on $(uname -n) (MemAvailable), and $jobs cargo job(s) need about ${need_mb} MB: one rustc of the harness crate alone exceeded 4.3 GB before finishing. Nothing was built; free memory, use a larger host, or lower RELEASE_LOCAL_MIN_MEMORY_MB at your own risk"
  fi
fi

machine_of() {
  if command -v readelf >/dev/null 2>&1; then
    readelf -h "$1" | sed -n 's/^ *Machine: *//p'
  elif command -v file >/dev/null 2>&1; then
    file -b "$1"
  else
    die "neither readelf nor file is installed on $(uname -n)"
  fi
}

# musl-gcc links x86_64-unknown-linux-musl; gcc-aarch64-linux-gnu cross-links the arm64 target.
missing=""
command -v musl-gcc >/dev/null 2>&1 || missing="$missing musl-tools"
command -v aarch64-linux-gnu-gcc >/dev/null 2>&1 || missing="$missing gcc-aarch64-linux-gnu"
if [ -n "$missing" ]; then
  echo "release-local-remote: missing packages:$missing" >&2
  sudo -n true 2>/dev/null || die \
    "missing:$missing, and $(id -un)@$(uname -n) has no passwordless sudo: ask an administrator to run: sudo apt-get install -y$missing"
  # Try the existing package lists first: `apt-get update` fails on a host with a third-party
  # repository whose signing key is missing, while the Ubuntu packages are still installable.
  # shellcheck disable=SC2086
  sudo -n apt-get install -y -q $missing || {
    sudo -n apt-get update -q || echo "release-local-remote: apt-get update failed; retrying install" >&2
    # shellcheck disable=SC2086
    sudo -n apt-get install -y -q $missing ||
      die "could not install:$missing on $(uname -n): sudo apt-get install -y$missing failed"
  }
  command -v musl-gcc >/dev/null 2>&1 && command -v aarch64-linux-gnu-gcc >/dev/null 2>&1 ||
    die "installed:$missing on $(uname -n), but musl-gcc or aarch64-linux-gnu-gcc is still not on PATH"
fi

# Use the host's Rust only when it is the same release as the Mac's; otherwise a minimal toolchain
# under $dir, so the host's own installation and services are left alone.
use_host=0
if command -v cargo >/dev/null 2>&1 && command -v rustup >/dev/null 2>&1 &&
  [ "$(cargo --version 2>/dev/null | awk '{print $2}')" = "$rust_version" ]; then
  use_host=1
  for target in "$@"; do
    rustup target list --installed 2>/dev/null | grep -qx "$target" || use_host=0
  done
fi
if [ "$use_host" = 1 ]; then
  echo "release-local-remote: using the host's $(cargo --version) ($(command -v cargo))"
else
  CARGO_HOME="$dir/cargo" RUSTUP_HOME="$dir/rustup" PATH="$dir/cargo/bin:$PATH"
  export CARGO_HOME RUSTUP_HOME PATH
  init="$dir/rustup-init"
  url="https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init"
  echo "release-local-remote: installing rustup $rust_version (minimal) under $dir"
  if command -v curl >/dev/null 2>&1; then
    curl --proto '=https' --tlsv1.2 -fsSL "$url" -o "$init" || die "could not download $url"
  elif command -v wget >/dev/null 2>&1; then
    wget -q "$url" -O "$init" || die "could not download $url"
  else
    die "neither curl nor wget is installed on $(uname -n)"
  fi
  chmod +x "$init"
  "$init" -y --no-modify-path --profile minimal --default-toolchain "$rust_version" || die "rustup-init failed"
  rustup target add "$@" || die "rustup target add failed for: $*"
  mkdir -p "$CARGO_HOME"
  # Same linker setting as .github/workflows/release.yml writes to ~/.cargo/config.toml.
  printf '[target.aarch64-unknown-linux-musl]\nlinker = "aarch64-linux-gnu-gcc"\n' > "$CARGO_HOME/config.toml"
fi
# Present either way; harmless beside the config file.
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=aarch64-linux-gnu-gcc
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER
CARGO_BUILD_JOBS="$jobs"
CARGO_TARGET_DIR="$dir/target"
export CARGO_BUILD_JOBS CARGO_TARGET_DIR

echo "release-local-remote: $(uname -n): $(uname -m), $(nproc 2>/dev/null || echo '?') cpus, $(cargo --version)"
mkdir -p "$dir/dist" "$dir/pack"
for target in "$@"; do
  echo "release-local-remote: cargo build --release --locked --target $target"
  ( cd "$dir/src/rust" && cargo build --release --locked --target "$target" ) ||
    die "cargo build failed for $target"
  bin="$dir/target/$target/release/harness"
  [ -f "$bin" ] || die "no binary was built at $bin"
  machine="$(machine_of "$bin")"
  case "$target" in
    x86_64-unknown-linux-musl)
      printf '%s\n' "$machine" | grep -Eq 'X86-64|x86-64' ||
        die "$target is not an x86-64 ELF: $machine"
      verify_home="$dir/verify-home-$target"
      rm -rf "$verify_home"
      mkdir -p "$verify_home"
      actual="$(HOME="$dir/home" HARNESS_HOME="$verify_home" "$bin" version 2>&1)" ||
        die "$target binary does not start on $(uname -n): $actual"
      [ "$actual" = "harness $version" ] ||
        die "$target binary prints '$actual', expected 'harness $version'"
      echo "release-local-remote: $target version: $actual ($machine)"
      rm -rf "$verify_home"
      ;;
    aarch64-unknown-linux-musl)
      printf '%s\n' "$machine" | grep -Eq 'AArch64|aarch64' ||
        die "$target is not an AArch64 ELF: $machine"
      # Cannot run on an x86-64 host, as in CI; the ELF machine says what it was built for.
      echo "release-local-remote: $target machine: $machine (cannot start on $(uname -m), as in CI)"
      ;;
  esac
  asset="harness-$tag-$target.tar.gz"
  rm -rf "$dir/pack/$target"
  mkdir -p "$dir/pack/$target"
  cp "$bin" "$dir/pack/$target/harness"
  tar -czf "$dir/dist/$asset" -C "$dir/pack/$target" harness
  ( cd "$dir/dist" && sum=$(sha256sum "$asset" | awk '{ print $1 }') &&
    printf '%s  %s\n' "$sum" "$asset" > "$asset.sha256" )
  cat "$dir/dist/$asset.sha256"
done
