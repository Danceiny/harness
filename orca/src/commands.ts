import { revision } from './version.ts'
const digest = 'e1d77a83fef26021fed541e5f83fb804d0baa5726dfc65adb64c7d6d5a55bb10'
const path = 'export PATH="$HOME/.local/bin:$PATH"'
const init = 'if [ ! -f .harness/project.toml ]; then harness init; fi; harness brief'

// Only fixed scripts go to a fresh terminal. Never interpolate panel or workspace data.
function shell(script: string) {
  return "sh -ec '" + script.replaceAll("'", "'\\''") + "'"
}
function install(source: boolean) {
  const fetch = source
    ? 'git init -q . && git fetch -q --depth=1 https://github.com/Danceiny/harness.git ' + revision +
      ' && git checkout -q --detach FETCH_HEAD || exit 1'
    : 'curl -fsSL --retry 2 https://raw.githubusercontent.com/Danceiny/harness/' + revision + '/install.sh -o install.sh'
  return shell([
    path,
    'if command -v harness >/dev/null || [ -e "$HOME/.local/share/harness/.install" ]; then echo "Existing harness kept. Run doctor before changing versions."; exit 1; fi',
    'd=$(mktemp -d)',
    'trap \'rm -rf "$d"\' EXIT',
    'cd "$d"', fetch,
    'if command -v sha256sum >/dev/null; then hash=$(sha256sum install.sh); else hash=$(shasum -a 256 install.sh); fi',
    '[ "${hash%% *}" = "' + digest + '" ] || { echo "Installer digest mismatch"; exit 1; }',
    'sh install.sh ' + (source ? '--source' : '--release --version ' + revision),
    'harness --help'
  ].join('; '))
}

export const commands = {
  release: install(false),
  source: install(true),
  init: shell(path + '; ' + init),
  doctor: shell(path + '; harness doctor'),
  brief: shell(path + '; harness brief'),
  cli: 'export PATH="$HOME/.local/bin:$PATH" && harness --help'
}
export type Action = keyof typeof commands
