import { demo } from './demo.ts'
import { revision } from './version.ts'
const digest = 'cc98ae29b6c3ad7fde6a09bc888f958c7c5907bc32335426e0b7ff8fc1c17360'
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
export const commands = {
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
