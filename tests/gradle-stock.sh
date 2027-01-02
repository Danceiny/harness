#!/bin/sh
# Offline integration with an installed Gradle 8 and a JDK, in a disposable home.
set -eu
bin="$PWD/target/debug/harness"
gradle=${GRADLE:-gradle}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
export HARNESS_HOME="$tmp/home" GRADLE_USER_HOME="$tmp/gradle"
unset HARNESS_RESOURCE_PARENT HARNESS_RESOURCE_AUTOCLEAN
mkdir -p src/main/java
echo "plugins { id 'java' }" >build.gradle
echo "rootProject.name = 'demo'" >settings.gradle
echo 'public class App { public static void main(String[] args){ System.out.println("java"); } }' >src/main/java/App.java
compile_java() {
    "$gradle" --offline --no-daemon --build-cache --max-workers=2 clean compileJava
    test "$("$JAVA_HOME/bin/java" -cp build/classes/java/main App)" = java
}
compile_java
cache="$GRADLE_USER_HOME/caches/build-cache-1"
entry=$(find "$cache" -type f | grep -E '/[0-9a-f]{32}$' | head -1)
test -s "$entry"
touch -t 200101010101 "$entry"
"$bin" resource prune --java
test -s "$entry"
"$bin" resource run -- "$gradle" --offline --no-daemon --max-workers=2 help >/dev/null
test ! -e "$entry"
test -s "$cache/build-cache-1.lock"
test "$("$JAVA_HOME/bin/java" -cp build/classes/java/main App)" = java
compile_java
test -s "$entry"
echo 'PASS: Gradle default pruning, output preservation and offline Java rebuild'
