#!/bin/sh
# Replay a 16 kHz mono PCM16 WAV through the real streaming ASR adapter and print latency / CPU / RSS / transcript JSON.
# Usage: scripts/bench-asr.sh path/to/audio.wav [--lang en] [--tier builtin] [--fast]
# Set BENCH_RELEASE=1 to build optimised (recommended for CPU numbers; slower first build).
set -e
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROFILE=""
if [ "${BENCH_RELEASE:-0}" = "1" ]; then
  PROFILE="--release"
fi
exec cargo run $PROFILE --manifest-path "$ROOT/src-tauri/Cargo.toml" --bin audioscript-bench -- "$@"
