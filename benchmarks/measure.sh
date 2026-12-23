#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
dir="$(mktemp -d "${TMPDIR:-/tmp}/rutter-bench-XXXXXX")"
trap 'rm -rf "$dir"' EXIT

cd "$root"
cargo build --release --locked
rutter="$root/target/release/rutter"
native="$dir/native"
rust="$dir/rust"

"$rutter" build benchmarks/sum.rt "$native"
rustc -C opt-level=3 -C overflow-checks=yes benchmarks/sum.rs -o "$rust"

cases=(
  "Rutter native|$native|"
  "Rust|$rust|"
  "Rutter VM|$rutter|run benchmarks/sum.rt"
)

if command -v gcc >/dev/null 2>&1; then
  gcc -O3 benchmarks/sum.c -o "$dir/c"
  cases+=("C|$dir/c|")
elif command -v clang >/dev/null 2>&1; then
  clang -O3 benchmarks/sum.c -o "$dir/c"
  cases+=("C|$dir/c|")
else
  echo "C compiler not found; skipping C benchmark."
fi

if command -v g++ >/dev/null 2>&1; then
  g++ -O3 benchmarks/sum.cpp -o "$dir/cpp"
  cases+=("C++|$dir/cpp|")
elif command -v clang++ >/dev/null 2>&1; then
  clang++ -O3 benchmarks/sum.cpp -o "$dir/cpp"
  cases+=("C++|$dir/cpp|")
else
  echo "C++ compiler not found; skipping C++ benchmark."
fi

expected=""
for case in "${cases[@]}"; do
  IFS='|' read -r name exe args <<< "$case"
  times=()
  for _ in 1 2 3; do
    start=$(python3 - <<'PY'
import time; print(time.perf_counter())
PY
)
    if [ -n "$args" ]; then
      # shellcheck disable=SC2086
      result=$("$exe" $args)
    else
      result=$("$exe")
    fi
    end=$(python3 - <<'PY'
import time; print(time.perf_counter())
PY
)
    ms=$(python3 - "$start" "$end" <<'PY'
import sys
print((float(sys.argv[2]) - float(sys.argv[1])) * 1000)
PY
)
    if [ -z "$expected" ]; then expected="$result"; fi
    if [ "$result" != "$expected" ]; then echo "Output mismatch"; exit 1; fi
    times+=("$ms")
  done
  mean=$(python3 - "${times[@]}" <<'PY'
import sys
vals=list(map(float, sys.argv[1:]))
print(sum(vals)/len(vals))
PY
)
  printf "%s: %.2f ms; output=%s\n" "$name" "$mean" "$expected"
done
