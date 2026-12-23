#!/usr/bin/env bash
# Install or refresh the Codex approval host bundle from a harness checkout.
# Run by the human from a terminal: `sh integrations/codex/install.sh` (or execute it directly).
# It never edits engineer.toml and never touches the real ~/.harness except to read it.
#
# The docs invoke this with `sh`: on Linux that may be dash, which has no pipefail, so enable
# strict mode where the shell has it and check outputs explicitly where it does not.
if [ -n "${BASH_VERSION:-}" ]; then set -euo pipefail; else set -eu; fi

usage() {
  cat <<'EOF'
Install or refresh the Codex approval host bundle from a harness checkout.

  sh integrations/codex/install.sh
  sh integrations/codex/install.sh --root <repo root> --binary <harness binary>
  sh integrations/codex/install.sh --dry-run

What it does:
  1. Requires [auth] channels in the engineer's engineer.toml (default
     ~/.harness/engineers/default/engineer.toml) to contain "codex". When it is missing it prints
     the exact line to add and exits non-zero; it never edits the file itself.
  2. Copies the harness binary and integrations/codex (extracted from HEAD with git archive) into
     ~/.local/share/harness/codex-approval/<short sha>/ with private permissions (dir 0700,
     binary 0700) and runs `npm ci --ignore-scripts`.
  3. Registers the MCP server `harness_approval` with `codex mcp add`, pinned to this checkout as
     the repository root, then prints `codex mcp get harness_approval`.
  4. Prints the sha256 of the installed binary and the version it reports.

Options:
  --root <repo root>     the harness checkout to install from and pin (default: this script's
                         git top-level)
  --binary <path>        the harness binary to install (default: <root>/target/debug/harness,
                         else <root>/target/release/harness, else `harness` on PATH)
  --dry-run              check prerequisites and print the planned commands; write nothing
  -h, --help             print this

Environment:
  HOME                   where ~/.local/share/harness and ~/.harness live
  HARNESS_HOME           overrides ~/.harness for reading engineer.toml
  HARNESS_ENGINEER       overrides the engineer name (default: default)
EOF
}

say() { printf '%s\n' "$*"; }
step() { printf '==> %s\n' "$*"; }
die() { printf 'codex-install: %s\n' "$*" >&2; exit 1; }
need_value() { [ "$#" -ge 2 ] || die "$1 needs a value"; }

file_sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

ROOT=""
BINARY=""
DRY_RUN=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --root) need_value "$@"; ROOT="$2"; shift 2 ;;
    --binary) need_value "$@"; BINARY="$2"; shift 2 ;;
    --dry-run) DRY_RUN=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "unknown option: $1 (see --help)" ;;
  esac
done

[ -n "${HOME:-}" ] || die "HOME is not set"

# --- the checkout --------------------------------------------------------------------------------

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
if [ -z "$ROOT" ]; then
  ROOT="$(git -C "$SCRIPT_DIR" rev-parse --show-toplevel 2>/dev/null || true)"
  [ -n "$ROOT" ] || die "not inside a git checkout: pass --root <repo root>"
fi
ROOT="$(cd "$ROOT" 2>/dev/null && pwd)" || die "--root is not a directory: $ROOT"
[ -f "$ROOT/integrations/codex/host.mjs" ] || die "not a harness checkout (no integrations/codex/host.mjs): $ROOT"
SHORT="$(git -C "$ROOT" rev-parse --short=7 HEAD 2>/dev/null || true)"
case "$SHORT" in ""|*[!0-9a-f]*) die "cannot read HEAD of $ROOT" ;; esac

# --- the binary ----------------------------------------------------------------------------------

if [ -z "$BINARY" ]; then
  if [ -f "$ROOT/target/debug/harness" ]; then
    BINARY="$ROOT/target/debug/harness"
  elif [ -f "$ROOT/target/release/harness" ]; then
    BINARY="$ROOT/target/release/harness"
  else
    BINARY="$(command -v harness 2>/dev/null || true)"
  fi
fi
[ -n "$BINARY" ] || die "no harness binary found: build with cargo or pass --binary <path>"
[ -x "$BINARY" ] || die "not an executable harness binary: $BINARY"
BINARY="$(cd "$(dirname "$BINARY")" && pwd)/$(basename "$BINARY")"

command -v node >/dev/null 2>&1 || die "node is required (Node.js 22 or later)"
command -v npm >/dev/null 2>&1 || die "npm is required"
command -v codex >/dev/null 2>&1 || die "the codex CLI is not on PATH; install it first"
NODE_BIN="$(node -p process.execPath 2>/dev/null || true)"
[ -n "$NODE_BIN" ] || die "node did not report its executable path"

# --- the engineer's channel list (read only) -----------------------------------------------------

MACHINE_HOME="${HARNESS_HOME:-$HOME/.harness}"
ENGINEER_NAME="${HARNESS_ENGINEER:-default}"
ENGINEER_TOML="$MACHINE_HOME/engineers/$ENGINEER_NAME/engineer.toml"

channels_value=""
if [ -f "$ENGINEER_TOML" ]; then
  channels_value="$(awk '
    function trim(s) { gsub(/^[[:space:]]+|[[:space:]]+$/, "", s); return s }
    {
      line=$0
      sub(/#.*/, "", line)
      sub(/\r$/, "", line)
    }
    line ~ /^[[:space:]]*\[/ {
      gsub(/[[:space:]]/, "", line)
      in_auth = (line == "[auth]")
      next
    }
    in_auth && !collecting && line ~ /^[[:space:]]*channels[[:space:]]*=/ {
      v=line; sub(/^[^=]*=/, "", v)
      v=trim(v)
      if (v ~ /\[/ && v !~ /\]/) { collecting=1; buf=v; next }
      print v; exit
    }
    in_auth && collecting {
      piece=trim(line)
      if (piece == "") next
      buf = buf " " piece
      if (piece ~ /\]/) { print buf; exit }
    }
  ' "$ENGINEER_TOML")"
fi

channels_tokens="$(printf '%s' "$channels_value" | tr -d '[:space:]')"
# A quoted "codex" (or 'codex') token, not a prefix such as "codex-approval".
has_codex() {
  printf '%s' "$channels_tokens" | grep -Eq '^\[(.*,)?["'\'']codex["'\''](,.*)?\]$'
}

if ! has_codex; then
  printf 'codex-install: the codex channel is not registered, so the approval host would have no buttons.\n' >&2
  if [ ! -f "$ENGINEER_TOML" ]; then
    printf '  No engineer file at %s: run harness setup first, then add these lines:\n' "$ENGINEER_TOML" >&2
    printf '[auth]\nchannels = ["codex"]\n'
  elif [ -z "$channels_value" ]; then
    if grep -Eq '^[[:space:]]*\[auth\][[:space:]]*(#.*)?$' "$ENGINEER_TOML"; then
      printf '  Add this line under [auth] in %s:\n' "$ENGINEER_TOML" >&2
      printf 'channels = ["codex"]\n'
    else
      printf '  Add these lines to %s:\n' "$ENGINEER_TOML" >&2
      printf '[auth]\nchannels = ["codex"]\n'
    fi
  else
    inner="${channels_value#*[}"
    inner="${inner%%]*}"
    inner="$(printf '%s' "$inner" | tr -d '\n' | awk '{ gsub(/^[[:space:]]+|[[:space:]]+$/, ""); sub(/,[[:space:]]*$/, ""); print }')"
    printf '  Replace the channels line under [auth] in %s with:\n' "$ENGINEER_TOML" >&2
    if [ -z "$inner" ]; then
      printf 'channels = ["codex"]\n'
    else
      printf 'channels = [%s, "codex"]\n' "$inner"
    fi
  fi
  printf '  codex-install: edit %s yourself, then run this again.\n' "$ENGINEER_TOML" >&2
  exit 1
fi

# --- where it goes -------------------------------------------------------------------------------

DEST="$HOME/.local/share/harness/codex-approval/$SHORT"
HOST="$DEST/integrations/codex/host.mjs"

if [ "$DRY_RUN" -eq 1 ]; then
  step "dry run: nothing is written"
  say "  root:    $ROOT"
  say "  binary:  $BINARY"
  say "  dest:    $DEST"
  say "  extract: git -C $ROOT archive HEAD integrations/codex | tar -x -C <stage>, then moved to $DEST"
  say "  install: npm ci --prefix $DEST/integrations/codex --ignore-scripts --no-audit --no-fund"
  say "  remove:  codex mcp remove harness_approval   (previous entry; failure ignored)"
  say "  add:     codex mcp add harness_approval --env HARNESS_HUMAN_CHANNEL=codex -- $NODE_BIN $HOST $DEST/harness $ROOT"
  say "  verify:  codex mcp get harness_approval"
  exit 0
fi

if [ -n "$(git -C "$ROOT" status --porcelain 2>/dev/null || true)" ]; then
  say "note: $ROOT has uncommitted changes; the bundle is extracted from HEAD ($SHORT)."
fi

step "installing the Codex approval host ($SHORT) into $DEST"
mkdir -p "$(dirname "$DEST")"
chmod 700 "$(dirname "$DEST")"
STAGE="$(mktemp -d "$(dirname "$DEST")/.stage.XXXXXX")"
chmod 700 "$STAGE"
trap 'rm -rf "$STAGE"' EXIT
cp "$BINARY" "$STAGE/harness"
chmod 700 "$STAGE/harness"
mkdir -p "$STAGE/integrations"
git -C "$ROOT" archive HEAD integrations/codex | tar -x -C "$STAGE"
[ -f "$STAGE/integrations/codex/host.mjs" ] || die "integrations/codex/host.mjs is not in HEAD of $ROOT"
[ -f "$STAGE/integrations/codex/package-lock.json" ] || die "integrations/codex/package-lock.json is not in HEAD of $ROOT"
rm -rf "$DEST"
mv "$STAGE" "$DEST"
trap - EXIT
chmod 700 "$DEST"
HOST="$DEST/integrations/codex/host.mjs"

step "installing Node dependencies"
npm ci --prefix "$DEST/integrations/codex" --ignore-scripts --no-audit --no-fund

step "registering harness_approval with codex"
codex mcp remove harness_approval >/dev/null 2>&1 || true
codex mcp add harness_approval --env HARNESS_HUMAN_CHANNEL=codex -- "$NODE_BIN" "$HOST" "$DEST/harness" "$ROOT"

say ""
codex mcp get harness_approval
say ""
DIGEST="$(file_sha256 "$DEST/harness")"
VERSION="$("$DEST/harness" version 2>&1)" || die "the installed binary did not run: $VERSION"
say "Installed binary: $DEST/harness"
say "sha256: $DIGEST"
say "version: $VERSION"
