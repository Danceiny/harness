#!/bin/sh
# harness installer — https://github.com/Danceiny/harness
# What it does and its options are in usage(), which is also what --help prints.
set -eu

# A heredoc rather than this file's own comments: `curl ... | sh -s -- --help` has no file to read them from.
usage() {
  cat <<'EOF'
harness installer — https://github.com/Danceiny/harness

  curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh
  ./install.sh                                   # from a checkout: builds the binary with cargo
  curl -fsSL .../install.sh | sh -s -- --source  # clone and build (needs the Rust toolchain)

It puts the binary in one place, links the `harness` command, creates this machine's
engineer, wires the agent tools (the ones it finds, or the ones named), and runs
`harness doctor`. It asks nothing: it runs the same from a terminal, from a pipe and from
an agent's shell. A release it installs then
keeps itself current while it is used (HARNESS_UPDATE=off, or `[update] auto = false` in
engineer.toml, stops that). Everything it does can be undone with `install.sh --uninstall`. A copy of this
script is kept beside the binary whenever there is one to keep; when there is not, it says so.

Where the binary comes from:
  a release    macOS (Apple Silicon, Intel) and Linux (x86_64, arm64): downloaded, and its
               checksum verified. The default when the script is piped into a shell.
  the source   with the Rust toolchain (1.85 or later): from a checkout, with --source, or
               on a machine that has no release.

Options (each can also be set through the environment variable named next to it):
  --if-missing      keep an existing install, including one started by another terminal
  --version VER     a release tag, or `latest`                 HARNESS_VERSION     (latest)
  --source          build from source instead of downloading    HARNESS_INSTALL=source
  --release         download a release even from a checkout        HARNESS_INSTALL=release
  --dir DIR         where the binary lives                      HARNESS_INSTALL_DIR (~/.local/share/harness)
  --bin DIR         where the command is linked                 HARNESS_BIN_DIR     (~/.local/bin)
  --repo URL        where releases and source come from         HARNESS_REPO  (https://github.com/Danceiny/harness)
  --url URL         where release assets are: <url>/<tag>/<asset>   HARNESS_RELEASE_URL (<repo>/releases/download)
  --ref REF         branch or tag to build from                 HARNESS_REF         (main)
  --in-place        use this checkout's target/release/harness where it is; copy nothing
  --name NAME       engineer identity, passed to `harness setup`
  --role ROLE       e.g. "backend engineer", "SRE", "data engineer"
  --focus LIST      e.g. "go,payments,postgres"
  --language LANG   language for reports to people, e.g. en, zh-CN
  --no-setup        do not create the engineer
  --agents LIST     wire these agent tools and no others: claude,codex,zcode,...
  --no-integrate    do not wire any agent tool
  --uninstall       take harness back out of the agent tools and remove the command; the
                    installation is found through the .install file it keeps in its directory
                    (keeps the engineer home). It is the human's to do, from a terminal.
  -h, --help        print this

One harness home is one engineer, and one OS user gets one without any setting. A second
engineer under the same OS user needs HARNESS_HOME=<another directory>: when installing,
and in the environment its agent tools are started from. The hooks name no home; they
belong to whichever engineer HARNESS_HOME names where the agent runs.
EOF
}

# The binaries this script starts do not update themselves under it.
HARNESS_UPDATE=off; export HARNESS_UPDATE

REPO="${HARNESS_REPO:-https://github.com/Danceiny/harness}"
URL="${HARNESS_RELEASE_URL:-}"
REF="${HARNESS_REF:-main}"
DIR="${HARNESS_INSTALL_DIR:-$HOME/.local/share/harness}"
BIN="${HARNESS_BIN_DIR:-$HOME/.local/bin}"
VERSION="${HARNESS_VERSION:-latest}"
DIR_SET=0; [ -z "${HARNESS_INSTALL_DIR:-}" ] || DIR_SET=1
BIN_SET=0; [ -z "${HARNESS_BIN_DIR:-}" ] || BIN_SET=1
MODE="${HARNESS_INSTALL:-}"
IN_PLACE=0
SETUP=1
INTEGRATE=1
UNINSTALL=0
IF_MISSING=0
NAME="" ROLE="" FOCUS="" LANGUAGE="" AGENTS=""

say() { printf '%s\n' "$*"; }
step() { printf '==> %s\n' "$*"; }
die() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }

need_value() { [ "$#" -ge 2 ] || die "$1 needs a value"; }

while [ "$#" -gt 0 ]; do
  case "$1" in
    --if-missing) IF_MISSING=1; shift ;;
    --version) need_value "$@"; VERSION="$2"; shift 2 ;;
    --source) MODE=source; shift ;;
    --release) MODE=release; shift ;;
    --dir) need_value "$@"; DIR="$2"; DIR_SET=1; shift 2 ;;
    --bin) need_value "$@"; BIN="$2"; BIN_SET=1; shift 2 ;;
    --repo) need_value "$@"; REPO="$2"; shift 2 ;;
    --url) need_value "$@"; URL="$2"; shift 2 ;;
    --ref) need_value "$@"; REF="$2"; shift 2 ;;
    --in-place) IN_PLACE=1; shift ;;
    --name) need_value "$@"; NAME="$2"; shift 2 ;;
    --role) need_value "$@"; ROLE="$2"; shift 2 ;;
    --focus) need_value "$@"; FOCUS="$2"; shift 2 ;;
    --language) need_value "$@"; LANGUAGE="$2"; shift 2 ;;
    --no-setup) SETUP=0; shift ;;
    --agents) need_value "$@"; AGENTS="$2"; INTEGRATE=1; shift 2 ;;
    --no-integrate) INTEGRATE=0; shift ;;
    --uninstall) UNINSTALL=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "unknown option: $1 (see --help)" ;;
  esac
done
case "$MODE" in ""|source|release) ;; *) die "HARNESS_INSTALL names a way to get the binary: source or release" ;; esac
# Names, not options: they are handed to `harness integrate` as words.
names="$AGENTS"
while [ -n "$names" ]; do
  name="${names%%,*}"
  [ "$name" != "$names" ] && names="${names#*,}" || names=""
  case "$name" in
    ""|-*|*[!a-z0-9_-]*) die "--agents takes a comma-separated list of tool names, not: $AGENTS" ;;
  esac
done

case "$DIR" in /*) ;; *) DIR="$(pwd)/$DIR" ;; esac
case "$BIN" in /*) ;; *) BIN="$(pwd)/$BIN" ;; esac

# --- where this script runs from: a checkout, an installation, or a pipe ----------------------
# SELF: a directory holding this script that is a checkout (it can build) or an installation (it
# keeps a receipt); CHECKOUT says which. SCRIPT: this script as a file, when it was read from one.
SELF=""
CHECKOUT=0
SCRIPT=""
case "$0" in
  */*) self_dir="$(dirname "$0")" ;;
  install.sh) self_dir="." ;;   # `sh install.sh` from inside the checkout
  *) self_dir="" ;;             # piped into a shell: $0 is the shell itself
esac
if [ -n "$self_dir" ] && [ -f "$self_dir/install.sh" ]; then
  SCRIPT="$self_dir/install.sh"
  if [ -f "$self_dir/rust/Cargo.toml" ]; then SELF="$(cd "$self_dir" && pwd -P)"; CHECKOUT=1
  elif [ -f "$self_dir/.install" ]; then SELF="$(cd "$self_dir" && pwd -P)"
  fi
fi

# What an installation remembers about itself, in its own directory: the version it installed,
# where the binary came from, and where the command went.
recorded() {  # recorded KEY DIR
  [ -f "$2/.install" ] || return 0
  sed -n "s/^$1=//p" "$2/.install" | sed -n '1p'
}

# Where cargo puts what it builds in SRC (a checkout can send it elsewhere with
# `target-dir`); the usual place when cargo cannot be asked.
target_dir() {  # target_dir SRC
  found="$(cd "$1/rust" 2>/dev/null && cargo metadata --format-version 1 --no-deps 2>/dev/null |
    sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p' | sed -n '1p')"
  case "$found" in
    *[\\]*) ;;   # an escaped path: not worth reading here
    ?*) echo "$found"; return ;;
  esac
  echo "$1/rust/target"
}

# Whether the link FILE points at BINARY, whichever way each path is spelled (a symlinked
# /tmp, a relative link).
links_to() {  # links_to FILE BINARY
  [ -L "$1" ] || return 1
  target="$(readlink "$1" 2>/dev/null || ls -l "$1" | sed 's/^.* -> //')"
  case "$target" in /*) ;; *) target="$(dirname "$1")/$target" ;; esac
  [ "$(cd "$(dirname "$target")" 2>/dev/null && pwd -P)/$(basename "$target")" = "$(cd "$(dirname "$2")" 2>/dev/null && pwd -P)/$(basename "$2")" ]
}

if [ "$UNINSTALL" -eq 1 ]; then
  # Which installation: the one named; else the one this script was installed beside (or the
  # checkout it built in place); else the default place; else this checkout.
  if [ "$DIR_SET" -eq 0 ]; then
    if [ -n "$SELF" ] && [ -f "$SELF/.install" ]; then DIR="$SELF"
    elif [ ! -f "$DIR/bin/harness" ] && [ -n "$SELF" ]; then DIR="$SELF"
    fi
  fi
  BINARY="$(recorded binary "$DIR")"
  [ -n "$BINARY" ] || BINARY="$DIR/bin/harness"
  [ -x "$BINARY" ] ||
    die "no harness installation at $DIR; pass --dir (and --bin) as you did when installing"
  if [ "$BIN_SET" -eq 0 ]; then
    remembered="$(recorded bin "$DIR")"
    [ -z "$remembered" ] || BIN="$remembered"
  fi
  step "Taking harness out of the agent tools"
  status=0
  "$BINARY" integrate --remove || status=$?
  # 4: harness refused — this is an agent's shell, and taking harness out is the human's to do.
  [ "$status" -ne 4 ] || die "nothing was removed: run this from your own terminal"
  [ "$status" -eq 0 ] || die "not every file could be restored; what is left is named above"
  if links_to "$BIN/harness" "$BINARY"; then
    rm -f "$BIN/harness"
    say "Removed $BIN/harness."
  elif [ -e "$BIN/harness" ] || [ -L "$BIN/harness" ]; then
    say "Left $BIN/harness alone: it does not start the harness in $DIR."
  else
    say "No harness command at $BIN/harness (if it was installed with --bin, pass the same --bin)."
  fi
  if [ "$(recorded source "$DIR")" = in-place ]; then
    rm -f "$DIR/.install"
    say "Kept: the binary built here ($BINARY) and the engineer home (${HARNESS_HOME:-$HOME/.harness})."
  else
    # Only what this installer put there, and what updates left beside it.
    rm -f "$DIR/bin/harness" "$DIR/.install" "$DIR/install.sh"
    rm -f "$DIR/bin/harness.previous" "$DIR/update.json" "$DIR/update.lock" "$DIR/.update-check"
    rm -rf "$DIR/.update"
    rmdir "$DIR/bin" "$DIR" 2>/dev/null || true
    say "Removed $BINARY. Kept: the engineer home (${HARNESS_HOME:-$HOME/.harness}); delete it yourself if you mean to."
  fi
  exit 0
fi

# --- where the binary comes from --------------------------------------------------------------
# A checkout builds; a pipe downloads a release unless it is told to build.
if [ -z "$MODE" ]; then
  if [ "$CHECKOUT" -eq 1 ]; then MODE=source; else MODE=release; fi
fi
[ "$IN_PLACE" -eq 0 ] || [ "$MODE" = source ] || die "--in-place builds from a checkout: it cannot hold a downloaded release"
[ "$IN_PLACE" -eq 0 ] || [ "$CHECKOUT" -eq 1 ] || die "--in-place only works when install.sh is run from a checkout"

WORK="$(mktemp -d "${TMPDIR:-/tmp}/harness-install.XXXXXX")" || die "cannot make a scratch directory"
LOCK=""
cleanup() {
  rm -rf "$WORK"
  if [ -n "$LOCK" ]; then rmdir "$LOCK" 2>/dev/null || :; fi
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

# Orca may deliver a delayed open after the caller has timed out. Serialize
# the download, link and setup across terminals and across worker restarts.
mkdir -p "$BIN"
if ! mkdir "$BIN/.harness-install.lock" 2>/dev/null; then
  [ -d "$BIN/.harness-install.lock" ] || die "cannot create the installation lock in $BIN"
  say "Another Harness installation may be running. Check its terminal first."
  say "Only if it was interrupted and has stopped, remove the empty lock with rmdir \"$BIN/.harness-install.lock\"."
  [ "$IF_MISSING" -eq 1 ] && exit 0
  exit 1
fi
LOCK="$BIN/.harness-install.lock"
if [ "$IF_MISSING" -eq 1 ] && { command -v harness >/dev/null 2>&1 || [ -e "$BIN/harness" ] || [ -e "$DIR/.install" ]; }; then
  say "Existing Harness kept. Choose Check installation to inspect it."
  exit 0
fi
HARNESS="$WORK/harness"

fetch() {  # fetch URL DEST
  if command -v curl >/dev/null 2>&1; then
    # Some curl versions exit zero after a failed file:// transfer with --retry.
    curl -fsSL --retry 3 --retry-delay 2 "$1" -o "$2" && [ -s "$2" ] && return 0
  elif command -v wget >/dev/null 2>&1; then wget -q "$1" -O "$2" && return 0
  else die "curl or wget is required to download a release (or build it: --source)"
  fi
  die "could not download $1 (no release there yet? build from source: --source)"
}

sha256() {  # sha256 FILE
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then shasum -a 256 "$1" | cut -d' ' -f1
  elif command -v sha256 >/dev/null 2>&1; then sha256 -q "$1"
  elif command -v openssl >/dev/null 2>&1; then openssl dgst -sha256 "$1" | sed 's/^.* //'
  else die "no sha256 tool found (sha256sum, shasum, sha256, openssl): a release is not installed unverified"
  fi
}

# Whether DIR holds a cargo that runs and is new enough. A rustup proxy with no default toolchain is
# there and does not run. CARGO_SEEN keeps the first one passed over, for the message. It is asked where
# the build runs (a clone goes under WORK): a version file where the caller stands is not about this build.
CARGO_SEEN=""
cargo_in() {  # cargo_in DIR
  case "$1" in /*) ;; *) return 1 ;; esac   # the build runs in another directory
  [ -x "$1/cargo" ] || return 1
  build_dir="$WORK"; [ "$CHECKOUT" -eq 0 ] || build_dir="$SELF/rust"
  if ! cargo_version="$(cd "$build_dir" && "$1/cargo" --version 2>/dev/null)"; then
    [ -n "$CARGO_SEEN" ] || CARGO_SEEN="only one that does not run ($1/cargo; with rustup, try \`rustup default stable\`)"
    return 1
  fi
  cargo_version="${cargo_version#cargo }"; cargo_version="${cargo_version%% *}"
  cargo_minor="${cargo_version#*.}"; cargo_minor="${cargo_minor%%.*}"
  case "${cargo_version%%.*}:$cargo_minor" in *[!0-9:]*|:*|*:) return 1 ;; esac
  [ "${cargo_version%%.*}" -eq 1 ] && [ "$cargo_minor" -lt 85 ] || return 0
  [ -n "$CARGO_SEEN" ] || CARGO_SEEN="only $cargo_version ($1/cargo)"
  return 1
}

# Puts a usable cargo on PATH. Rust is often installed and not on it: a shell opened before rustup
# ran, Homebrew's rustup (which links no cargo), a toolchain with no proxies beside it.
find_cargo() {
  on_path="$(command -v cargo 2>/dev/null)" && cargo_in "$(dirname "$on_path")" && return 0
  rustup_home="${RUSTUP_HOME:-$HOME/.rustup}"
  default="$(sed -n 's/^default_toolchain = "\(.*\)"$/\1/p' "$rustup_home/settings.toml" 2>/dev/null)" || default=""
  set -- "${CARGO_HOME:-$HOME/.cargo}/bin" "$HOME/.cargo/bin"
  if [ -n "${HOMEBREW_PREFIX:-}" ]; then set -- "$@" "$HOMEBREW_PREFIX/opt/rustup/bin"
  else set -- "$@" /opt/homebrew/opt/rustup/bin /usr/local/opt/rustup/bin
  fi
  [ -z "$default" ] || set -- "$@" "$rustup_home/toolchains/$default/bin"
  # A pattern that matches nothing stays as it is, and holds no cargo.
  for found in "$@" "$rustup_home"/toolchains/stable*/bin "$rustup_home"/toolchains/*/bin; do
    if cargo_in "$found"; then
      # On PATH, not called by its path: cargo finds the rustc beside it there.
      PATH="$found:$PATH"; export PATH
      say "Using the Rust toolchain in $found"
      return 0
    fi
  done
  return 1
}

case "$MODE" in
  release)
    case "$(uname -s)" in
      Darwin) target_os=apple-darwin ;;
      Linux) target_os=unknown-linux-musl ;;
      *) die "no release for $(uname -s): build from source with --source" ;;
    esac
    case "$(uname -m)" in
      arm64|aarch64) target_arch=aarch64 ;;
      x86_64|amd64) target_arch=x86_64 ;;
      *) die "no release for $(uname -m): build from source with --source" ;;
    esac
    if [ "$VERSION" = latest ]; then
      step "Finding the latest release"
      if command -v curl >/dev/null 2>&1; then
        latest="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$REPO/releases/latest")" ||
          die "could not find a release of $REPO (none yet? build from source: --source)"
      elif command -v wget >/dev/null 2>&1; then
        latest="$(wget -q -S --spider "$REPO/releases/latest" 2>&1 | sed -n 's/^[[:space:]]*Location: //p' | sed 's/\r$//' | tail -n 1)" ||
          die "could not find a release of $REPO (none yet? build from source: --source)"
      else
        die "curl or wget is required (or build from source: --source)"
      fi
      case "$latest" in
        */tag/*) VERSION="${latest##*/tag/}" ;;
        *) die "$REPO has no release yet: build from source with --source" ;;
      esac
    fi
    [ -n "$URL" ] || URL="$REPO/releases/download"
    asset="harness-$VERSION-$target_arch-$target_os.tar.gz"
    step "Downloading $asset"
    fetch "$URL/$VERSION/$asset" "$WORK/$asset"
    fetch "$URL/$VERSION/SHA256SUMS" "$WORK/SHA256SUMS"
    # `<checksum>  <asset>`, or `<checksum> *<asset>`: the checksum on the line that names this asset.
    want="$(awk -v asset="$asset" '$2 == asset || $2 == "*" asset { print $1; exit }' "$WORK/SHA256SUMS")"
    [ -n "$want" ] || die "SHA256SUMS names no $asset: nothing is installed unverified"
    have="$(sha256 "$WORK/$asset")"
    [ "$want" = "$have" ] || die "the checksum of $asset is not the one in SHA256SUMS: nothing is installed"
    tar -xzf "$WORK/$asset" -C "$WORK" harness || die "$asset does not hold the harness binary"
    [ -f "$HARNESS" ] || die "$asset does not hold the harness binary"
    chmod 755 "$HARNESS"
    ;;
  source)
    # A rustup toolchain is found through HOME: its proxies live in ~/.cargo/bin and read ~/.rustup. A shell
    # whose HOME is not the one it was installed for — an agent's, a test's — has neither, so the toolchain's
    # homes are named for it, from the home the user actually has.
    if [ -z "${RUSTUP_HOME:-}" ] && [ ! -d "$HOME/.rustup" ]; then
      installed_home="$(cd "$(eval echo "~$(id -un)" 2>/dev/null)" 2>/dev/null && pwd -P)"
      if [ -n "$installed_home" ] && [ -d "$installed_home/.rustup" ]; then
        RUSTUP_HOME="$installed_home/.rustup"; export RUSTUP_HOME
      fi
    fi
    if [ -z "${CARGO_HOME:-}" ] && [ ! -d "$HOME/.cargo" ]; then
      installed_home="$(cd "$(eval echo "~$(id -un)" 2>/dev/null)" 2>/dev/null && pwd -P)"
      if [ -n "$installed_home" ] && [ -d "$installed_home/.cargo" ]; then
        CARGO_HOME="$installed_home/.cargo"; export CARGO_HOME
      fi
    fi
    find_cargo || die "building from source needs the Rust toolchain (cargo 1.85 or later), and there is ${CARGO_SEEN:-none here}.
  Without Rust: run this again with --release, and without --source or --in-place; it downloads the binary.
  With Rust: install or update it (https://rustup.rs), then run this again."
    command -v git >/dev/null 2>&1 || die "git is required to fetch the source"
    if [ "$CHECKOUT" -eq 1 ]; then
      SRC="$SELF"
      step "Building the binary in $SRC"
    else
      SRC="$WORK/source"
      step "Cloning $REPO ($REF) and building the binary"
      git clone --quiet --depth 1 --branch "$REF" "$REPO" "$SRC" || die "could not clone $REPO at $REF"
    fi
    BUILT="$(target_dir "$SRC")/release/harness"
    (cd "$SRC/rust" && cargo build --release --locked --quiet) ||
      die "could not build the binary (cargo said why above)"
    [ -x "$BUILT" ] || die "the build left no binary at $BUILT"
    ;;
esac
if [ "$MODE" = source ] && [ "$IN_PLACE" -eq 0 ]; then cp "$BUILT" "$HARNESS"; fi

# A copy of this script beside the binary: taking harness out needs no network, and a piped
# script cannot be read twice. Read from a file, it is that file, wherever it was; piped from
# GitHub, it is fetched at the tag that was installed.
if [ ! -f "$SCRIPT" ] && [ -z "$URL" ]; then
  case "$REPO" in
    https://github.com/*/*)
      at="$REF"; [ "$MODE" = release ] && at="$VERSION"
      if curl -fsSL "https://raw.githubusercontent.com/${REPO#https://github.com/}/$at/install.sh" -o "$WORK/install.sh" 2>/dev/null; then
        SCRIPT="$WORK/install.sh"
      fi
      ;;
  esac
fi

# --- the binary ----------------------------------------------------------------------------------
# An installation from before the binary (the Python one) kept the whole checkout here. It is moved
# aside, not overwritten: its own installer takes it out of the agent tools.
if [ "$IN_PLACE" -eq 0 ] && { [ -d "$DIR/.git" ] || [ -f "$DIR/src/harness/__init__.py" ]; }; then
  [ ! -e "$DIR.before-binary" ] || die "$DIR holds harness from before the binary and $DIR.before-binary exists too: remove one of them"
  mv "$DIR" "$DIR.before-binary" || die "cannot move the earlier harness aside"
  say "Moved the harness that was here before the binary to $DIR.before-binary; $DIR.before-binary/install.sh --uninstall takes it out of the agent tools."
fi

if [ "$IN_PLACE" -eq 1 ]; then
  DIR="$SELF"
  BINARY="$BUILT"
  step "Using the binary built in this checkout: $BINARY"
else
  BINARY="$DIR/bin/harness"
  mkdir -p "$DIR/bin"
  staged="$(mktemp "$BINARY.XXXXXXXX")" || die "cannot stage $BINARY"
  if ! (cp "$HARNESS" "$staged" && chmod 755 "$staged" && mv -f "$staged" "$BINARY"); then
    rm -f "$staged"
    die "cannot write $BINARY"
  fi
fi

# --- the command ----------------------------------------------------------------------------------
mkdir -p "$BIN"
if [ -e "$BIN/harness" ] && [ ! -L "$BIN/harness" ]; then
  # A file, not a link. The launcher harness shipped before the binary (it names the interpreter it
  # starts) is replaced; anything else is someone's, and is left alone.
  if head -c 400 "$BIN/harness" 2>/dev/null | grep -q 'HARNESS_PYTHON='; then
    say "Replacing the launcher an earlier harness left at $BIN/harness"
    rm -f "$BIN/harness"
  else
    die "$BIN/harness exists and was not put there by this installer: move it away, or pass another --bin"
  fi
fi
# A link that is right already is not taken away, not even for a moment: a session may be using it.
links_to "$BIN/harness" "$BINARY" || { rm -f "$BIN/harness"; ln -s "$BINARY" "$BIN/harness"; }
INSTALLED="$("$BIN/harness" version)"
step "Linked $BIN/harness ($INSTALLED)"
printf 'version=%s\nsource=%s\nbin=%s\nbinary=%s\n' "${INSTALLED##* }" \
  "$( [ "$IN_PLACE" -eq 1 ] && echo in-place || echo "$MODE" )" "$BIN" "$BINARY" > "$DIR/.install"
if [ "$IN_PLACE" -eq 0 ] && [ -f "$SCRIPT" ] && [ "$(cd "$(dirname "$SCRIPT")" && pwd -P)" != "$(cd "$DIR" && pwd -P)" ]; then
  cp "$SCRIPT" "$DIR/install.sh" && chmod 755 "$DIR/install.sh" || say "Could not keep a copy of install.sh beside the binary: to uninstall, run this script again with --uninstall."
fi
# Piped, with a release from somewhere that is not GitHub, there was no script to keep.
if [ "$IN_PLACE" -eq 0 ] && [ ! -f "$DIR/install.sh" ]; then
  say "No copy of this script beside the binary: to take harness out, run it again with --uninstall."
fi

# --- the engineer ---------------------------------------------------------------------------------
if [ "$SETUP" -eq 1 ]; then
  step "Creating this machine's engineer (one that exists is kept)"
  set -- setup
  [ -z "$NAME" ] || set -- "$@" --name "$NAME"
  [ -z "$ROLE" ] || set -- "$@" --role "$ROLE"
  [ -z "$FOCUS" ] || set -- "$@" --focus "$FOCUS"
  [ -z "$LANGUAGE" ] || set -- "$@" --language "$LANGUAGE"
  "$BIN/harness" "$@"
fi

# --- the agent tools ------------------------------------------------------------------------------
if [ "$INTEGRATE" -eq 1 ]; then
  if [ -n "$AGENTS" ]; then
    step "Wiring the agent tools named: $AGENTS"
    # shellcheck disable=SC2086 # a comma-separated list becomes one word per tool
    "$BIN/harness" integrate $(echo "$AGENTS" | tr ',' ' ') ||
      die "harness is installed, but not every agent tool named was wired: fix what is named above, then run \`harness integrate\`"
  else
    step "Wiring the agent tools found on this machine"
    "$BIN/harness" integrate ||
      die "harness is installed, but not every agent tool was wired: fix what is named above, then run \`harness integrate\`"
  fi
  # What the tools still hold from before. Counted here and read no further: bringing it in is one command,
  # and the person's to run. Nothing to tell, or anything wrong, is no reason to say something or to stop.
  PAST="$("$BIN/harness" session import --dry-run --within 10 2>/dev/null)" || PAST=""
  if [ -n "$PAST" ]; then
    step "Past sessions of these tools"
    say "$PAST"
  fi
fi

step "Checking"
"$BIN/harness" doctor || true

case ":$PATH:" in
  *":$BIN:"*) ;;
  *) say ""; say "Add harness to your PATH:  export PATH=\"$BIN:\$PATH\"" ;;
esac
say ""
say 'In your repository, run `harness init` and then `harness brief`.'
if [ "$INTEGRATE" -eq 1 ]; then
  say 'Restart your agent app and open a fresh session in that repository.'
  say 'New prompts and replies in initialized projects feed private local question memory by default.'
  say 'Local feedback candidates, planning hints, tool audit and snapshot compression also default on.'
  say 'Check active settings in a project with `harness doctor --features`. Pause question capture with `harness distill --off`.'
  say 'Try: "Use Harness to find one missing test. Show me the task ID and what will prove the fix before editing."'
  say 'Next, open another session in the same checkout. Ask what task is open and how to prove it done.'
  say 'Check: run `harness brief` again. You should see the same task ID and Definition of Done.'
  say 'If the task is missing, check the agent tool history and run `harness doctor`.'
fi

if [ "$IF_MISSING" -eq 1 ]; then
  say "$INSTALLED installed. Restart your agent and choose Initialize project in the Harness panel."
fi
