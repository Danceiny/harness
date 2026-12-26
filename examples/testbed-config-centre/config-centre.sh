#!/bin/sh
# A bridge from harness to a config centre, speaking the testbed provider protocol v1
# (docs/testbed-protocol.md). It is a template: the protocol is handled below the line, and the system is
# reached only through the five cc_ functions above it. Replace those with calls to your config centre
# (curl to its API, its CLI) and keep the rest.
#
# What it maps:
#   instance  a namespace of the config centre (one per lane, tenant or task)
#   facts     config.<key> for every key of the namespace; config.owner names the task that owns it
#   version   the config centre's own version of the key, compared for equality
#   write     a compare-and-set in the config centre: written only if the key is still at the version read
#   claim     the key harness.claim.<resource> = "<token> <holder>", "<token> -" when free; the token grows
#   undo      the key harness.undo.<key>@<version> keeps the value to put back
#
# As shipped, the cc_ functions run a stand-in config centre: a directory (CONFIG_CENTRE_DIR, by default
# `state` next to this script) with two namespaces, lane-a and lane-b. The stand-in serializes a
# compare-and-set with mkdir, inside the stand-in itself; your config centre does its own compare-and-set
# and needs nothing of it.
#
# Limits of a shell bridge: a request is read with sed, so a value must not contain a double quote. Write
# a bridge for production in a language with a JSON parser; the protocol is the same.

# --- the system: replace these five ----------------------------------------------------------------

store=${CONFIG_CENTRE_DIR:-$(cd "$(dirname "$0")" && pwd)/state}

# Seed the stand-in on first use.
if [ ! -d "$store" ]; then
    mkdir -p "$store/lane-a" "$store/lane-b"
    printf '1 nobody\n' >"$store/lane-a/owner"
    printf '1 30\n' >"$store/lane-a/timeout_ms"
    printf '1 nobody\n' >"$store/lane-b/owner"
    printf '1 45\n' >"$store/lane-b/timeout_ms"
fi

# cc_namespaces: every namespace, one per line. Exit 2: the config centre cannot be reached.
cc_namespaces() {
    [ -d "$store" ] || return 2
    ls "$store"
}

# cc_keys NS: every key of the namespace, one per line.
cc_keys() {
    [ -d "$store/$1" ] || return 1
    ls "$store/$1" | grep -v '\.lock$'
}

# cc_get NS KEY: prints "VERSION VALUE"; nothing (exit 0) when the key is absent. Exit 1: no such namespace.
# Exit 3: no access.
cc_get() {
    [ -d "$store/$1" ] || return 1
    [ -f "$store/$1/$2" ] && cat "$store/$1/$2"
    return 0
}

# cc_cas NS KEY EXPECTED VALUE: write VALUE only if KEY is at version EXPECTED ("" = absent); an empty
# VALUE deletes the key. Prints the new version. Exit 1 and print the version now when it moved.
cc_cas() {
    # POSIX sh has no local variables: every name here starts with cas_, so a caller's are untouched.
    cas_file="$store/$1/$2"
    while ! mkdir "$cas_file.lock" 2>/dev/null; do sleep 0.01; done
    cas_now=$(cut -d' ' -f1 "$cas_file" 2>/dev/null)
    if [ "$cas_now" != "$3" ]; then
        rmdir "$cas_file.lock"
        echo "$cas_now"
        return 1
    fi
    if [ -z "$4" ]; then
        rm -f "$cas_file"
        echo ""
    else
        cas_new=$(( ${cas_now:-0} + 1 ))
        printf '%s %s\n' "$cas_new" "$4" >"$cas_file"
        echo "$cas_new"
    fi
    rmdir "$cas_file.lock"
}

# cc_health: exit 0 when the config centre answers.
cc_health() {
    [ -d "$store" ]
}

# Who grants access when it is missing, for a needs_human answer.
access_owner=${CONFIG_CENTRE_OWNER:-"the administrators of the config centre"}

# --- the protocol: keep this --------------------------------------------------------------------------

IFS= read -r request || [ -n "$request" ]

field() { printf '%s' "$request" | sed -n "s/.*\"$1\":\"\([^\"]*\)\".*/\1/p"; }
escape() { printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g'; }
answer() { printf '%s\n' "$1"; exit 0; }
refuse() { answer "{\"ok\":false,\"code\":\"$1\",\"error\":\"$(escape "$2")\"}"; }

# Read a key, mapping what the system said to the protocol's codes.
get() {
    got=$(cc_get "$1" "$2")
    case $? in
        0) ;;
        1) refuse not_found "no namespace $1" ;;
        3) answer "{\"ok\":false,\"code\":\"needs_human\",\"error\":\"no access to $1\",\"needs_human\":{\"owner\":\"$(escape "$access_owner")\",\"what\":\"read access to namespace $1\"}}" ;;
        *) refuse unavailable "the config centre did not answer" ;;
    esac
}

v=$(printf '%s' "$request" | sed -n 's/.*"v":\([0-9]*\).*/\1/p')
[ "$v" = 1 ] || refuse unsupported "protocol $v: this bridge speaks 1"
op=$(field op)
task=$(field task)
actor=$(field actor)
token=$(field token)
keys=$(printf '%s' "$request" | sed -n 's/.*"keys":\[\([^]]*\)\].*/\1/p' | tr -d '"' | tr ',' ' ')

# The instance: the one named, else the namespace whose owner is this task.
instance=$(field instance)
if [ -z "$instance" ] && [ -n "$task" ]; then
    for ns in $(cc_namespaces); do
        get "$ns" owner
        [ "${got#* }" = "$task" ] && instance=$ns
    done
fi

wanted() { # is fact key $1 asked for?
    [ -z "$keys" ] && return 0
    for asked in $keys; do
        [ "$asked" = "$1" ] && return 0
        case $asked in *'*') case $1 in "${asked%\*}"*) return 0 ;; esac ;; esac
    done
    return 1
}

facts() {
    out=""
    for key in $(cc_keys "$instance"); do
        case $key in harness.*) continue ;; esac
        wanted "config.$key" || continue
        get "$instance" "$key"
        [ -n "$got" ] || continue
        [ -z "$out" ] || out="$out,"
        out="$out\"config.$key\":{\"value\":\"$(escape "${got#* }")\",\"version\":\"${got%% *}\"}"
    done
    printf '{%s}' "$out"
}

need_instance() {
    [ -n "$instance" ] || refuse not_found "no namespace is owned by task $task: name an instance"
    cc_keys "$instance" >/dev/null || refuse not_found "no namespace $instance"
}

case $op in
    discover)
        cc_namespaces >/dev/null || refuse unavailable "the config centre did not answer"
        list=$(cc_namespaces | sed 's/.*/"&"/' | tr '\n' ',' | sed 's/,$//')
        answer "{\"ok\":true,\"instances\":[$list]}"
        ;;
    health)
        cc_health || refuse unavailable "the config centre did not answer"
        answer '{"ok":true}'
        ;;
    identify | observe)
        if [ -z "$instance" ]; then
            # Never the task id in the value: isolate = "task" holds on a value that names it.
            answer '{"ok":true,"facts":{"config.owner":{"value":"none (no namespace is owned by this task)"}}}'
        fi
        need_instance
        extra=""
        [ "$op" = observe ] && extra=',"satisfied":true'
        answer "{\"ok\":true,\"instances\":[\"$instance\"],\"facts\":$(facts)$extra}"
        ;;
    claim | unclaim)
        need_instance
        resource=$(field resource)
        [ -n "$resource" ] || refuse invalid "a claim names params.resource"
        get "$instance" "harness.claim.$resource"
        version=${got%% *}
        held=${got#* }
        fence=${held%% *}
        holder=${held#* }
        [ -n "$got" ] || { version=""; fence=0; holder=-; }
        if [ "$op" = claim ]; then
            [ "$holder" = - ] || refuse held "$resource is claimed by $holder"
            fence=$((fence + 1))
            cc_cas "$instance" "harness.claim.$resource" "$version" "$fence ${actor:-?}/${task:-?}" >/dev/null ||
                refuse conflict "someone claimed $resource at the same time; claim again"
            answer "{\"ok\":true,\"claim\":{\"resource\":\"$(escape "$resource")\",\"token\":\"$fence\",\"expires\":\"\"}}"
        fi
        [ "$holder" = - ] && answer '{"ok":true}'
        [ "$fence" = "$token" ] ||
            answer "{\"ok\":false,\"code\":\"conflict\",\"conflict\":{\"claim.$resource\":\"$fence\"},\"error\":\"token $token is not the claim on $resource\"}"
        cc_cas "$instance" "harness.claim.$resource" "$version" "$fence -" >/dev/null ||
            refuse conflict "the claim on $resource changed; read it again"
        answer '{"ok":true}'
        ;;
    prepare)
        need_instance
        resource=$(field resource)
        if [ -n "$resource" ] && [ -n "$token" ]; then
            get "$instance" "harness.claim.$resource"
            held=${got#* }
            fence=${held%% *}
            [ -n "$got" ] && [ "${held#* }" != - ] && [ "$fence" = "$token" ] ||
                answer "{\"ok\":false,\"code\":\"conflict\",\"conflict\":{\"claim.$resource\":\"${fence:-none}\"},\"error\":\"token $token is not the claim on $resource\"}"
        fi
        # if_version: every key named must still be at its version; this bridge reads the first one.
        pair=$(printf '%s' "$request" | sed -n 's/.*"if_version":{"\([^"]*\)":"\([^"]*\)".*/\1 \2/p')
        if [ -n "$pair" ]; then
            fact=${pair%% *}
            get "$instance" "${fact#config.}"
            now=${got%% *}
            [ "$now" = "${pair#* }" ] ||
                answer "{\"ok\":false,\"code\":\"conflict\",\"conflict\":{\"$fact\":\"$now\"},\"error\":\"$fact moved to version $now\"}"
        fi
        key=$(field key)
        [ -n "$key" ] || answer '{"ok":true}'
        case $key in config.*) ;; *) refuse unsupported "this bridge prepares config.<key>, not $key" ;; esac
        name=${key#config.}
        value=$(field value)
        get "$instance" "$name"
        old_version=${got%% *}
        old=${got#* }
        [ -n "$got" ] || { old_version=""; old=""; }
        written=$(cc_cas "$instance" "$name" "$old_version" "$value") ||
            answer "{\"ok\":false,\"code\":\"conflict\",\"conflict\":{\"$key\":\"$written\"},\"error\":\"$key moved while it was written\"}"
        # The undo lives in the config centre, so another process can compensate it after a restart.
        cc_cas "$instance" "harness.undo.$name@$written" "" "$old" >/dev/null
        id="$instance/$name@$written"
        answer "{\"ok\":true,\"effects\":[{\"id\":\"$(escape "$id")\",\"what\":\"$(escape "$key in $instance set to $value (was ${old:-absent})")\",\"kind\":\"undo\"}]}"
        ;;
    compensate)
        instance=${token%%/*}
        rest=${token#*/}
        name=${rest%@*}
        made=${rest##*@}
        [ -n "$instance" ] && [ "$rest" != "$token" ] || refuse not_found "$token is not an effect of this bridge"
        get "$instance" "harness.undo.$name@$made"
        [ -n "$got" ] || answer '{"ok":true}'   # compensated already: nothing to do, nothing to report
        undo_version=${got%% *}
        old=${got#* }
        get "$instance" "$name"
        now=${got%% *}
        [ "$now" = "$made" ] ||
            answer "{\"ok\":false,\"code\":\"conflict\",\"conflict\":{\"config.$name\":\"$now\"},\"error\":\"config.$name changed since; undoing would overwrite someone\"}"
        cc_cas "$instance" "$name" "$made" "$old" >/dev/null ||
            refuse conflict "config.$name moved while it was put back"
        cc_cas "$instance" "harness.undo.$name@$made" "$undo_version" "" >/dev/null
        answer '{"ok":true}'
        ;;
    *) refuse unsupported "this bridge does not offer $op" ;;
esac
