#!/bin/sh
# A same-version build can ship immediately. The next patch needs ten new keys.
set -eu
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
mkdir -p "$scratch/repo/scripts" "$scratch/repo/rust" "$scratch/repo/apps/desktop"
cp scripts/check-patch.py "$scratch/repo/scripts/"
export HOME="$scratch" HARNESS_HOME="$scratch/.harness" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
export GIT_AUTHOR_NAME=test GIT_COMMITTER_NAME=test GIT_AUTHOR_EMAIL=test@example.invalid GIT_COMMITTER_EMAIL=test@example.invalid
cd "$scratch/repo"
git init -q
record() { git add . && git commit -qm changes; }
check() { python3 scripts/check-patch.py HEAD; }
reject() {
    if check >result 2>&1; then echo "unexpected pass for $1" >&2; exit 1; fi
    grep -F "$1" result
    rm result
}

echo 'version = "0.2.1"' >rust/Cargo.toml
echo '{"version":"0.5.2"}' >apps/desktop/tauri.conf.json
echo '- Previous <!-- desktop fix old -->' >CHANGELOG.md
record
check
for i in 1 2 3 4 5 6 7 8 9; do echo "- Item $i <!-- desktop fix key-$i -->"; done >>CHANGELOG.md
echo '- Same change <!-- desktop feature key-1 -->' >>CHANGELOG.md
echo '- Another product <!-- cli feature mode -->' >>CHANGELOG.md
echo '- Test only <!-- desktop test coverage -->' >>CHANGELOG.md
echo '{"version":"0.5.2","name":"New label"}' >apps/desktop/tauri.conf.json
record
check
echo '{"version":"0.5.3"}' >apps/desktop/tauri.conf.json
record
reject 'desktop 0.5.2 -> 0.5.3: 9/10'
echo '- Last change <!-- desktop feature mode -->' >>CHANGELOG.md
git add CHANGELOG.md
git commit --amend -qm 'enough changes'
check
echo 'version = "0.2.2"' >rust/Cargo.toml
record
reject 'cli 0.2.1 -> 0.2.2: 1/10'
