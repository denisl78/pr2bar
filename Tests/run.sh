#!/bin/bash
# Compiles the core and runs its tests against a pretend Bitbucket and GitHub on this machine.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=$(mktemp -d); PORT=$((20000 + RANDOM % 20000))
swiftc -swift-version 5 Tests/main.swift Sources/Core/*.swift -o "$OUT/tests"
python3 Tests/mock_server.py $PORT & MOCK=$!
trap 'kill $MOCK 2>/dev/null' EXIT
for _ in $(seq 50); do (exec 3<>/dev/tcp/127.0.0.1/$PORT) 2>/dev/null && break; sleep 0.2; done
"$OUT/tests" "http://127.0.0.1:$PORT"
