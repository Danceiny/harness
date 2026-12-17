#!/bin/sh
# harness installer — https://github.com/Danceiny/harness
# What it does and its options are in usage(), which is also what --help prints.
set -eu

# A heredoc rather than this file's own comments: `curl ... | sh -s -- --help` has no file to read them from.
usage() {
  cat <<'EOF'
harness installer — https://github.com/Danceiny/harness

  curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh
  ./install.sh                      # from a checkout (a clone or a submodule), or an unpacked archive

It puts the code in one place, links the `harness` command, creates this
machine's engineer, wires the agent tools it finds, and runs `harness doctor`.
Everything it does can be undone with `install.sh --uninstall`.

Options (the first four can also be set through the environment variable named next to them):
  --dir DIR         where the code lives            HARNESS_INSTALL_DIR  (~/.local/share/harness)
  --bin DIR         where the command is linked     HARNESS_BIN_DIR      (~/.local/bin)
  --repo URL        where to clone from             HARNESS_REPO
  --ref REF         branch or tag                   HARNESS_REF          (main)
  --in-place        use this checkout where it is; copy nothing
  --name NAME       engineer identity, passed to `harness setup`
  --role ROLE         e.g. "backend engineer", "SRE", "data engineer"
  --focus LIST        e.g. "go,payments,postgres"
  --language LANG     language for reports to people, e.g. en, zh-CN
  --no-setup        do not create the engineer
  --no-integrate    do not wire the agent tools
  --uninstall       take harness back out of the agent tools and remove the command; the
                    installation is found through the .install file it keeps in its code
                    directory (keeps the engineer home and the code)
  -h, --help        print this

HARNESS_PYTHON=<interpreter> picks the Python (3.9 or newer) instead of the first one found.

One harness home is one engineer, and one OS user gets one without any setting. A second
engineer under the same OS user needs HARNESS_HOME=<another directory>: when installing,
and in the environment its agent tools are started from. The hooks name no home; they
belong to whichever engineer HARNESS_HOME names where the agent runs.
EOF
}

REPO="${HARNESS_REPO:-https://github.com/Danceiny/harness.git}"
REF="${HARNESS_REF:-main}"
DIR="${HARNESS_INSTALL_DIR:-$HOME/.local/share/harness}"
BIN="${HARNESS_BIN_DIR:-$HOME/.local/bin}"
DIR_SET=0; [ -z "${HARNESS_INSTALL_DIR:-}" ] || DIR_SET=1
BIN_SET=0; [ -z "${HARNESS_BIN_DIR:-}" ] || BIN_SET=1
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
    --dir) need_value "$@"; DIR="$2"; DIR_SET=1; shift 2 ;;
    --bin) need_value "$@"; BIN="$2"; BIN_SET=1; shift 2 ;;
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
    -h|--help) usage; exit 0 ;;
    *) die "unknown option: $1 (see --help)" ;;
  esac
done

case "$DIR" in /*) ;; *) DIR="$(pwd)/$DIR" ;; esac
case "$BIN" in /*) ;; *) BIN="$(pwd)/$BIN" ;; esac

# --- where this script runs from: a checkout, or a pipe ----------------------------------------
SELF=""
case "$0" in
  */*) self_dir="$(dirname "$0")" ;;
  install.sh) self_dir="." ;;   # `sh install.sh` from inside the checkout
  *) self_dir="" ;;             # piped into a shell: $0 is the shell itself
esac
if [ -n "$self_dir" ] && [ -f "$self_dir/install.sh" ] && [ -f "$self_dir/src/harness/__init__.py" ]; then
  SELF="$(cd "$self_dir" && pwd -P)"
fi

# What an installation remembers about itself, in its own directory: the Python
# that was found working (the launcher falls back on it) and where the command went.
recorded() {  # recorded KEY DIR
  [ -f "$2/.install" ] || return 0
  sed -n "s/^$1=//p" "$2/.install" | sed -n '1p'
}

starts_this_copy() {  # is the command file $1 the one that starts the harness in $DIR?
  here="$(cd "$DIR/bin" 2>/dev/null && pwd -P)"
  if [ -L "$1" ]; then
    target="$(ls -l "$1" | sed 's/^.* -> //')"
    case "$target" in /*) ;; *) target="$(dirname "$1")/$target" ;; esac   # relative to the link
    [ "$(cd "$(dirname "$target")" 2>/dev/null && pwd -P)" = "$here" ]
  else
    # The wrapper names the launcher as it was spelled when installing; either spelling is this copy.
    grep -q -F -e "'$DIR/bin/harness'" -e "'$here/harness'" "$1" 2>/dev/null
  fi
}

if [ "$UNINSTALL" -eq 1 ]; then
  # Which installation: the one named; else this checkout if it was installed in place (or is the
  # installed copy); else the default place; else this checkout.
  if [ "$DIR_SET" -eq 0 ]; then
    if [ -n "$SELF" ] && [ -f "$SELF/.install" ]; then DIR="$SELF"
    elif [ ! -f "$DIR/bin/harness" ] && [ -n "$SELF" ]; then DIR="$SELF"
    fi
  fi
  [ -f "$DIR/bin/harness" ] ||
    die "no harness installation at $DIR; pass --dir (and --bin) as you did when installing"
  if [ "$BIN_SET" -eq 0 ]; then
    remembered="$(recorded bin "$DIR")"
    [ -z "$remembered" ] || BIN="$remembered"
  fi
  PYTHON="$(recorded python "$DIR")"
  RESTORED=1
  status=0
  step "Taking harness out of the agent tools"
  if [ -n "$PYTHON" ] && [ -x "$PYTHON" ]; then
    "$PYTHON" "$DIR/bin/harness" integrate --remove || status=$?
  else
    "$DIR/bin/harness" integrate --remove || status=$?
  fi
  # 4: harness refused — this is an agent's shell, and taking harness out is the human's to do.
  [ "$status" -ne 4 ] || die "nothing was removed"
  [ "$status" -eq 0 ] || RESTORED=0
  if [ -L "$BIN/harness" ] || [ -f "$BIN/harness" ]; then
    if starts_this_copy "$BIN/harness"; then
      rm -f "$BIN/harness"
      say "Removed $BIN/harness."
    else
      say "Left $BIN/harness alone: it does not start the harness in $DIR."
    fi
  else
    say "No harness command at $BIN/harness (if it was installed with --bin, pass the same --bin)."
  fi
  rm -f "$DIR/.install"
  say "Kept: the engineer home (${HARNESS_HOME:-$HOME/.harness}) and the code ($DIR). Delete them yourself if you mean to."
  [ "$RESTORED" -eq 1 ] || die "not every file could be restored; what is left is named above"
  exit 0
fi

# --- prerequisites ------------------------------------------------------------------------------
command -v git >/dev/null 2>&1 || die "git is required"

PYTHON=""
# The same names, newest first, that bin/harness looks for when the python3 it was started with is too old.
for candidate in ${HARNESS_PYTHON:-} python3 python3.20 python3.19 python3.18 python3.17 python3.16 python3.15 \
    python3.14 python3.13 python3.12 python3.11 python3.10 python3.9 python; do
  if command -v "$candidate" >/dev/null 2>&1 &&
     "$candidate" -c 'import sys; sys.exit(0 if sys.version_info >= (3, 9) else 1)' >/dev/null 2>&1; then
    PYTHON="$(command -v "$candidate")"
    break
  fi
done
[ -n "$PYTHON" ] || die "Python 3.9 or newer is required (set HARNESS_PYTHON to one)"

# --- the code -------------------------------------------------------------------------------------
# Where it comes from: the repository named (piped into a shell), this checkout (a clone, a worktree or
# a submodule: history to clone from), or these files (an unpacked archive: nothing but the files).
is_checkout() { [ -e "$1/.git" ] && git -C "$1" rev-parse --git-dir >/dev/null 2>&1; }
if [ -z "$SELF" ]; then KIND=remote; elif is_checkout "$SELF"; then KIND=checkout; else KIND=files; fi

bring() {  # bring TO: the code, with its history where there is one
  case "$KIND" in
    remote)
      git clone --quiet --branch "$REF" "$REPO" "$1" || return 1 ;;
    checkout)
      git clone --quiet "$SELF" "$1" || return 1
      origin="$(git -C "$SELF" config --get remote.origin.url 2>/dev/null || true)"
      if [ -n "$origin" ]; then git -C "$1" remote set-url origin "$origin"; fi ;;
    files)
      mkdir -p "$1" && cp -R "$SELF/." "$1/" || return 1
      # Not part of the code: the source's own receipt, a repository git cannot read, compiled caches.
      rm -rf "$1/.install" "$1/.git"
      find "$1" -name __pycache__ -type d -prune -exec rm -rf {} + 2>/dev/null || true ;;
  esac
}

stage() {  # fetch the code next to $DIR, so that $DIR changes only once all of it is there
  bring "$DIR.new.$$" || { rm -rf "$DIR.new.$$"; die "could not fetch the code; $DIR is as it was"; }
}

HERE=""   # $DIR resolved, when it exists
if [ -d "$DIR" ]; then HERE="$(cd "$DIR" 2>/dev/null && pwd -P || true)"; fi

if [ "$IN_PLACE" -eq 1 ]; then
  [ -n "$SELF" ] || die "--in-place only works when install.sh is run from a checkout"
  DIR="$SELF"
  step "Using this checkout in place: $DIR"
elif [ -d "$DIR/.git" ]; then
  step "Updating $DIR"
  if [ "$KIND" = remote ] || [ "$SELF" = "$HERE" ]; then
    git -C "$DIR" pull --quiet --ff-only || die "could not update $DIR; update it by hand"
  elif [ "$KIND" = checkout ]; then
    git -C "$DIR" fetch --quiet "$SELF" HEAD
    git -C "$DIR" merge --quiet --ff-only FETCH_HEAD || die "$DIR has diverged from this checkout; update it by hand"
  else
    die "$DIR is a git checkout and these files are not: update it with \`git -C $DIR pull\`, or pass another --dir"
  fi
elif [ -n "$SELF" ] && [ "$SELF" = "$HERE" ]; then
  step "Using the copy in $DIR"   # install.sh run from inside the installed copy: nothing to fetch
elif [ ! -e "$DIR/.git" ] && [ -f "$DIR/.install" ] && [ -f "$DIR/src/harness/__init__.py" ]; then
  # An earlier copy without history (made from an unpacked archive), known by the receipt this script
  # left in it: the code brought now takes its place.
  step "Replacing the copy in $DIR"
  stage
  mv "$DIR" "$DIR.old.$$"
  mv "$DIR.new.$$" "$DIR" || { mv "$DIR.old.$$" "$DIR"; die "could not put the new copy in place; $DIR is as it was"; }
  rm -rf "$DIR.old.$$"
elif [ -e "$DIR" ] && [ -n "$(ls -A "$DIR" 2>/dev/null)" ]; then
  die "$DIR exists and is not a harness checkout"
else
  mkdir -p "$(dirname "$DIR")"
  case "$KIND" in
    remote) step "Cloning $REPO ($REF) to $DIR" ;;
    checkout) step "Copying this checkout to $DIR" ;;
    files) step "Copying these files to $DIR (no git history here: to update, unpack a newer copy and run its install.sh)" ;;
  esac
  stage
  if [ -d "$DIR" ]; then rmdir "$DIR"; fi   # empty, or the branch above would have stopped
  mv "$DIR.new.$$" "$DIR"
fi
[ -f "$DIR/bin/harness" ] || die "$DIR does not look like harness (no bin/harness)"
printf 'python=%s\nbin=%s\n' "$PYTHON" "$BIN" > "$DIR/.install"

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
WIRED=1
if [ "$INTEGRATE" -eq 1 ]; then
  step "Wiring the agent tools found on this machine"
  "$BIN/harness" integrate || WIRED=0
fi

step "Checking"
"$BIN/harness" doctor || true

case ":$PATH:" in
  *":$BIN:"*) ;;
  *) say ""; say "Add harness to your PATH:  export PATH=\"$BIN:\$PATH\"" ;;
esac
say ""
say "Next: in a repository, run \`harness init\`, then start your coding agent there."
if [ "$WIRED" -eq 0 ]; then
  say ""
  die "harness is installed, but not every agent tool was wired: fix what is named above, then run \`harness integrate\`"
fi
