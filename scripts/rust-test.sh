#!/bin/sh
# Every Rust test, in as many processes as the machine has cores, and the formatter beside them.
#
# The `fmt` part is `scripts/fmt-check.sh`: a ratchet over `cargo fmt --all --check`, which reads
# `scripts/fmt-debt.txt` and is red only for a file that is unformatted and not on that list. It
# needs nothing built, so it costs about 6 s beside parts that run for minutes.
#
# `cargo test` runs one test program after another, and the unit tests share one lock (they change the
# environment, which is process-wide), so most of that run used one core. Here the unit tests are dealt
# out to several processes and the other programs run beside them. The unit tests are counted: a test
# that was listed and did not run fails the run. Every part runs, whatever another part says.
#
#   scripts/rust-test.sh             all of it
#   HARNESS_TEST_JOBS=1 ...          one at a time
#   HARNESS_TEST_SHARDS=4 ...        how many processes the unit tests are dealt to
set -eu
cd "$(dirname "$0")/../rust"

if [ "${1:-}" = --part ]; then # one part: <directory> <name>
    dir=$2 name=$3 start=$(date +%s) code=0
    # The test program built from a source file.
    built() { awk -v source="$1" '$1 == source { print $2; exit }' "$dir/programs"; }
    # What cargo tells the programs it runs: the package, and cargo itself (not rustup's stand-in for it).
    CARGO_MANIFEST_DIR=$(pwd -P)
    CARGO=$(rustup which cargo 2>/dev/null || command -v cargo)
    export CARGO_MANIFEST_DIR CARGO
    # How long git takes to answer is the machine's business: harness waits for it as long as this.
    export HARNESS_PATIENCE=600
    case $name in
        unit-*)
            # The names are words: Rust paths hold no blank and nothing the shell expands.
            # shellcheck disable=SC2046
            "$(built src/lib.rs)" --quiet --exact $(cat "$dir/$name.names") ;;
        fmt) sh ../scripts/fmt-check.sh ;;
        rest) cargo test --quiet --workspace --exclude harness --all-targets --no-fail-fast &&
            "$(built src/main.rs)" --quiet ;;
        *) "$(built "tests/$name.rs")" --quiet ;;
    esac >"$dir/$name.log" 2>&1 || code=$?
    took=$(($(date +%s) - start))
    if [ "$code" = 0 ]; then
        echo "ok      $name (${took}s)"
        : >"$dir/$name.ok"
    else
        echo "FAILED  $name (${took}s)"
    fi
    exit 0
fi

cores=$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 2)
# Under `harness resource run` the budget it was given is the budget.
jobs=${HARNESS_TEST_JOBS:-${HARNESS_RESOURCE_JOBS:-$cores}}
shards=${HARNESS_TEST_SHARDS:-$((cores * 2))}
dir=$(mktemp -d "${TMPDIR:-/tmp}/harness-rust-test.XXXXXX")
trap 'rm -rf "$dir"' EXIT
trap 'exit 130' INT TERM

# Resolve Apple's launcher once. Repeated developer-tool selection can consume
# the entire remote lookup deadline before Git runs. Respect custom Git paths.
if [ "$(uname -s)" = Darwin ] && [ "$(command -v git)" = /usr/bin/git ]; then
    selected=$(/usr/bin/xcrun --find git 2>/dev/null || :)
    case "$selected" in
        /usr/bin/git) ;;
        /*) if [ -x "$selected" ]; then
                mkdir "$dir/tools"
                # A symlink changes Git's runtime prefix and breaks git-submodule.
                # Pass the actual executable as argv[0] without shadowing Python.
                # Child tests may clear everything except PATH.
                quoted=$(printf '%s' "$selected" | sed "s/'/'\\\\''/g")
                printf "#!/bin/sh\nexec '%s' \"\$@\"\n" "$quoted" >"$dir/tools/git"
                chmod +x "$dir/tools/git"
                export PATH="$dir/tools:$PATH"
                [ "$(git --exec-path)" = "$("$selected" --exec-path)" ] || exit 1
            fi ;;
    esac
fi

# Built once, then run as programs. On macOS every `cargo test -p harness` removes target/debug/harness and
# copies it back, and a test beside it that starts the binary just then does not find it.
cargo test -p harness --all-targets --no-run >"$dir/build" 2>&1 || { cat "$dir/build" >&2; exit 1; }
sed -n 's/^ *Executable \(unittests \)\{0,1\}\([^ ]*\) (\(.*\))$/\2 \3/p' "$dir/build" >"$dir/programs"
cargo test --workspace --exclude harness --all-targets --no-run --quiet
"$(awk '$1 == "src/lib.rs" { print $2 }' "$dir/programs")" --list >"$dir/list"
sed -n 's/: test$//p' "$dir/list" >"$dir/names"
listed=$(wc -l <"$dir/names" | tr -d ' ')
[ "$listed" -gt 0 ] || { echo "rust-test: no unit test was listed" >&2; exit 1; }
awk -v n="$shards" -v dir="$dir" '{ print > (dir "/unit-" (NR % n + 1) ".names") }' "$dir/names"

{
    # The longest first, so that none of them is left to run alone at the end. Only the order: a name
    # that is gone is skipped, and every other test program follows.
    slow="rsi012 host_104 host_105 golden host_102 rsi_005 org_x2"
    for name in $slow; do [ ! -e "tests/$name.rs" ] || echo "$name"; done
    for file in tests/*.rs; do
        name=$(basename "$file" .rs)
        case " $slow " in *" $name "*) ;; *) echo "$name" ;; esac
    done
    for file in "$dir"/unit-*.names; do basename "$file" .names; done
    echo fmt
    echo rest
} >"$dir/parts"
xargs -P "$jobs" -n 1 sh "../scripts/rust-test.sh" --part "$dir" <"$dir/parts" || true

failed=0
while read -r name; do
    [ -e "$dir/$name.ok" ] && continue
    failed=$((failed + 1))
    printf '\n==== %s ====\n' "$name"
    cat "$dir/$name.log" 2>/dev/null || echo "it did not run"
done <"$dir/parts"

# Passed, failed and ignored, over the shards. A test that runs the test binary again prints a result
# line of its own; the last one is the shard's.
ran=0
for file in "$dir"/unit-*.log; do
    count=$(sed -n 's/^test result: .* \([0-9]*\) passed; \([0-9]*\) failed; \([0-9]*\) ignored;.*/\1 \2 \3/p' "$file" |
        tail -n 1 | awk '{ print $1 + $2 + $3 }')
    ran=$((ran + ${count:-0}))
done
printf '\nunit tests: %s of %s; parts: %s, %s failed\n' \
    "$ran" "$listed" "$(wc -l <"$dir/parts" | tr -d ' ')" "$failed"
[ "$ran" = "$listed" ] || { echo "rust-test: some unit tests did not run" >&2; exit 1; }
[ "$failed" = 0 ]
