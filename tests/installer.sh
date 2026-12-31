#!/bin/sh
# The installer, run for real: the script against a release made here, a checkout, a home and a
# bin directory of its own. Nothing touches the real home, the real `~/.harness` or any agent
# tool's settings: every run is `env -i` with a throwaway HOME and HARNESS_HOME.
#
#   sh tests/installer.sh                 # everything; the source builds take a few minutes
#   sh tests/installer.sh --fast          # no cargo build (what runs before every push)
#
# The binary the fake release ships is target/debug/harness (build it first), or
# HARNESS_TEST_BINARY=<path>.
set -eu

REPO="$(cd "$(dirname "$0")/.." && pwd -P)"
INSTALL="$REPO/install.sh"
BINARY="${HARNESS_TEST_BINARY:-$REPO/target/debug/harness}"
FAST=0
[ "${1:-}" != --fast ] || FAST=1
[ -x "$BINARY" ] || { echo "tests/installer.sh: no binary at $BINARY (cargo build first, or HARNESS_TEST_BINARY=<path>)" >&2; exit 2; }

ROOT="$(mktemp -d "${TMPDIR:-/tmp}/harness-installer-test.XXXXXX")"
trap 'rm -rf "$ROOT"' EXIT
PASSED=0
OS="$(uname -s)"; ARCH="$(uname -m)"
case "$OS" in Darwin) os=apple-darwin ;; Linux) os=unknown-linux-musl ;; *) os="$OS" ;; esac
case "$ARCH" in arm64|aarch64) arch=aarch64 ;; x86_64|amd64) arch=x86_64 ;; *) arch="$ARCH" ;; esac
ASSET="harness-v9.9.9-$arch-$os.tar.gz"

say() { printf '%s\n' "$*"; }
ok() { PASSED=$((PASSED + 1)); say "ok $PASSED - $1"; }
fail() { printf 'not ok - %s\n' "$1" >&2; exit 1; }

# A home of the test's own: `fresh NAME` prints its directory.
fresh() {
  dir="$ROOT/$1"
  mkdir -p "$dir/home" "$dir/tmp" "$dir/harness"
  echo "$dir"
}

# The Rust toolchain stays where this shell has it. It finds its homes through HOME by default, and
# HOME is the test's own here: a rustup proxy would have no toolchain to run, cargo no crates.
REAL_HOME="$(cd ~ 2>/dev/null && pwd -P)"
toolchain_home() {  # toolchain_home VAR PLACE: `VAR=<directory>` when the shell sets it, or PLACE exists
  eval "found=\${$1:-}"
  [ -n "$found" ] || { [ -d "$2" ] && found="$2"; }
  [ -n "$found" ] || return 0
  printf '%s=%s\n' "$1" "$found"
}
TOOLCHAIN="$(toolchain_home RUSTUP_HOME "$REAL_HOME/.rustup") $(toolchain_home CARGO_HOME "$REAL_HOME/.cargo")"
[ -z "${RUSTUP_TOOLCHAIN:-}" ] || TOOLCHAIN="$TOOLCHAIN RUSTUP_TOOLCHAIN=$RUSTUP_TOOLCHAIN"

# The installer with nothing of this shell: HOME, HARNESS_HOME and TMPDIR are the test's.
install() {  # install DIR [HUMAN=1] -- args…
  dir="$1"; shift
  human=""
  if [ "${1:-}" = HUMAN ]; then human=test; shift; fi
  [ "${1:-}" = -- ] && shift
  # shellcheck disable=SC2086 # each of the toolchain's homes is one `NAME=directory` word
  (cd "$dir" && env -i PATH="$PATH" LANG=en_US.UTF-8 HOME="$dir/home" HARNESS_HOME="$dir/harness" \
    TMPDIR="$dir/tmp" HARNESS_UPDATE=off HARNESS_APPLICATIONS="$dir/nowhere" HARNESS_HUMAN_CHANNEL="$human" $TOOLCHAIN sh "$INSTALL" "$@") > "$dir/install.out" 2>&1
}

harness() {  # harness DIR args…
  dir="$1"; shift
  (cd "$dir" && env -i PATH="$PATH" LANG=en_US.UTF-8 HOME="$dir/home" HARNESS_HOME="$dir/harness" \
    TMPDIR="$dir/tmp" HARNESS_UPDATE=off HARNESS_APPLICATIONS="$dir/nowhere" "$dir/bin/harness" "$@")
}

human_here() {  # human_here DIR: lets `--uninstall` run where there is no terminal, as the corpus seats do
  printf '\n[auth]\nchannels = ["test"]\n' >> "$1/harness/engineers/default/engineer.toml"
}

# A release made here: the binary under the installer's asset name, with its checksums.
release() {  # release DIR [TAMPER]
  dir="$1"
  mkdir -p "$dir/v9.9.9" "$dir/stage"
  cp "$BINARY" "$dir/stage/harness"
  tar -czf "$dir/v9.9.9/$ASSET" -C "$dir/stage" harness
  (cd "$dir/v9.9.9" && { sha256sum "$ASSET" 2>/dev/null || shasum -a 256 "$ASSET"; } > SHA256SUMS)
  # TAMPER: append after checksumming. A fixed overwrite can match the original byte.
  if [ "${2:-}" = tamper ]; then printf 'x' >> "$dir/v9.9.9/$ASSET"; fi
}

# --- what it says ----------------------------------------------------------------------------------

out="$(sh "$INSTALL" --help)"
case "$out" in
  *"harness installer"*"curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh"*) ;;
  *) fail "--help does not say what it is" ;;
esac
ok "--help"

out="$(cd "$ROOT" && sh -s -- --help < "$INSTALL")"   # piped into a shell
case "$out" in *"harness installer"*) ;; *) fail "--help through a pipe" ;; esac
ok "--help through a pipe"

sh -n "$INSTALL" || fail "install.sh is not valid POSIX shell"
ok "install.sh parses"

# --- a release -----------------------------------------------------------------------------------------

# Emulate an Intel shell on both physical Intel and translated Apple Silicon.
D="$(fresh mac-arch)"
mkdir -p "$D/tools"
printf '%s\n' '#!/bin/sh' 'case "$1" in -s) echo Darwin ;; -m) echo x86_64 ;; esac' > "$D/tools/uname"
printf '%s\n' '#!/bin/sh' 'echo 0' > "$D/tools/sysctl"
chmod +x "$D/tools/"*
mac_release() {
  PATH="$D/tools:$PATH" install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --no-setup --no-integrate
}
if mac_release; then fail "Intel Mac accepted a prebuilt release"; fi
grep -q 'Intel Mac.*--source' "$D/install.out" || { cat "$D/install.out"; fail "Intel source fallback"; }
printf '%s\n' '#!/bin/sh' 'echo 1' > "$D/tools/sysctl"
( ASSET=harness-v9.9.9-aarch64-apple-darwin.tar.gz; release "$D/rel" )
mac_release || { cat "$D/install.out"; fail "Rosetta did not select Apple Silicon"; }
ok "Intel Macs get source instructions and Rosetta selects the native archive"

D="$(fresh release)"; release "$D/rel"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --no-setup --no-integrate || { cat "$D/install.out"; fail "a release installs"; }
[ -L "$D/bin/harness" ] && [ -x "$D/inst/bin/harness" ] || fail "the command is not linked to the binary"
[ "$(readlink "$D/bin/harness")" = "$D/inst/bin/harness" ] || fail "the link does not name the binary"
grep -qx "source=release" "$D/inst/.install" || fail "the receipt does not say where the binary came from"
grep -qx "bin=$D/bin" "$D/inst/.install" || fail "the receipt does not say where the command went"
[ -f "$D/inst/install.sh" ] || fail "no copy of the installer beside the binary"
case "$(harness "$D" version)" in "harness "*) ;; *) fail "the installed binary does not run" ;; esac
ok "a release is downloaded, verified and linked"

D="$(fresh tampered)"; release "$D/rel" tamper
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --no-setup --no-integrate && fail "a tampered release installs"
grep -q "checksum" "$D/install.out" || fail "a tampered release is not refused for its checksum"
[ ! -e "$D/inst/bin/harness" ] && [ ! -e "$D/bin/harness" ] || fail "something of a tampered release was installed"
ok "a release whose checksum does not match installs nothing"

D="$(fresh unverified)"; release "$D/rel"
echo "0000000000000000000000000000000000000000000000000000000000000000  $ASSET" > "$D/rel/v9.9.9/SHA256SUMS"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --no-setup --no-integrate && fail "a release with a wrong checksum installs"
[ ! -e "$D/bin/harness" ] || fail "a release with a wrong checksum left a command"
: > "$D/rel/v9.9.9/SHA256SUMS"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --no-setup --no-integrate && fail "a release nobody signed a checksum for installs"
ok "a wrong checksum, and a missing one, install nothing"

D="$(fresh release-missing)"
install "$D" -- --release --version v9.9.9 --url "file://$D/nowhere" --dir "$D/inst" --bin "$D/bin" --no-setup --no-integrate && fail "a release that is not there installs"
grep -q "could not download" "$D/install.out" || fail "a missing release is not said to be missing"
ok "a release that is not there is not installed, and said so"

# --- the engineer and the agent tools ---------------------------------------------------------------------

D="$(fresh engineer)"; release "$D/rel"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --name "Grace" --role "SRE" --focus "go,payments" --no-integrate ||
  { cat "$D/install.out"; fail "the installer creates the engineer"; }
grep -q 'name = "Grace"' "$D/harness/engineers/default/engineer.toml" || fail "the engineer is not named as asked"
grep -q 'role = "SRE"' "$D/harness/engineers/default/engineer.toml" || fail "the engineer's role is not the one asked"
case "$(harness "$D" whoami)" in *"Grace"*"SRE"*) ;; *) fail "harness does not answer as the engineer created" ;; esac
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --name "Hopper" --role "SRE" --no-integrate ||
  { cat "$D/install.out"; fail "installing again over an installation"; }
grep -q 'name = "Grace"' "$D/harness/engineers/default/engineer.toml" || fail "installing again rewrote the engineer"
ok "the engineer is created as asked, and kept when installing again"

# Exercise the command the installed host settings point to, before any distill command.
# Reinstall over the upgraded engineer for the last stage. Keep each site isolated.
for stage in fresh upgrade disabled; do
  if [ "$stage" != disabled ]; then
    D="$(fresh "questions-$stage")"
    mkdir -p "$D/project" "$D/home/.codex" "$D/home/.claude"
  fi
  if [ "$stage" = upgrade ]; then
    # Simulate an existing engineer and project from before local distillation.
    mkdir -p "$D/harness/engineers/default" "$D/project/.harness"
    printf '[engineer]\nid = "ada"\nname = "Ada"\n[auth]\nchannels = ["test"]\n' > "$D/harness/engineers/default/engineer.toml"
    printf '[project]\nid = "orders"\nname = "Orders"\n' > "$D/project/.harness/project.toml"
  fi
  install "$D" -- --release --version v9.9.9 --url "file://$ROOT/release/rel" --dir "$D/inst" --bin "$D/bin" ||
    { cat "$D/install.out"; fail "installing for the $stage question test"; }
  (cd "$D/project" && env -i PATH="$PATH" LANG=en_US.UTF-8 HOME="$D/home" HARNESS_HOME="$D/harness" \
    TMPDIR="$D/tmp" HARNESS_UPDATE=off HARNESS_APPLICATIONS="$D/nowhere" GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 \
    HARNESS_HUMAN_CHANNEL=test python3 - "$stage" <<'PYTEST'
import json, os, shlex, subprocess, sys, time
from pathlib import Path

stage = sys.argv[1]
binary = Path.cwd().parent / "bin/harness"

def run(*args):
    return subprocess.check_output([binary, *args], text=True, timeout=60)

def hook(agent, name, action, **fields):
    settings = {"claude": ".claude/settings.json", "codex": ".codex/hooks.json"}[agent]
    group, = json.loads((Path.home() / settings).read_text())["hooks"][name]
    if name == "PostToolUse":
        assert {"AskQuestion", "AskUserQuestion"} <= set(group["matcher"].split("|")), group
    entry, = group["hooks"]
    command = shlex.split(entry["command"])
    assert Path(command[0]).samefile(binary) and command[1:] == ["hook", action, "--agent", agent], command
    event = dict(hook_event_name=name, session_id="s", cwd=str(Path.cwd()), **fields)
    subprocess.check_output(command, input=json.dumps(event), text=True, timeout=60)

def expect_questions(total):
    # Wait for automatic delivery. Calling --tick here would hide a missing worker.
    deadline = time.monotonic() + 60
    while True:
        status = json.loads(run("distill", "--status"))
        assert status["enabled"] is True and status["mode"] == "local", status
        if status["questions"] == total:
            return
        if status["questions"] > total or time.monotonic() >= deadline:
            raise AssertionError((total, status))
        time.sleep(0.1)

if stage == "fresh":
    subprocess.check_call(["git", "init", "-q"])
    run("init")

enabled = stage != "disabled"
if not enabled:
    os.environ["HARNESS_ARCHIVE_TRANSCRIPTS"] = "0"
settings = json.loads(run("doctor", "--features"))
for key in ("question_memory", "memory_candidates", "tool_audit", "planning_guidance", "transcript_compression"):
    assert settings[key] is enabled, (key, stage, settings)
assert ("harness playbook planning" in run("brief")) is enabled, stage
assert ("written down by themselves" in run("memory", "auto")) is enabled, stage
assert ("Audit: on" in run("auth", "audit")) is enabled, stage
assert all(settings[k] for k in ("route_hints","advance_queue","resource_reclaim","memory_recall")), settings

if stage == "fresh":
    hook("codex", "UserPromptSubmit", "prompt", message_id="first", prompt="为什么只看第二次？")
    expect_questions(1)
elif stage == "upgrade":
    assert "Ada" in run("whoami")
    hook("claude", "UserPromptSubmit", "prompt", message_id="first", prompt="第一次呢？")
    expect_questions(1)
    run("distill", "--off")
    run("auth", "audit", "off", "--from", "M-1")
    with (Path(os.environ["HARNESS_HOME"]) / "engineers/default/engineer.toml").open("a") as f:
        f.write("\n[memory]\nauto = false\n")
    with Path(".harness/project.toml").open("a") as f:
        f.write("\n[planning]\nenabled = false\n")
else:
    assert json.loads(run("distill", "--status"))["enabled"] is False
    hook("claude", "UserPromptSubmit", "prompt", message_id="ignored", prompt="还有什么遗漏？")
    run("distill", "--on")
    run("distill", "--tick")
    expect_questions(1)
    hook("claude", "PostToolUse", "post-tool", message_id="next", tool_name="AskUserQuestion",
         tool_input={"questions": [{"question": "确定吗？", "options": [{"label": "继续？"}]}]},
         tool_response={"answers": {"确定吗？": {"selected": "继续？", "free_text": "怎么证明？"}}})
    expect_questions(2)
PYTEST
  ) || fail "local question capture after $stage install"
  ok "installed feature defaults and host delivery ($stage)"
done

# Exercise ZCode's actual process contract. A shell line in command used to pass doctor
# but failed before the first hook could even start. Include spaces in the executable path.
D="$(fresh zcode)"; release "$D/rel"
mkdir -p "$D/home/.zcode/cli"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/with space" --bin "$D/bin" ||
  { cat "$D/install.out"; fail "auto-detect ZCode"; }
grep -q 'same task ID' "$D/install.out" || fail "missing first task check"
git init -q "$D"
harness "$D" init > "$D/init.out" || fail "first project"
(cd "$D" && env -i PATH="$PATH" HOME="$D/home" HARNESS_HOME="$D/harness" TMPDIR="$D/tmp" HARNESS_UPDATE=off python3 - <<'PYTEST'
import json, os, subprocess
with open(os.path.expanduser("~/.zcode/cli/config.json")) as f:
    hooks = json.load(f)["hooks"]["events"]
entry = hooks["SessionStart"][0]["hooks"][0]
assert entry["type"] == "process"
payload = dict(session_id="first", cwd=os.getcwd(), hook_event_name="SessionStart")
out = subprocess.check_output([entry["command"], *entry["args"]], input=json.dumps(payload),
                              text=True, timeout=entry["timeoutMs"] / 1000)
context = json.loads(out)["hookSpecificOutput"]["additionalContext"]
assert "No task in hand" in context, context
PYTEST
) || fail "ZCode session did not receive the first brief"
ok "fresh ZCode installation launches SessionStart and delivers the first brief"

D="$(fresh agents)"; release "$D/rel"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --no-setup --agents agents ||
  { cat "$D/install.out"; fail "--agents agents wires it"; }
grep -q "AGENTS.md and shared skills" "$D/install.out" || fail "--agents agents does not name the tool"
grep -q "Orca" "$D/install.out" && fail "--agents wires a tool that was not named"
[ -f "$D/home/.agents/skills/harness/SKILL.md" ] || fail "the shared skill was not written"
skill="$D/home/.agents/skills/harness/SKILL.md"
rule="Name things first, then add useful IDs in parentheses."
reply="Add only what helps the reader understand or act."
grep -Fq "$reply" "$skill" || fail "new installations lack the short reply rule"
grep -Fq "$rule" "$skill" || fail "new installations lack the ID rule"
cmp "$REPO/rust/data/skill/SKILL.md" "$REPO/skills/harness/SKILL.md" || fail "plugin skill differs from CLI"
# Simulate an older managed installation, preserving the installer's ownership mark.
sed -e '/Name things first/d' -e '/Add only what helps/d' "$skill" > "$skill.old"
mv "$skill.old" "$skill"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --no-setup --agents agents ||
  { cat "$D/install.out"; fail "updating the managed skill"; }
grep -Fq "$rule" "$skill" || fail "upgrading did not refresh the ID rule"
grep -Fq "$reply" "$skill" || fail "upgrading did not refresh the short reply rule"
ok "--agents installs and refreshes the shared ID rule"

# What the tools hold from before harness: counted, with the command that brings it in, and left alone.
D="$(fresh past)"; release "$D/rel"
past="$D/home/.claude/projects/-work-atlas"
mkdir -p "$past"
printf '%s\n' '{"type":"user","cwd":"/work/atlas","timestamp":"2026-12-01T08:00:00Z","message":{"role":"user","content":"Round it once"}}' > "$past/S1.jsonl"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --agents agents ||
  { cat "$D/install.out"; fail "installing beside past sessions"; }
grep -q "1 session that people opened, in 1 tool" "$D/install.out" || { cat "$D/install.out"; fail "past sessions are not counted"; }
grep -q 'bring them under harness: `harness session import`' "$D/install.out" || fail "the command that brings them in is not named"
[ ! -e "$D/harness/engineers/default/sessions" ] || fail "the installer took sessions in without being asked"
harness "$D" session import > "$D/import.out" || { cat "$D/import.out"; fail "the command the installer names"; }
harness "$D" session list | grep -q "Round it once" || fail "an imported session is not listed"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --agents agents || fail "installing again"
grep -q "Past sessions" "$D/install.out" && fail "sessions harness already has are announced again"
rm "$past/S1.jsonl"; mkdir "$past/S1.jsonl"; printf 'x' > "$past/S2.jsonl"
rm -rf "$D/harness/engineers/default/sessions"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --agents agents || fail "files harness cannot read stop an install"
grep -q "Past sessions" "$D/install.out" && fail "nothing found, and something said"
ok "past sessions are counted once, brought in by the command named, and never stop an install"

D="$(fresh agents-injection)"; release "$D/rel"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --no-setup --agents "--remove" && fail "--agents takes an option"
grep -q "tool names" "$D/install.out" || fail "--agents with an option is not refused for what it is"
ok "--agents takes names, not options"

# --- the command -------------------------------------------------------------------------------------------

D="$(fresh foreign-file)"; release "$D/rel"
mkdir -p "$D/bin"; printf '#!/bin/sh\necho mine\n' > "$D/bin/harness"; chmod 755 "$D/bin/harness"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --no-setup --no-integrate && fail "a command file that is someone's is replaced"
grep -q "was not put there by this installer" "$D/install.out" || fail "the foreign command file is not named"
[ "$(cat "$D/bin/harness")" = "$(printf '#!/bin/sh\necho mine')" ] || fail "the foreign command file was changed"
ok "a command file that is someone's is left alone"

D="$(fresh old-launcher)"; release "$D/rel"
mkdir -p "$D/bin"; printf '#!/bin/sh\nHARNESS_PYTHON=/usr/bin/python3 exec /usr/bin/python3 /old/bin/harness "$@"\n' > "$D/bin/harness"; chmod 755 "$D/bin/harness"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --no-setup --no-integrate ||
  { cat "$D/install.out"; fail "the launcher from before the binary is replaced"; }
[ -L "$D/bin/harness" ] || fail "the old launcher is still the command"
ok "the launcher harness shipped before the binary is replaced"

D="$(fresh before-binary)"
mkdir -p "$D/inst/src/harness" "$D/inst/bin"; touch "$D/inst/src/harness/__init__.py"; printf 'python=/usr/bin/python3\n' > "$D/inst/.install"
release "$D/rel"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --no-setup --no-integrate ||
  { cat "$D/install.out"; fail "an installation from before the binary is moved aside"; }
[ -f "$D/inst.before-binary/src/harness/__init__.py" ] && [ -x "$D/inst/bin/harness" ] || fail "the earlier installation was not moved aside"
ok "an installation from before the binary is moved aside, not overwritten"

# --- taking it out ------------------------------------------------------------------------------------------

D="$(fresh uninstall-cli)"; release "$D/rel"
reinstall() {
  install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --name Grace --no-integrate ||
    { cat "$D/install.out"; fail "CLI uninstall fixture"; }
}
reinstall
identity="$D/harness/engineers/default/engineer.toml"
cp "$identity" "$D/original"
mkdir -p "$D/home/.claude" "$D/home/.codex" "$D/repo"
printf '{"env":{"LOCAL":"preserve"}}\n' > "$D/home/.claude/settings.json"
cp "$D/home/.claude/settings.json" "$D/settings.before"
git init -q "$D/repo"
harness "$D" integrate claude codex > "$D/wiring"
harness "$D" -C "$D/repo" init > "$D/project"
harness "$D" -C "$D/repo" integrate claude --scope project >> "$D/project"
cp "$D/repo/AGENTS.md" "$D/contract.before"
for marker in CLAUDECODE HARNESS_DELEGATED HARNESS_DRIVEN; do
  status=0
  (cd "$D" && env -i PATH="$PATH" HOME="$D/home" HARNESS_HOME="$D/harness" TMPDIR="$D/tmp" HARNESS_UPDATE=off \
    HARNESS_APPLICATIONS="$D/nowhere" "$marker=1" "$D/bin/harness" uninstall --yes --projects) > "$D/agent" 2>&1 || status=$?
  [ "$status" -eq 4 ] && [ -x "$D/bin/harness" ] && cmp -s "$identity" "$D/original" &&
    cmp -s "$D/contract.before" "$D/repo/AGENTS.md" || { cat "$D/agent"; fail "$marker uninstall was not refused unchanged"; }
done
ok "--yes cannot authorize an agent-originated uninstall"
harness "$D" uninstall --dry-run > "$D/preview" || { cat "$D/preview"; fail "uninstall preview"; }
[ -L "$D/bin/harness" ] && [ -x "$D/inst/bin/harness" ] && [ ! -e "$D/inst/update.lock" ] && cmp -s "$identity" "$D/original" ||
  fail "uninstall preview changed the installation"
harness "$D" uninstall --keep-data --yes > "$D/out" || { cat "$D/out"; fail "scripted uninstall"; }
[ ! -L "$D/bin/harness" ] && [ ! -e "$D/inst" ] && cmp -s "$identity" "$D/original" ||
  fail "uninstall --keep-data removed identity or left an installation"
cmp "$D/settings.before" "$D/home/.claude/settings.json" || fail "user settings changed"
cmp "$D/contract.before" "$D/repo/AGENTS.md" || fail "default removal changed project wiring"
[ ! -e "$D/home/.codex/hooks.json" ] || fail "Codex hooks were left behind"
ok "the CLI previews without writes and supports scripted removal keeping data"

reinstall
mkdir "$D/not-an-update"
touch "$D/not-an-update/harness"
ln -s "$D/not-an-update" "$D/inst/.update"
if harness "$D" uninstall --yes > "$D/out" 2>&1; then fail "uninstall accepted a redirected update directory"; fi
[ -x "$D/bin/harness" ] && [ -f "$identity" ] && [ -f "$D/not-an-update/harness" ] || fail "uninstall followed a symlink"
rm "$D/inst/.update"
mkdir "$D/inst/.update"
touch "$D/inst/.update/notes"
if harness "$D" uninstall --yes > "$D/out" 2>&1; then fail "uninstall removed an unknown update file"; fi
[ -x "$D/bin/harness" ] && [ -f "$identity" ] && [ -f "$D/inst/.update/notes" ] || fail "unsafe uninstall was not stopped before removal"
rm "$D/inst/.update/notes"
touch "$D/inst/.update/SHA256SUMS"
harness "$D" uninstall --projects --yes > "$D/out" || { cat "$D/out"; fail "retrying full uninstall"; }
[ ! -e "$D/repo/AGENTS.md" ] && [ ! -e "$D/repo/.harness/project.toml" ] || fail "project wiring remains"
[ ! -L "$D/bin/harness" ] && [ ! -e "$D/inst" ] && [ ! -e "$D/harness" ] || fail "uninstall left the installation or data"
ok "unsafe update contents block removal, then a full uninstall can be retried"

D="$(fresh uninstall)"; release "$D/rel"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --name "Grace" --role "SRE" --no-integrate || fail "install"
install "$D" -- --uninstall --dir "$D/inst" && fail "--uninstall runs without the human"
grep -q "nothing was removed" "$D/install.out" || fail "--uninstall without the human is not refused as the human's"
[ -L "$D/bin/harness" ] || fail "--uninstall without the human removed the command"
ok "--uninstall is the human's to do"
human_here "$D"
# What updates leave beside the binary goes with it.
touch "$D/inst/bin/harness.previous" "$D/inst/update.json" "$D/inst/update.lock" "$D/inst/.update-check"
install "$D" HUMAN -- --uninstall --dir "$D/inst" || { cat "$D/install.out"; fail "--uninstall"; }
[ ! -e "$D/bin/harness" ] && [ ! -e "$D/inst/bin/harness" ] && [ ! -e "$D/inst/.install" ] || fail "--uninstall left the command or the binary"
[ ! -e "$D/inst" ] || fail "--uninstall left files of its own: $(ls -A "$D/inst")"
[ -f "$D/harness/engineers/default/engineer.toml" ] || fail "--uninstall removed the engineer home"
ok "--uninstall removes the command and the binary, and keeps the engineer"

D="$(fresh uninstall-elsewhere)"; release "$D/rel"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/elsewhere/bin" --name "Grace" --role "SRE" --no-integrate || fail "install with another --bin"
human_here "$D"
(cd "$D" && env -i PATH="$PATH" HOME="$D/home" HARNESS_HOME="$D/harness" TMPDIR="$D/tmp" HARNESS_UPDATE=off HARNESS_APPLICATIONS="$D/nowhere" HARNESS_HUMAN_CHANNEL=test sh "$D/inst/install.sh" --uninstall) > "$D/uninstall.out" 2>&1 ||
  { cat "$D/uninstall.out"; fail "--uninstall from the copy beside the binary"; }
[ ! -e "$D/elsewhere/bin/harness" ] || fail "--uninstall did not find the command where it went"
ok "the copy beside the binary finds the command, wherever --bin put it"

D="$(fresh standalone-script)"; release "$D/rel"
mkdir -p "$D/elsewhere"; cp "$INSTALL" "$D/elsewhere/install.sh"
# The installer as a file of its own — in no checkout, beside no installation — and a release from
# somewhere that is not GitHub: later, nothing could fetch this script back to take harness out.
(cd "$D" && env -i PATH="$PATH" HOME="$D/home" HARNESS_HOME="$D/harness" TMPDIR="$D/tmp" HARNESS_UPDATE=off HARNESS_APPLICATIONS="$D/nowhere" \
  sh "$D/elsewhere/install.sh" --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --no-setup --no-integrate) > "$D/install.out" 2>&1 ||
  { cat "$D/install.out"; fail "install from a copy of the installer that is on its own"; }
[ -f "$D/inst/install.sh" ] || fail "a copy of the installer that is on its own is not kept beside the binary"
ok "the installer kept beside the binary is there when the script ran as a file of its own"

D="$(fresh uninstall-foreign-link)"; release "$D/rel"
install "$D" -- --release --version v9.9.9 --url "file://$D/rel" --dir "$D/inst" --bin "$D/bin" --name "Grace" --role "SRE" --no-integrate || fail "install"
human_here "$D"
rm -f "$D/bin/harness"; ln -s /usr/bin/true "$D/bin/harness"
install "$D" HUMAN -- --uninstall --dir "$D/inst" || { cat "$D/install.out"; fail "--uninstall beside a foreign link"; }
[ -L "$D/bin/harness" ] || fail "--uninstall removed a link that was not its own"
grep -q "Left .* alone" "$D/install.out" || fail "--uninstall does not say it left the foreign link"
ok "--uninstall leaves a command that is not its own"

install "$D" HUMAN -- --uninstall --dir "$D/inst" && fail "--uninstall of nothing succeeds"
grep -q "no harness installation" "$D/install.out" || fail "--uninstall of nothing is not said"
ok "--uninstall of nothing says so"

# --- the plugin's launcher -----------------------------------------------------------------------------------

D="$(fresh launcher)"
case "$(env -i PATH=/usr/bin:/bin HOME="$D/home" HARNESS_BIN="$BINARY" sh "$REPO/bin/harness" version 2>"$D/err")" in
  "harness "*) ;;
  *) fail "the launcher does not start the binary HARNESS_BIN names: $(cat "$D/err")" ;;
esac
mkdir -p "$D/home/.local/share/harness/bin" && cp "$BINARY" "$D/home/.local/share/harness/bin/harness"
case "$(env -i PATH=/usr/bin:/bin HOME="$D/home" sh "$REPO/bin/harness" version 2>"$D/err")" in
  "harness "*) ;;
  *) fail "the launcher does not find the binary where the installer puts it" ;;
esac
rm -rf "$D/home/.local/share/harness"
env -i PATH="$REPO/bin:/usr/bin:/bin" HOME="$D/home" sh "$REPO/bin/harness" hook stop > "$D/out" 2> "$D/err" || fail "the launcher without a binary fails"
[ ! -s "$D/out" ] || fail "the launcher without a binary writes to a hook's stdout"
grep -q "not installed" "$D/err" || fail "the launcher without a binary does not say how to get one"
env -i PATH=/usr/bin:/bin HOME="$D/home" sh "$REPO/bin/harness" hook session-start --agent claude > "$D/out" 2> "$D/err" || fail "missing CLI blocks Claude"
python3 -c 'import json,sys; assert "--no-integrate" in json.load(sys.stdin)["systemMessage"]' < "$D/out" || fail "Claude startup does not explain the missing CLI"
ok "the plugin's launcher finds the binary, and fails open without one"

# A harness from before it could update itself, and a plugin that is newer.
D="$(fresh catch-up)"; release "$D/rel"
P="$D/plugin"; I="$D/home/.local/share/harness"
mkdir -p "$P/bin" "$P/.claude-plugin" "$I/bin"
cp "$REPO/bin/harness" "$P/bin/harness"; cp "$INSTALL" "$P/install.sh"
printf '{\n  "version": "9.9.9"\n}\n' > "$P/.claude-plugin/plugin.json"
printf '#!/bin/sh\necho "harness 0.2.7"\n' > "$I/bin/harness"; chmod 755 "$I/bin/harness"
printf 'version=0.2.7\nsource=release\nbin=%s\n' "$D/home/.local/bin" > "$I/.install"
plugin_hook() {
  env -i PATH=/usr/bin:/bin HOME="$D/home" HARNESS_HOME="$D/harness" TMPDIR="$D/tmp" "$@" \
    HARNESS_RELEASE_URL="file://$D/rel" sh "$P/bin/harness" hook prompt --agent claude </dev/null > "$D/out" 2>&1
}
plugin_hook HARNESS_UPDATE=off
[ ! -e "$I/.update-check" ] || fail "HARNESS_UPDATE=off does not hold the plugin back"
plugin_hook A=b || fail "the hook fails while an old harness is brought up to date"
i=0
until grep -q '^version=' "$I/.install" && ! grep -qx version=0.2.7 "$I/.install" || cmp -s "$BINARY" "$I/bin/harness" && [ -x "$D/home/.local/bin/harness" ]; do
  i=$((i + 1)); [ "$i" -lt 150 ] || fail "the plugin does not bring a harness from before updates up to date"
  sleep 0.2
done
ok "a newer plugin brings a harness that cannot update itself up to date"
# The binary is in place before the installer is through: what it still writes would be in the way of the clean-up.
i=0
while ps -A -ww -o args= | grep -F "$(basename "$ROOT")/catch-up/" | grep -qv grep; do
  i=$((i + 1)); [ "$i" -lt 300 ] || fail "what the plugin started to bring harness up to date does not end"
  sleep 0.2
done

# --- which cargo builds it ------------------------------------------------------------------------------------
# A stand-in cargo, so these run without a build: what is tested is where the installer looks.

fake_cargo() {  # fake_cargo BIN VERSION TARGET
  mkdir -p "$1" "$3/release"
  cp "$BINARY" "$3/release/harness"
  cat > "$1/cargo" <<EOF
#!/bin/sh
case "\$1" in
  --version) echo "cargo $2 (stand-in 2025-01-01)" ;;
  metadata) echo '{"target_directory":"$3"}' ;;
  build) [ "\$(command -v cargo)" = "$1/cargo" ] && echo "$2" > "$3/built" ;;
esac
EOF
  chmod 755 "$1/cargo"
}
# Only the system's commands on PATH. The empty homes keep the installer from this machine's own toolchain.
from_source() {  # from_source DIR [NAME=VALUE…]
  dir="$1"; shift
  mkdir -p "$dir/home/.rustup" "$dir/home/.cargo"
  (cd "$dir" && env -i PATH=/usr/bin:/bin HOME="$dir/home" HARNESS_HOME="$dir/harness" TMPDIR="$dir/tmp" \
    HOMEBREW_PREFIX="$dir/brew" "$@" sh "$INSTALL" --source --dir "$dir/inst" --bin "$dir/bin" --no-setup --no-integrate) > "$dir/install.out" 2>&1
}

if [ -x /usr/bin/cargo ] || [ -x /bin/cargo ]; then
  say "# where cargo is looked for was not tested: the system has one in /usr/bin"
else
  for place in home/.cargo/bin cargo-home/bin brew/opt/rustup/bin home/.rustup/toolchains/stable-test/bin; do
    D="$(fresh "cargo-$(echo "$place" | tr '/.' '__')")"
    fake_cargo "$D/$place" 1.85.0 "$D/target"
    set --; [ "$place" != cargo-home/bin ] || set -- CARGO_HOME="$D/cargo-home"
    from_source "$D" "$@" || { cat "$D/install.out"; fail "--source does not use the cargo in $place"; }
    [ -f "$D/target/built" ] && [ -x "$D/inst/bin/harness" ] || fail "--source did not build with the cargo in $place"
  done
  ok "--source finds a Rust toolchain that is not on PATH: cargo's home, Homebrew's rustup, rustup's toolchains"

  D="$(fresh cargo-default)"
  T="$D/home/.rustup/toolchains"
  fake_cargo "$D/home/.cargo/bin" 1.70.0 "$D/old"
  fake_cargo "$T/stable-test/bin" 1.90.0 "$D/stable"
  fake_cargo "$T/nightly-test/bin" 1.95.0-nightly "$D/nightly"
  printf 'default_toolchain = "nightly-test"\n' > "$D/home/.rustup/settings.toml"
  from_source "$D" || { cat "$D/install.out"; fail "--source stops at a cargo that is too old"; }
  [ -f "$D/nightly/built" ] || { cat "$D/install.out"; fail "--source does not prefer rustup's default toolchain"; }
  ok "--source passes over a cargo that is too old, and prefers rustup's default toolchain"

  # What a version manager's shim does: whether it runs depends on the directory it is asked from.
  D="$(fresh cargo-shim)"
  fake_cargo "$D/home/.cargo/bin" 1.85.0 "$D/target"
  mv "$D/home/.cargo/bin/cargo" "$D/real-cargo"
  printf '#!/bin/sh\n[ "$(pwd -P)" = "%s" ] || exit 1\nexec "%s" "$@"\n' "$REPO/rust" "$D/real-cargo" > "$D/home/.cargo/bin/cargo"
  chmod 755 "$D/home/.cargo/bin/cargo"
  from_source "$D" || { cat "$D/install.out"; fail "cargo is not asked for its version where the build runs"; }
  ok "cargo is asked for its version where the build runs"

  D="$(fresh cargo-none)"
  ! from_source "$D" || fail "--source went on without a Rust toolchain"
  grep -q "there is none here" "$D/install.out" && grep -q -- "with --release, and without --source" "$D/install.out" &&
    grep -q "https://rustup.rs" "$D/install.out" || { cat "$D/install.out"; fail "without Rust, the message does not say both ways on"; }
  fake_cargo "$D/home/.cargo/bin" 1.84.1 "$D/target"
  ! from_source "$D" || fail "--source went on with a cargo that is too old"
  grep -q "only 1.84.1 ($D/home/.cargo/bin/cargo)" "$D/install.out" || { cat "$D/install.out"; fail "the message does not name the cargo that is too old"; }
  printf '#!/bin/sh\nexit 1\n' > "$D/home/.cargo/bin/cargo"
  ! from_source "$D" || fail "--source went on with a cargo that does not run"
  grep -q "does not run ($D/home/.cargo/bin/cargo; .*rustup default stable" "$D/install.out" || { cat "$D/install.out"; fail "a cargo that does not run is not named, with what to try"; }
  [ ! -e "$D/bin/harness" ] || fail "a refused --source installed something"
  ok "without a usable cargo, --source says what it found, and both ways on"
fi

# --- from the source ------------------------------------------------------------------------------------------

if [ "$FAST" -eq 1 ]; then
  say "# --fast: the source builds were not run"
else
  D="$(fresh in-place)"
  BUILT="$(cd "$REPO/rust" && cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')/release/harness"
  install "$D" -- --in-place --bin "$D/bin" --name "Grace" --role "SRE" --no-integrate || { cat "$D/install.out"; fail "--in-place"; }
  LINKED="$(readlink "$D/bin/harness")"
  [ -x "$LINKED" ] && [ "$(cd "$(dirname "$LINKED")" && pwd -P)" = "$(cd "$(dirname "$BUILT")" && pwd -P)" ] ||
    fail "--in-place does not link the checkout's binary: $LINKED (built at $BUILT)"
  grep -q "^binary=.*release/harness$" "$REPO/.install" || fail "the receipt does not name the binary built in the checkout"
  [ -f "$REPO/.install" ] || fail "--in-place keeps no receipt in the checkout"
  human_here "$D"
  install "$D" HUMAN -- --uninstall || { cat "$D/install.out"; fail "--uninstall after --in-place"; }
  [ ! -e "$D/bin/harness" ] && [ ! -e "$REPO/.install" ] || fail "--uninstall after --in-place left the command or the receipt"
  [ -x "$BUILT" ] || fail "--uninstall removed the binary built in the checkout"
  ok "--in-place links the checkout's own build, and --uninstall leaves it there"

  D="$(fresh source)"; release "$D/rel"
  mkdir -p "$D/inst" "$D/bin"
  install "$D" -- --source --dir "$D/inst" --bin "$D/bin" --no-setup --no-integrate || { cat "$D/install.out"; fail "a checkout builds and installs"; }
  [ -x "$D/inst/bin/harness" ] && [ -L "$D/bin/harness" ] || fail "the built binary was not installed"
  grep -qx "source=source" "$D/inst/.install" || fail "the receipt does not say the binary was built"
  ok "from a checkout the binary is built with cargo and installed"

  D="$(fresh piped-source)"
  # The remote holds the tree as it is on disk, in a repository of its own: a shallow checkout (what CI
  # has) cannot be pushed as it is — "shallow update not allowed".
  mkdir -p "$D/tree"
  tar -c -C "$REPO" --exclude=.git --exclude=target --exclude=.install . | tar -x -C "$D/tree"
  git init -q --bare "$D/remote.git"
  (cd "$D/tree" && git init -q && git add -A &&
    GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.invalid GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.invalid \
    git commit -qm "the tree" &&
    # push.negotiate, which a run's own git config may set, probes a remote that has no refs yet and
    # prints `fatal: expected 'acknowledgments', received 'packfile'` before falling back and pushing.
    # The push works; the word next to a passing test does not. `-c` and not the flag form, which
    # git 2.43 does not know.
    git -c push.negotiate=false push -q "$D/remote.git" HEAD:refs/heads/main)
  # shellcheck disable=SC2086 # each of the toolchain's homes is one `NAME=directory` word
  (cd "$D" && env -i PATH="$PATH" LANG=en_US.UTF-8 HOME="$D/home" HARNESS_HOME="$D/harness" TMPDIR="$D/tmp" HARNESS_UPDATE=off $TOOLCHAIN \
    sh -s -- --source --repo "file://$D/remote.git" --ref main --dir "$D/inst" --bin "$D/bin" --no-setup --no-integrate \
    < "$INSTALL") > "$D/install.out" 2>&1 || { tail -5 "$D/install.out"; fail "the piped installer clones and builds"; }
  [ -x "$D/inst/bin/harness" ] && [ -L "$D/bin/harness" ] || fail "the piped --source installed nothing"
  ok "piped into a shell, --source clones, builds and installs"

  D="$(fresh piped-release)"; release "$D/rel"
  (cd "$D" && env -i PATH="$PATH" LANG=en_US.UTF-8 HOME="$D/home" HARNESS_HOME="$D/harness" TMPDIR="$D/tmp" HARNESS_UPDATE=off \
    HARNESS_VERSION=v9.9.9 HARNESS_RELEASE_URL="file://$D/rel" HARNESS_INSTALL_DIR="$D/inst" HARNESS_BIN_DIR="$D/bin" HARNESS_LANGUAGE=en \
    sh -s -- --no-setup --no-integrate < "$INSTALL") > "$D/install.out" 2>&1 || { tail -5 "$D/install.out"; fail "the piped installer downloads a release"; }
  [ -L "$D/bin/harness" ] || fail "the piped installer installed nothing"
  # Piped, with a release from somewhere that is not GitHub, there is no script to keep beside the
  # binary: the installer says so instead of leaving the way out to be guessed.
  [ ! -f "$D/inst/install.sh" ] || fail "a piped script left a copy of itself that it never had"
  grep -q "No copy of this script beside the binary" "$D/install.out" || fail "the piped installer does not say it kept no copy of itself"
  ok "piped into a shell, the installer downloads a release, and the environment sets its options"
fi

say "installer tests: $PASSED ok"
