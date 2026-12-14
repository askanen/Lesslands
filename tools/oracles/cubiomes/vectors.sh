#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
DUMP="${CUBIOMES_DUMP:-${CUBIOMES_BUILD_DIR:-$HERE/build}/cubiomes-dump}"
OUT="${1:-$HERE/out}"
GRID="${2:-20}"
STEP="${3:-16}"
QY="${4:-15,-8,40}"
MC="${5:-1.21 WD}"
SEEDS="${6:-12345,-4172144997902289642,8675309}"

if [ ! -x "$DUMP" ]; then
  echo "missing $DUMP, run $HERE/build.sh first" >&2
  exit 1
fi

mkdir -p "$OUT"
IFS=',' read -r -a SEED_LIST <<< "$SEEDS"
for seed in "${SEED_LIST[@]}"; do
  "$DUMP" biomes --mc "$MC" --seed "$seed" --grid "$GRID" --step "$STEP" --qy "$QY" --surface > "$OUT/biomes_$seed.json"
  echo "$OUT/biomes_$seed.json"
done
