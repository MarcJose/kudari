#!/bin/sh
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
# Coverage-guided fuzzing of what reads foreign input, with cargo-fuzz on nightly:
#
#   tools/fuzz.sh [--seconds N] [TARGET...]
#
# Runs each target of fuzz/ (all without TARGET) for N seconds, 60 by default, from the seeds
# in fuzz/seeds/TARGET; what it learns stays in fuzz/corpus/TARGET for the next run. A crash
# ends the run and leaves its input in fuzz/artifacts/TARGET, which
# `cargo fuzz run TARGET FILE` in fuzz/ repeats. Needs `rustup toolchain install nightly`
# and `cargo install cargo-fuzz`.
set -eu

cd "$(dirname "$0")/../fuzz"
seconds=60
if [ "${1-}" = --seconds ]; then
    seconds=$2
    shift 2
fi
# shellcheck disable=SC2046 # one target a line, names without spaces
[ $# -gt 0 ] || set -- $(rustup run nightly cargo fuzz list)

rustup run nightly cargo fuzz build
log=$(mktemp)
trap 'rm -f "$log"' EXIT
failed=
for target in "$@"; do
    echo "== $target"
    mkdir -p "corpus/$target"
    status=0
    rustup run nightly cargo fuzz run "$target" "corpus/$target" "seeds/$target" -- \
        -max_total_time="$seconds" -timeout=10 -rss_limit_mb=2048 -print_final_stats=1 > "$log" 2>&1 || status=$?
    if [ "$status" -eq 0 ]; then
        grep -E '^(#[0-9]+.*DONE|stat::number_of_executed_units|stat::peak_rss_mb)' "$log" || true
    else
        # The panic, the summary and where the input went, without the long trace of libFuzzer.
        grep -E -A3 '^thread .* panicked' "$log" || true
        grep -E '^(SUMMARY|==[0-9]+==ERROR|Test unit written|artifact_prefix)' "$log" || true
        failed="$failed $target"
    fi
done
if [ -n "$failed" ]; then
    echo "Fuzzing found a crash in:$failed"
    exit 1
fi
