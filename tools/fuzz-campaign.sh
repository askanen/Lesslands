#!/usr/bin/env bash
set -euo pipefail

usage() {
    echo "usage: $0 [seconds per target] [targets in parallel] [target...]" >&2
    echo "Defaults: 3600 s, 6 in parallel, every target in fuzz/Cargo.toml." >&2
    exit 2
}
case "${1:-}" in -h | --help) usage ;; esac

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SECONDS_PER_TARGET="${1:-3600}"
PARALLEL="${2:-6}"
shift $(( $# > 2 ? 2 : $# ))
[[ "$SECONDS_PER_TARGET" =~ ^[0-9]+$ && "$PARALLEL" =~ ^[0-9]+$ ]] || usage

cd "$ROOT/fuzz"
if [ "$#" -gt 0 ]; then
    TARGETS=("$@")
else
    mapfile -t TARGETS < <(cargo +nightly fuzz list)
fi

OUT="$ROOT/target/fuzz-campaign/$(date -u +%Y%m%d-%H%M%S)"
mkdir -p "$OUT"
cargo +nightly fuzz build >"$OUT/build.log" 2>&1

run_one() {
    local target="$1" seconds="$2" out="$3"
    local status=ok
    cargo +nightly fuzz run "$target" -- -max_total_time="$seconds" -rss_limit_mb=2048 -timeout=10 \
        >"$out/$target.log" 2>&1 || status=FAIL
    local runs
    runs="$(grep -E '^Done [0-9]+ runs' "$out/$target.log" | tail -1 | awk '{print $2}')"
    echo "| $target | $status | ${runs:-?} |" >>"$out/summary.md"
}
export -f run_one

{
    echo "# Fuzz campaign $(date -u '+%Y-%m-%d %H:%M') UTC, commit $(git -C "$ROOT" rev-parse --short HEAD), ${SECONDS_PER_TARGET} s per target"
    echo
    echo "| Target | Status | Runs |"
    echo "|---|---|---|"
} >"$OUT/summary.md"

printf '%s\n' "${TARGETS[@]}" | xargs -P "$PARALLEL" -I{} bash -c 'run_one "$@"' _ {} "$SECONDS_PER_TARGET" "$OUT"

cat "$OUT/summary.md"
! grep -q '| FAIL |' "$OUT/summary.md"
