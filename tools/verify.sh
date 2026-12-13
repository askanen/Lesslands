#!/usr/bin/env bash
set -uo pipefail
cd "$(dirname "$0")/.."

LEVEL="${1:-quick}"
case "$LEVEL" in quick|full) ;; *) echo "usage: $0 quick|full" >&2; exit 2;; esac
OUT_DIR="target/verify"; mkdir -p "$OUT_DIR"
STAMP="$(date +%Y%m%d-%H%M%S)"
SUMMARY="$OUT_DIR/$STAMP-$LEVEL.md"
COMMIT="$(git rev-parse --short HEAD 2>/dev/null || echo '?')"
DIRTY="$(git status --porcelain 2>/dev/null | wc -l)"
PY="$(command -v python3 || command -v python)"
status=0

{
  echo "# Gate $LEVEL, $(date '+%Y-%m-%d %H:%M'), commit $COMMIT ($DIRTY uncommitted files)"
  echo
  echo "| Step | Result | Time | Detail |"
  echo "|---|---|---|---|"
} > "$SUMMARY"

step() {
  local name="$1"; shift
  local log="$OUT_DIR/$STAMP-${name// /_}.log"
  local start=$SECONDS res detail
  echo "== $name"
  if "$@" >"$log" 2>&1; then res="OK"; else res="FAIL"; status=1; fi
  detail="$(grep -hoE 'test result: [a-z]+\. [0-9]+ passed; [0-9]+ failed; [0-9]+ ignored' "$log" \
    | awk '{p+=$4; f+=$6; i+=$8} END {if (NR) printf "%d passed, %d failed, %d ignored", p, f, i}')"
  [ -z "$detail" ] && detail="$(tail -n 1 "$log" | cut -c1-120)"
  echo "| $name | $res | $((SECONDS-start)) s | $detail |" >> "$SUMMARY"
  [ "$res" = "OK" ] || echo "   -> see $log"
}

export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-12}"

step "format"    cargo fmt --all -- --check
step "clippy"    cargo clippy --workspace --all-targets --locked -- -D warnings
step "unsafe"    "$PY" tools/check-unsafe.py
step "deps"      "$PY" tools/check-deps.py

if [ "$LEVEL" = "quick" ]; then
  step "tests" cargo test --workspace --locked --no-fail-fast
else
  step "tests"        cargo test --workspace --locked --release --no-fail-fast
  step "cargo deny"   cargo deny --locked check
  step "cargo audit"  cargo audit
fi

echo >> "$SUMMARY"
if [ "$status" -eq 0 ]; then echo "**Gate green.**" >> "$SUMMARY"; else echo "**Gate red.**" >> "$SUMMARY"; fi
echo
cat "$SUMMARY"
exit "$status"
