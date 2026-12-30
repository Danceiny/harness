import { demo } from './demo.ts'
import { revision } from './version.ts'
const digest = '9183c190a56b36d49fdd717a2cd2c48a3b73298ec718219d199a2523d4a62386'
const path = 'export PATH="$HOME/.local/bin:$PATH"'
const init = 'if [ ! -f .harness/project.toml ]; then harness init; fi; printf "\\nProject ready. Run harness task new to start, or Resume work to continue.\\n"'

// Only fixed scripts go to a fresh terminal. Never interpolate panel or workspace data.
function shell(script: string) {
  return "sh -ec '" + script.replaceAll("'", "'\\''") + "'"
}
function install(source: boolean) {
  const fetch = source
    ? 'git init -q . && git fetch -q --depth=1 https://github.com/Danceiny/harness.git ' + revision +
      ' && git checkout -q --detach FETCH_HEAD || exit 1'
    : 'curl -qfsSL --retry 3 --retry-delay 2 https://raw.githubusercontent.com/Danceiny/harness/' + revision + '/install.sh -o install.sh'
  return shell([
    path,
    'if command -v harness >/dev/null || [ -e "$HOME/.local/share/harness/.install" ]; then echo "Existing Harness kept. Choose Check installation to inspect it."; exit 1; fi',
    'd=$(mktemp -d)',
    'trap \'rm -rf "$d"\' EXIT',
    'cd "$d"', fetch,
    'if command -v sha256sum >/dev/null; then hash=$(sha256sum install.sh); else hash=$(shasum -a 256 install.sh); fi',
    '[ "${hash%% *}" = "' + digest + '" ] || { echo "Installer digest mismatch"; exit 1; }',
    'sh install.sh --if-missing ' + (source ? '--source' : '--release --version ' + revision)
  ].join('; '))
}

// Keep terminal input to one line even when the fixture contains here-documents.
const replay = demo.replaceAll('\\', '\\\\').replaceAll('\n', '\\n').replaceAll("'", "'\\''")
// Keep this source pin immutable. The private CLI takes precedence over the
// global one, so its package version must match the plugin even on an upgrade.
const workbenchRevision = 'd5ce50cd8002a9c503d2536eb3365adc367b927d'
export const commands = {
  workbench: shell([
    'cd "$HOME"',
    'export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"',
    'prefix="$HOME/.local/share/harness/orca"',
    'cargo install --locked --root "$prefix" --git https://github.com/Danceiny/harness.git --rev ' +
      workbenchRevision + ' --version =' + revision.slice(1) + ' --bin harness harness',
    '"$prefix/bin/harness" desktop-team --help >/dev/null',
    '"$prefix/bin/harness" govern overview --help >/dev/null',
    'echo "Workbench CLI installed. Refresh the Harness panel."',
  ].join('; ')),
  demo: path + "; printf '%b' '" + replay + "' | sh -s -- --try",
  review: shell(path + '; harness handoff; harness evidence list --limit 5'),
  release: install(false),
  source: install(true),
  init: shell(path + '; ' + init),
  doctor: shell(path + '; harness doctor'),
  brief: shell([
    path,
    'command -v harness >/dev/null || { echo "Choose Install full release in the Harness panel first."; exit 1; }',
    'if harness brief --help | grep -q -- --resume; then harness brief --resume; ' +
    'else echo "Older CLI. Update Harness for the compact resume view."; harness handoff; fi'
  ].join('; ')),
  cli: 'export PATH="$HOME/.local/bin:$PATH" && harness --help'
}
export type Action = keyof typeof commands
