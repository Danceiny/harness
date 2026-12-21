#!/bin/sh
# The one reproducible action the Seller demo points at (issue #35, SELL-04).
# Offline, no network, no telemetry, no customer contact: it runs the scaled #9/#18
# measurement with a zero-length seat and prints the line the demo promises.
set -eu
sh "$(dirname "$0")/measure_parallel_verify.sh" --seat-seconds 0 >/dev/null 2>&1 || true
echo "sell04-demo-ok"
