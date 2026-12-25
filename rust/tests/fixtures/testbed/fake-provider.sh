#!/bin/sh
# A fake testbed provider for harness's own tests: it speaks protocol v1 (rust/src/testbed/protocol.rs)
# well enough to reach L4 of the conformance kit, with nothing but sh, sed, tr and cat.
#
# It reads one request line from stdin and prints one response. Its state is the directory `state`
# next to this script; two instances, `a` and `b`, each with the facts `route.lane` and `code.search`.
# An identify with no keys returns every fact. A key named in `state/needs_human` answers needs_human.
#
# To break one level on purpose, put L1, L2, L3 or L4 in a file `break` next to it, or in
# TESTBED_FAKE_BREAK:
#   L1  identify returns a new version each time it is asked
#   L2  prepare ignores if_version
#   L3  compensating a prepared change does not put the value back
#   L4  compensating an effect a second time reports a new effect
dir=$(cd "$(dirname "$0")" && pwd)
state="$dir/state"
mkdir -p "$state"
broken=${TESTBED_FAKE_BREAK:-}
if [ -z "$broken" ] && [ -f "$dir/break" ]; then broken=$(cat "$dir/break"); fi

IFS= read -r request || [ -n "$request" ]

field() { printf '%s' "$request" | sed -n "s/.*\"$1\":\"\([^\"]*\)\".*/\1/p"; }

op=$(field op)
v=$(printf '%s' "$request" | sed -n 's/.*"v":\([0-9]*\).*/\1/p')
if [ "$v" != 1 ] && [ "$broken" != PROTOCOL ]; then
    printf '{"ok":false,"code":"unsupported","error":"protocol %s: this provider speaks 1"}\n' "$v"
    exit 0
fi
instance=$(field instance)
[ -n "$instance" ] || instance=a
token=$(field token)
keys=$(printf '%s' "$request" | sed -n 's/.*"keys":\[\([^]]*\)\].*/\1/p' | tr -d '"' | tr ',' ' ')
[ -n "$keys" ] || keys="code.search route.lane"
expected=$(printf '%s' "$request" | sed -n 's/.*"if_version":{"\([^"]*\)":"\([^"]*\)".*/\1 \2/p')

next() {
    n=$(cat "$state/seq" 2>/dev/null || echo 0)
    n=$((n + 1))
    echo "$n" >"$state/seq"
    echo "$n"
}

value_of() {
    if [ -f "$state/$instance.$1.value" ]; then cat "$state/$instance.$1.value"; return; fi
    case $1 in
        route.lane) echo "lane-$instance" ;;
        *) echo "search-v1" ;;
    esac
}

version_of() {
    if [ "$broken" = L1 ]; then next; return; fi
    cat "$state/$instance.$1.version" 2>/dev/null || echo 1
}

set_value() {
    v=$(cat "$state/$instance.$1.version" 2>/dev/null || echo 1)
    printf '%s\n' "$2" >"$state/$instance.$1.value"
    echo $((v + 1)) >"$state/$instance.$1.version"
}

facts() {
    out=""
    for key in $keys; do
        [ -z "$out" ] || out="$out,"
        out="$out\"$key\":{\"value\":\"$(value_of "$key")\",\"provider\":\"fake\",\"version\":\"$(version_of "$key")\"}"
    done
    printf '{%s}' "$out"
}

case $op in
    discover) echo '{"ok":true,"instances":["a","b"]}' ;;
    identify)
        # A key named in state/needs_human is one only a person can give: the supplier manager.
        if [ -f "$state/needs_human" ]; then
            for key in $keys; do
                if [ "$key" = "$(cat "$state/needs_human")" ]; then
                    printf '{"ok":false,"code":"needs_human","error":"%s is not set up","needs_human":{"owner":"supplier manager","what":"addon on the account"}}\n' "$key"
                    exit 0
                fi
            done
        fi
        printf '{"ok":true,"facts":%s}\n' "$(facts)"
        ;;
    health) echo '{"ok":true}' ;;
    observe) printf '{"ok":true,"satisfied":true,"facts":%s}\n' "$(facts)" ;;
    claim)
        resource=$(field resource)
        if [ -f "$state/claim.$resource" ]; then
            printf '{"ok":false,"code":"held","error":"%s is claimed"}\n' "$resource"
            exit 0
        fi
        fence=$(cat "$state/fence.$resource" 2>/dev/null || echo 0)
        fence=$((fence + 1))
        echo "$fence" >"$state/fence.$resource"
        echo "$fence" >"$state/claim.$resource"
        printf '{"ok":true,"claim":{"resource":"%s","token":"%s","expires":"2099-01-01T00:00:00Z"}}\n' "$resource" "$fence"
        ;;
    unclaim)
        resource=$(field resource)
        if [ "$(cat "$state/claim.$resource" 2>/dev/null)" = "$token" ]; then
            rm -f "$state/claim.$resource"
            echo '{"ok":true}'
        else
            echo '{"ok":false,"code":"conflict","conflict":{"claim":"held"},"error":"not the holder"}'
        fi
        ;;
    prepare)
        if [ -n "$token" ]; then
            current=no
            for fence in "$state"/fence.*; do
                [ -f "$fence" ] && [ "$(cat "$fence")" = "$token" ] && current=yes
            done
            if [ $current = no ]; then
                printf '{"ok":false,"code":"conflict","conflict":{"token":"stale"},"error":"stale token %s"}\n' "$token"
                exit 0
            fi
        fi
        if [ -n "$expected" ] && [ "$broken" != L2 ]; then
            set -- $expected
            now=$(version_of "$1")
            if [ "$now" != "$2" ]; then
                printf '{"ok":false,"code":"conflict","conflict":{"%s":"%s"},"error":"%s moved"}\n' "$1" "$now" "$1"
                exit 0
            fi
        fi
        key=$(field key)
        value=$(field value)
        if [ -n "$key" ]; then
            id="undo-$(next)"
            printf '%s\n%s\n%s\n' "$instance" "$key" "$(value_of "$key")" >"$state/effect.$id"
            set_value "$key" "$value"
            printf '{"ok":true,"effects":[{"id":"%s","what":"%s set to %s","kind":"undo"}]}\n' "$id" "$key" "$value"
        else
            echo '{"ok":true}'
        fi
        ;;
    act)
        id="real-$(next)"
        echo real >"$state/effect.$id"
        printf '{"ok":true,"effects":[{"id":"%s","what":"an order placed","kind":"real"}]}\n' "$id"
        ;;
    compensate)
        effect="$state/effect.$token"
        if [ -n "$token" ] && [ -f "$effect" ]; then
            if [ "$(sed -n 1p "$effect")" != real ] && [ "$broken" != L3 ]; then
                instance=$(sed -n 1p "$effect")
                set_value "$(sed -n 2p "$effect")" "$(sed -n 3p "$effect")"
            fi
            rm -f "$effect"
            echo '{"ok":true}'
        elif [ "$broken" = L4 ]; then
            echo '{"ok":true,"effects":[{"id":"again","what":"compensated twice","kind":"real"}]}'
        else
            echo '{"ok":true}'
        fi
        ;;
    *)
        if [ "$broken" = PROTOCOL ]; then echo '{"ok":true}'; exit 0; fi
        printf '{"ok":false,"code":"unsupported","error":"unknown operation %s"}\n' "$op"
        ;;
esac
