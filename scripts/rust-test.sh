#!/bin/sh
# Every Rust test, in parallel, and the formatter beside them.
#
# On a Mac with Endpoint Security, starting many programs together can leave git waiting in the
# loader. Each part also starts its own workers. Limit concurrent parts while keeping the same
# unit-test shards and the timing history used to order them.
#
# The `fmt` part is `scripts/fmt-check.sh`: `cargo fmt --all --check`, which reads
# `scripts/fmt-debt.txt` (empty now that the tree is formatted) and is red for any unformatted
# file that is not on that list. It needs nothing built, so it costs about 6 s beside parts
# that run for minutes.
#
# `cargo test` runs one test program after another, and the unit tests share one lock (they change the
# environment, which is process-wide), so most of that run used one core. Here the unit tests are dealt
# out to several processes and the other programs run beside them. The unit tests are counted: a test
# that was listed and did not run fails the run. Every part runs, whatever another part says.
#
#   scripts/rust-test.sh             all of it
#   HARNESS_TEST_JOBS=1 ...          one at a time; the parts are told the number too, and those that
#                                    run many cases of their own run more of them at once when it is high
#   HARNESS_TEST_SHARDS=4 ...        how many processes the unit tests are dealt to
#
# A killed run cannot remove its own temporary directory: `kill -9` skips the
# EXIT trap. Each run records its pid, start time and checkout in `owner`. The
# next run removes a directory only when that owner is gone and no process still
# names it. A directory without `owner` is left alone, so a run started by an
# older script is not swept out from under itself.
set -eu
case $0 in */*) cd "${0%/*}/../rust" ;; *) cd ../rust ;; esac

owner_started() {
    ps -p "$1" -o lstart= 2>/dev/null | sed 's/^ *//;s/ *$//'
}

owner_alive() {
    pid=$1 started=$2
    case $pid in ''|*[!0-9]*) return 1 ;; esac
    kill -0 "$pid" 2>/dev/null || return 1
    [ -n "$started" ] || return 0
    [ "$(owner_started "$pid")" = "$started" ]
}

dir_referenced() {
    ps -ax -o command= 2>/dev/null | grep -F "$1" | grep -v grep >/dev/null
}

reclaim_orphans() {
    root=${TMPDIR:-/tmp}
    for old in "$root"/harness-rust-test.*; do
        [ -d "$old" ] || continue
        [ -f "$old/owner" ] || continue
        pid=$(sed -n 's/^pid=//p' "$old/owner" | head -n 1)
        started=$(sed -n 's/^started=//p' "$old/owner" | head -n 1)
        owner_alive "$pid" "$started" && continue
        dir_referenced "$old" && continue
        dir_referenced "${old##*/}" && continue
        if [ -d "$old" ] && ! rmdir "$old" 2>/dev/null; then
            find "$old" -type d ! -perm -700 -exec chmod u+rwx {} \;
            rm -rf "$old"
        fi
    done
}

if [ "${1:-}" = --reclaim-orphans ]; then
    reclaim_orphans
    exit 0
fi

# History only supplies costs. Emit exclusively the current manifest, in its
# original order for equal costs, even with a stale or incomplete history.
if [ "${1:-}" = --schedule ]; then
    exec awk '
        FILENAME == ARGV[1] { if (NF == 2 && $2 ~ /^[0-9]+$/) cost[$1] = $2 + 0; next }
        {
            i = ++n
            while (i > 1 && cost[part[i-1]] + 0 < cost[$0] + 0) {
                part[i] = part[i-1]
                i--
            }
            part[i] = $0
        }
        END { for (i = 1; i <= n; i++) print part[i] }
    ' "$2" "$3"
fi

if [ "${1:-}" = --part ]; then # one part: <directory> <name>
    dir=$2 name=${4:-$3} start=$(date +%s) code=0
    # The test program built from a source file.
    built() { awk -v source="$1" '$1 == source { print $2; exit }' "$dir/programs"; }
    # What cargo tells the programs it runs: the package, and cargo itself (not rustup's stand-in for it).
    CARGO_MANIFEST_DIR=$(pwd -P)
    if [ "$#" = 4 ]; then CARGO=$3; else CARGO=$(rustup which cargo 2>/dev/null || command -v cargo); fi
    export CARGO_MANIFEST_DIR CARGO
    # Nor does a test depend on the git configuration of whoever runs it: a commit hook of theirs, or
    # `submodule.recurse`. This one stands in its place, and git writes down in `reads` who read it.
    # A failed test can leave a copy of its build behind. Give each part a new private
    # directory under this run, so the outer EXIT trap also covers interrupted parts.
    mkdir "$dir/$name.reads" "$dir/$name.tmp"
    TMPDIR=$(cd "$dir/$name.tmp" && pwd -P)
    export TMPDIR
    printf '[trace2]\n\tnormalTarget = "%s"\n\tnormalBrief = true\n' "$dir/$name.reads" >"$dir/$name.gitconfig"
    export GIT_CONFIG_GLOBAL="$dir/$name.gitconfig" GIT_CONFIG_SYSTEM="$dir/$name.gitconfig"
    # No test is about git's sample hooks, sixteen files for each scratch repository to write and delete, nor
    # about the upkeep that every commit starts beside itself, in a repository that is about to be deleted.
    export GIT_TEMPLATE_DIR='' GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=maintenance.auto GIT_CONFIG_VALUE_0=false
    # And how long git takes to answer is the machine's business: harness waits for it as long as this.
    export HARNESS_PATIENCE=600
    case $name in
        unit-*)
            # The names are words: Rust paths hold no blank and nothing the shell expands.
            # shellcheck disable=SC2046
            "$(built src/lib.rs)" --quiet --exact $(cat "$dir/$name.names") ;;
        planning-tools) sh ../scripts/planning-tools-test.sh ;;
        fmt) sh ../scripts/fmt-check.sh ;;
        rest) cargo test --quiet --workspace --exclude harness --all-targets --no-fail-fast &&
            "$(built src/main.rs)" --quiet ;;
        *) "$(built "tests/$name.rs")" --quiet ;;
    esac >"$dir/$name.log" 2>&1 || code=$?
    # Never sweep other runs. Some fixtures contain read-only directories.
    if [ -d "$TMPDIR" ] && ! rmdir "$TMPDIR" 2>/dev/null; then
        find "$TMPDIR" -type d ! -perm -700 -exec chmod u+rwx {} \;
        rm -rf "$TMPDIR"
    fi
    set -- "$dir/$name.reads"/*
    if [ -e "$1" ]; then
        code=1
        {
            printf '\nThese read the git configuration of whoever runs the tests. Whatever starts them needs\n'
            printf 'GIT_CONFIG_GLOBAL=/dev/null and GIT_CONFIG_NOSYSTEM=1:\n'
            sed -n -e 's/^start /  /p' -e 's/^cmd_ancestry /    started by /p' "$dir/$name.reads"/* | awk '!seen[$0]++' | head -n 40
        } >>"$dir/$name.log"
    fi
    took=$(($(date +%s) - start))
    if [ "$code" = 0 ]; then
        echo "ok      $name (${took}s)"
        printf '%s %s\n' "$name" "$took" >"$dir/$name.ok"
    else
        echo "FAILED  $name (${took}s)"
    fi
    exit 0
fi

# Only the repository gate may reuse a prior unit-test pass. A direct
# invocation always runs the full suite unless this mode is explicit.
case ${1:-} in
    --parallelism) scope=parallelism ;;
    --integration) scope=integration ;;
    --corpus) scope=corpus ;;
    '') scope=all ;;
    *) echo "unknown test selection: $1" >&2; exit 2 ;;
esac

cores=$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 2)
fit=$cores threads=$cores shards=$((cores * 2))
# Asked of the Mac and not measured: fifty empty files took 0.2 s at one moment and 18 s ten minutes later.
if [ "$(uname -s)" = Darwin ] && systemextensionsctl list 2>/dev/null | awk '
    /^--- / { files = /endpoint_security/ }
    files && /\[activated enabled\]/ { found = 1 }
    END { exit !found }'; then
    if [ "$fit" -gt 8 ]; then fit=8; fi
    threads=2
    shards=$((cores * 4))
fi
# Under `harness resource run` the budget it was given is the budget.
jobs=${HARNESS_TEST_JOBS:-${HARNESS_RESOURCE_JOBS:-$fit}}
export HARNESS_TEST_JOBS="$jobs" RUST_TEST_THREADS="${RUST_TEST_THREADS:-$threads}"
shards=${HARNESS_TEST_SHARDS:-$shards}
if [ "$scope" = parallelism ]; then
    printf '%s %s %s\n' "$HARNESS_TEST_JOBS" "$RUST_TEST_THREADS" "$shards"
    exit 0
fi

reclaim_orphans

dir=$(mktemp -d "${TMPDIR:-/tmp}/harness-rust-test.XXXXXX")
printf 'pid=%s\nstarted=%s\ncheckout=%s\n' "$$" "$(owner_started $$)" "$(cd .. && pwd -P)" >"$dir/owner"
trap 'rm -rf "$dir"' EXIT
trap 'exit 130' HUP INT TERM

# Resolve Apple's launcher once. Repeated developer-tool selection can consume
# the entire remote lookup deadline before Git runs. Respect custom Git paths.
if [ "$(uname -s)" = Darwin ] && [ "$(command -v git)" = /usr/bin/git ]; then
    selected=$(/usr/bin/xcrun --find git 2>/dev/null || :)
    case "$selected" in
        /usr/bin/git) ;;
        /*/bin/git) if [ -x "$selected" ]; then
                # Git looks for its parts beside the directory it was started from, and git-submodule breaks
                # without them: they are linked too. Not a script that starts it, because that is a shell
                # for every git, and a busy Mac takes four times as long over the shell as over git. Git
                # alone, so that the python3 beside it does not shadow the one the tests use.
                mkdir -p "$dir/tools/bin"
                ln -s "$selected" "$dir/tools/bin/git"
                for part in libexec share; do ln -s "${selected%/bin/git}/$part" "$dir/tools/$part"; done
                # Child tests may clear everything except PATH.
                export PATH="$dir/tools/bin:$PATH"
                [ "$(cd "$(git --exec-path)" && pwd -P)" = "$(cd "$("$selected" --exec-path)" && pwd -P)" ] || exit 1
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
if [ "$scope" = corpus ]; then
    # These tests read auth-check.json directly, outside the golden binary.
    for name in auth::tests::a_text_ruled_out_by_its_opening_is_one_the_expression_rejects \
                commands::gates::tests::auth_check_replays_the_recorded_corpus; do
        grep -Fx "$name" "$dir/names" || { echo "missing corpus reader: $name" >&2; exit 1; }
    done > "$dir/readers"
    mv "$dir/readers" "$dir/names"
fi
listed=$(wc -l <"$dir/names" | tr -d ' ')
[ "$listed" -gt 0 ] || { echo "rust-test: no unit test was listed" >&2; exit 1; }
awk -v n="$shards" -v dir="$dir" '{ print > (dir "/unit-" (NR % n + 1) ".names") }' "$dir/names"

list_parts() {
    if [ "$scope" = corpus ]; then
        echo golden
        for file in "$dir"/unit-*.names; do name=${file##*/}; echo "${name%.names}"; done
        return
    fi
    # The longest first, so that none of them is left to run alone at the end. Only the order: a name
    # that is gone is skipped, and every other test program follows.
    slow="rsi012 org_x2 org03 org_x1 session_import host_104 host_102 host_105 golden estimate eco_02 lanes rsi_005 positions judge"
    for name in $slow; do [ ! -e "tests/$name.rs" ] || echo "$name"; done
    for file in tests/*.rs; do
        name=${file##*/}
        name=${name%.rs}
        case " $slow " in *" $name "*) ;; *) echo "$name" ;; esac
    done
    if [ "$scope" = all ]; then
        for file in "$dir"/unit-*.names; do name=${file##*/}; echo "${name%.names}"; done
    fi
    echo fmt
    echo rest
    if [ "$scope" = all ]; then echo planning-tools; fi
}
list_parts >"$dir/parts"
history="../target/rust-test-$scope-$shards.times"
if [ -f "$history" ] && sh ../scripts/rust-test.sh --schedule "$history" "$dir/parts" >"$dir/order"; then
    mv "$dir/order" "$dir/parts"
fi
cargo_bin=$(rustup which cargo 2>/dev/null || command -v cargo)
# The sell05 trial runs Cargo again in this target directory. On macOS each invocation
# briefly unlinks the CLI. Finish every reader first, even when history ranks sell05 first.
sed '/^sell05$/d' "$dir/parts" >"$dir/parallel"
xargs -P "$jobs" -n 1 sh "../scripts/rust-test.sh" --part "$dir" "$cargo_bin" <"$dir/parallel" || true
if grep -Fxq sell05 "$dir/parts"; then
    sh ../scripts/rust-test.sh --part "$dir" "$cargo_bin" sell05 || true
fi

failed=0
while read -r name; do
    [ -e "$dir/$name.ok" ] && continue
    failed=$((failed + 1))
    printf '\n==== %s ====\n' "$name"
    cat "$dir/$name.log" 2>/dev/null || echo "it did not run"
done <"$dir/parts"

# A concurrent invocation can read the previous snapshot until rename.
if [ "$failed" = 0 ] && snapshot=$(mktemp "$history.XXXXXX"); then
    (cat "$dir"/*.ok >"$snapshot" && mv "$snapshot" "$history") || rm -f "$snapshot"
fi

if [ "$scope" = integration ]; then
    printf 'integration targets, formatter and other workspace packages: %s failed\n' "$failed"
    [ "$failed" = 0 ]
    exit
fi

# Passed, failed and ignored, over the shards. A test that runs the test binary again prints a result
# line of its own; the last one is the shard's.
ran=$(awk '
    /^test result: .* [0-9]+ passed; [0-9]+ failed; [0-9]+ ignored;/ {
        count[FILENAME] = $4 + $6 + $8
    }
    END { for (file in count) total += count[file]; print total + 0 }
' "$dir"/unit-*.log)
printf '\nunit tests: %s of %s; parts: %s, %s failed\n' \
    "$ran" "$listed" "$(wc -l <"$dir/parts" | tr -d ' ')" "$failed"
[ "$ran" = "$listed" ] || { echo "rust-test: some unit tests did not run" >&2; exit 1; }
[ "$failed" = 0 ]
