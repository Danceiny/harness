#!/bin/sh
# Optional offline integration check. Run from the repository root with Go,
# Node and tsc on PATH, or set TSC to an absolute path to the compiler.
set -eu
bin="$PWD/target/debug/harness"
tsc=${TSC:-tsc}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
tmp=$(pwd -P)
export HARNESS_HOME="$tmp/home" GOCACHE="$tmp/go-build" GOPATH="$tmp/go" GOTOOLCHAIN=local
export GOPROXY=off GOSUMDB=off GOWORK=off CGO_ENABLED=0
unset HARNESS_RESOURCE_PARENT HARNESS_RESOURCE_AUTOCLEAN GOCACHEPROG
mkdir repo
cd repo
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
git init -q
printf 'module test.local/stock\n\ngo 1.21\n' >go.mod
printf 'package main\nfunc main(){println("offline-go")}\n' >main.go
printf '{"compilerOptions":{"incremental":true,"outDir":"out","tsBuildInfoFile":"tsconfig.tsbuildinfo"},"files":["sample.ts"]}\n' >tsconfig.json
printf 'const message: string = "offline-ts"; console.log(message);\n' >sample.ts
printf '*.tsbuildinfo\nout/\n' >.gitignore
go build -o before .
"$tsc" -p tsconfig.json
cp out/sample.js expected.js
test "$(./before 2>&1)" = offline-go
test "$(node expected.js)" = offline-ts
test -s tsconfig.tsbuildinfo
# Age only the disposable, real compiler cache. Keep one hot Go record.
find "$GOCACHE" -type f \( -name '*-a' -o -name '*-d' \) -exec touch -t 200101010101 {} +
hot=$(find "$GOCACHE" -type f -name '*-a' | head -1)
touch "$hot"
touch -t 200101010101 tsconfig.tsbuildinfo
"$bin" resource prune --go --ts >plan.json
node -e 'const p=require("./plan.json"); if(p.removed||!["go","ts"].every(k=>p.entries.some(e=>e.kind===k)))throw Error(JSON.stringify(p).slice(0,250));console.log("cold entries",p.entries.length,"logical bytes",p.logical_bytes)'
test -s tsconfig.tsbuildinfo
"$bin" resource run -- go env GOCACHE >/dev/null
test -s tsconfig.tsbuildinfo
"$bin" resource run -- "$tsc" --showConfig >/dev/null
node -e 'const fs=require("fs");for(const e of require("./plan.json").entries) if(fs.existsSync(e.path)) throw Error("retained "+e.path)'
test -s "$hot"
test -s "$GOCACHE/README"
cmp out/sample.js expected.js
test "$(./before 2>&1)" = offline-go
rm out/sample.js
go build -o after .
"$tsc" -p tsconfig.json
test -s tsconfig.tsbuildinfo
cmp out/sample.js expected.js
test "$(node out/sample.js)" = offline-ts
test "$(./after 2>&1)" = offline-go
echo 'PASS: cold cache removal, hot entry protection, offline Go and TypeScript rebuild'
