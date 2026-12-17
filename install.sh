#!/bin/sh
# harness installer — https://github.com/Danceiny/harness
#
#   curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh
#   ./install.sh                      # from a checkout (a clone, or a submodule)
#
# It puts the code in one place, links the `harness` command, creates this
# machine's engineer, wires the agent tools it finds, and runs `harness doctor`.
# Everything it does can be undone with `install.sh --uninstall`.
#
# Options (each also as an environment variable):
#   --dir DIR         where the code lives            HARNESS_INSTALL_DIR  (~/.local/share/harness)
#   --bin DIR         where the command is linked     HARNESS_BIN_DIR      (~/.local/bin)
#   --repo URL        where to clone from             HARNESS_REPO
#   --ref REF         branch or tag                   HARNESS_REF          (main)
#   --in-place        use this checkout where it is; copy nothing
#   --name NAME       engineer identity, passed to `harness setup`
#   --role ROLE         e.g. "backend engineer", "SRE", "data engineer"
#   --focus LIST        e.g. "go,payments,postgres"
#   --language LANG     language for reports to people, e.g. en, zh-CN
#   --no-setup        do not create the engineer
#   --no-integrate    do not wire the agent tools
#   --uninstall       take harness back out (keeps the engineer home and the code)
#   -h, --help
#
# One harness home is one engineer. For a second engineer on the same machine,
# run with HARNESS_HOME=<another directory>.
set -eu

REPO="${HARNESS_REPO:-https://github.com/Danceiny/harness.git}"
REF="${HARNESS_REF:-main}"
DIR="${HARNESS_INSTALL_DIR:-$HOME/.local/share/harness}"
BIN="${HARNESS_BIN_DIR:-$HOME/.local/bin}"
IN_PLACE=0
SETUP=1
INTEGRATE=1
UNINSTALL=0
NAME="" ROLE="" FOCUS="" LANGUAGE=""

say() { printf '%s\n' "$*"; }
step() { printf '==> %s\n' "$*"; }
die() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }

need_value() { [ "$#" -ge 2 ] || die "$1 needs a value"; }

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dir) need_value "$@"; DIR="$2"; shift 2 ;;
    --bin) need_value "$@"; BIN="$2"; shift 2 ;;
    --repo) need_value "$@"; REPO="$2"; shift 2 ;;
    --ref) need_value "$@"; REF="$2"; shift 2 ;;
    --name) need_value "$@"; NAME="$2"; shift 2 ;;
    --role) need_value "$@"; ROLE="$2"; shift 2 ;;
    --focus) need_value "$@"; FOCUS="$2"; shift 2 ;;
    --language) need_value "$@"; LANGUAGE="$2"; shift 2 ;;
    --in-place) IN_PLACE=1; shift ;;
    --no-setup) SETUP=0; shift ;;
    --no-integrate) INTEGRATE=0; shift ;;
    --uninstall) UNINSTALL=1; shift ;;
    -h|--help) sed -n '2,27p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown option: $1 (see --help)" ;;
  esac
done

# --- where this script runs from: a checkout, or a pipe ----------------------------------------
SELF=""
case "$0" in
  */*) if [ -f "$(dirname "$0")/src/harness/__init__.py" ]; then SELF="$(cd "$(dirname "$0")" && pwd -P)"; fi ;;
esac

if [ "$UNINSTALL" -eq 1 ]; then
  if [ -x "$BIN/harness" ]; then
    step "Taking harness out of the agent tools"
    "$BIN/harness" integrate --remove || true
    rm -f "$BIN/harness"
    say "Removed $BIN/harness."
  else
    say "No harness command at $BIN/harness."
  fi
  say "Kept: the engineer home (${HARNESS_HOME:-$HOME/.harness}) and the code ($DIR). Delete them yourself if you mean to."
  exit 0
fi

# --- prerequisites ------------------------------------------------------------------------------
command -v git >/dev/null 2>&1 || die "git is required"

PYTHON=""
for candidate in ${HARNESS_PYTHON:-} python3 python3.13 python3.12 python3.11 python3.10 python3.9 python; do
  if command -v "$candidate" >/dev/null 2>&1 &&
     "$candidate" -c 'import sys; sys.exit(0 if sys.version_info >= (3, 9) else 1)' >/dev/null 2>&1; then
    PYTHON="$(command -v "$candidate")"
    break
  fi
done
[ -n "$PYTHON" ] || die "Python 3.9 or newer is required (set HARNESS_PYTHON to one)"

# --- the code -------------------------------------------------------------------------------------
if [ "$IN_PLACE" -eq 1 ]; then
  [ -n "$SELF" ] || die "--in-place only works when install.sh is run from a checkout"
  DIR="$SELF"
  step "Using this checkout in place: $DIR"
elif [ -d "$DIR/.git" ]; then
  step "Updating $DIR"
  if [ -n "$SELF" ] && [ "$SELF" != "$(cd "$DIR" && pwd -P)" ]; then
    git -C "$DIR" fetch --quiet "$SELF" HEAD
    git -C "$DIR" merge --quiet --ff-only FETCH_HEAD || die "$DIR has diverged from this checkout; update it by hand"
  else
    git -C "$DIR" pull --quiet --ff-only || die "could not update $DIR; update it by hand"
  fi
elif [ -e "$DIR" ] && [ -n "$(ls -A "$DIR" 2>/dev/null)" ]; then
  die "$DIR exists and is not a harness checkout"
else
  mkdir -p "$(dirname "$DIR")"
  if [ -n "$SELF" ]; then
    step "Copying this checkout to $DIR"
    git clone --quiet "$SELF" "$DIR"
    origin="$(git -C "$SELF" config --get remote.origin.url 2>/dev/null || true)"
    if [ -n "$origin" ]; then git -C "$DIR" remote set-url origin "$origin"; fi
  else
    step "Cloning $REPO ($REF) to $DIR"
    git clone --quiet --branch "$REF" "$REPO" "$DIR"
  fi
fi
[ -f "$DIR/bin/harness" ] || die "$DIR does not look like harness (no bin/harness)"

# --- the command ----------------------------------------------------------------------------------
mkdir -p "$BIN"
rm -f "$BIN/harness"
if [ "$(command -v python3 2>/dev/null || true)" = "$PYTHON" ]; then
  ln -s "$DIR/bin/harness" "$BIN/harness"
else
  # `python3` on PATH is missing or too old: pin the interpreter that works.
  printf '#!/bin/sh\nHARNESS_PYTHON=%s exec %s %s "$@"\n' "'$PYTHON'" "'$PYTHON'" "'$DIR/bin/harness'" > "$BIN/harness"
  chmod +x "$BIN/harness"
fi
step "Linked $BIN/harness ($("$BIN/harness" version))"

# --- the engineer ---------------------------------------------------------------------------------
HOME_DIR="${HARNESS_HOME:-$HOME/.harness}"
if [ "$SETUP" -eq 1 ]; then
  if [ -f "$HOME_DIR/engineer.toml" ]; then
    step "Engineer already exists at $HOME_DIR"
  else
    step "Creating the engineer at $HOME_DIR"
    set -- setup
    [ -z "$NAME" ] || set -- "$@" --name "$NAME"
    [ -z "$ROLE" ] || set -- "$@" --role "$ROLE"
    [ -z "$FOCUS" ] || set -- "$@" --focus "$FOCUS"
    [ -z "$LANGUAGE" ] || set -- "$@" --language "$LANGUAGE"
    "$BIN/harness" "$@"
  fi
fi

# --- the agent tools ------------------------------------------------------------------------------
if [ "$INTEGRATE" -eq 1 ]; then
  step "Wiring the agent tools found on this machine"
  "$BIN/harness" integrate
fi

step "Checking"
"$BIN/harness" doctor || true

case ":$PATH:" in
  *":$BIN:"*) ;;
  *) say ""; say "Add harness to your PATH:  export PATH=\"$BIN:\$PATH\"" ;;
esac
say ""
say "Next: in a repository, run \`harness init\`, then start your coding agent there."
