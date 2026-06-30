#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
if [ -f "$SCRIPT_DIR/fuzz/Cargo.toml" ]; then
  ROOT="$SCRIPT_DIR"
elif [ -f "$SCRIPT_DIR/../fuzz/Cargo.toml" ]; then
  ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
else
  echo "unable to locate repo root from $SCRIPT_DIR" >&2
  exit 1
fi

cd "$ROOT"

mkdir -p "$OUT"

export CARGO_HOME="${CARGO_HOME:-$ROOT/.cargo-home}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
export RUSTFLAGS="${RUSTFLAGS:-} -C debuginfo=0"
export CARGO="${CARGO:-cargo}"

targets=(
  "mrp_engine_fuzzer"
  "jwt_fuzzer"
  "crypto_fuzzer"
  "datetime_fuzzer"
)

for target in "${targets[@]}"; do
  "$CARGO" rustc \
    --manifest-path "$ROOT/fuzz/Cargo.toml" \
    --release \
    --bin "$target" \
    -- \
    -C passes=sancov-module \
    -C llvm-args=-sanitizer-coverage-level=4 \
    -C llvm-args=-sanitizer-coverage-inline-8bit-counters \
    -C llvm-args=-sanitizer-coverage-pc-table \
    -C link-arg="$LIB_FUZZING_ENGINE"

  cp "$CARGO_TARGET_DIR/release/$target" "$OUT/$target"

  if [ -d "$ROOT/fuzz/corpus/$target" ]; then
    (
      cd "$ROOT/fuzz/corpus/$target"
      zip -q -r "$OUT/${target}_seed_corpus.zip" .
    )
  fi

  if [ -f "$ROOT/fuzz/dictionary.txt" ]; then
    cp "$ROOT/fuzz/dictionary.txt" "$OUT/$target.dict"
  fi
done
