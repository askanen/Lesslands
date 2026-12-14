#!/usr/bin/env bash
set -euo pipefail

COMMIT="e61f90580cbdd883214a8054670dacae655e59c0"
REPO="https://github.com/Cubitect/cubiomes.git"
HERE="$(cd "$(dirname "$0")" && pwd)"
BUILD="${CUBIOMES_BUILD_DIR:-$HERE/build}"
SRC="$BUILD/src"
CC="${CC:-cc}"

mkdir -p "$BUILD"
if [ ! -d "$SRC/.git" ]; then
  git clone --quiet "$REPO" "$SRC"
fi
git -C "$SRC" fetch --quiet origin "$COMMIT" 2>/dev/null || true
git -C "$SRC" checkout --quiet --detach "$COMMIT"
head="$(git -C "$SRC" rev-parse HEAD)"
if [ "$head" != "$COMMIT" ]; then
  echo "unexpected cubiomes commit $head" >&2
  exit 1
fi

make -C "$SRC" clean >/dev/null 2>&1 || true
make -C "$SRC" release CC="$CC" -j"$(nproc)" >/dev/null

"$CC" -std=gnu11 -O2 -fwrapv -Wall -Wextra -DCUBIOMES_COMMIT="\"$COMMIT\"" -I"$SRC" "$HERE/dump.c" "$SRC/libcubiomes.a" -lm -o "$BUILD/cubiomes-dump"

echo "cubiomes $COMMIT built: $BUILD/cubiomes-dump"
