#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

# Runs every test binary of the workspace many times: in release, in debug, and in release pinned to
# one core (Linux only). Usage: stress.sh <release runs> <debug runs> <one-core runs> [out dir].
# Prints one line per binary and mode and keeps the output of every failed run. Exits 1 if any run
# failed in a test not listed in known-flaky.txt, whose entries docs/known_bugs.md describes.
set -uo pipefail

release_runs="${1:?release runs}"
debug_runs="${2:?debug runs}"
single_runs="${3:?one-core runs}"
out="${4:-target/stress}"
mkdir -p "$out"
# A test that runs away fails at 8 GB instead of taking the machine and every log with it (macOS has no such cap).
memory_cap=$((8 * 1024 * 1024))
# The test binaries run without cargo, so they get the environment .cargo/config.toml gives cargo test.
export LITHIA_TEST_TIMEOUT_MS="${LITHIA_TEST_TIMEOUT_MS:-20000}" LITHIA_RERUN_RATE="${LITHIA_RERUN_RATE:-1000}"
command -v jq > /dev/null || { echo "stress.sh needs jq" >&2; exit 2; }

# The test executables cargo builds, except the compile-fail cases (`compile` and `access`: trybuild
# needs cargo), loom, and the proc-macro crate's (linked to the toolchain's libstd, which only
# `cargo test` puts on the path).
binaries() {
    cargo test --workspace --locked --no-run "$@" || exit 2
    cargo test --workspace --locked --no-run --message-format=json "$@" 2> /dev/null |
        jq -r 'select(.profile.test == true and .executable != null and (.target.kind | index("proc-macro") | not))
            | "\(.target.name) \(.executable)"' |
        grep -vE '^(compile|access|loom) ' | sort -u
}

known="$(grep -v '^#' "$(dirname "$0")/known-flaky.txt" | grep . || true)"
failed=0
stress() {
    local mode="$1" runs="$2" prefix="$3" list="$4"
    [[ -n "$list" ]] || { echo "no test binaries found" >&2; exit 2; }
    while read -r name binary; do
        local ok=0 flaky=0
        for ((i = 1; i <= runs; i++)); do
            if output="$(ulimit -v "$memory_cap" 2> /dev/null; $prefix "$binary" --quiet 2>&1 < /dev/null)"; then
                ok=$((ok + 1))
            else
                printf '%s\n' "$output" > "$out/fail-$mode-$name-$i.log"
                printf '%s\n' "$output" | grep -E -m 8 "^---- |panicked at|^assertion|timed out|^lithia: |left:|right:" | sed "s/^/  run $i: /"
                # A run counts as known only if every test that failed in it is listed.
                tests="$(printf '%s\n' "$output" | sed -n 's/^---- \(.*\) stdout ----$/\1/p')"
                if [[ -n "$tests" && -n "$known" ]] && ! grep -vxF -f <(printf '%s\n' "$known") <<< "$tests" > /dev/null; then
                    flaky=$((flaky + 1))
                else
                    failed=1
                fi
            fi
        done
        local note=""
        ((flaky > 0)) && note=", $flaky in known flaky tests"
        echo "$mode $name: $ok/$runs$note"
    done <<< "$list"
}

release="$(binaries --release)" || exit 2
debug="$(binaries)" || exit 2
stress release "$release_runs" "" "$release"
stress debug "$debug_runs" "" "$debug"
if command -v taskset > /dev/null && [[ "$single_runs" -gt 0 ]]; then
    stress one-core "$single_runs" "taskset -c 0" "$release"
fi
exit "$failed"
