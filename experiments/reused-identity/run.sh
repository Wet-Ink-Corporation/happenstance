#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
dir=$(mktemp -d); trap 'rm -rf "$dir"' EXIT
mkdir -p results
cargo run --release --locked --quiet -- "$dir" | tee results/run.txt
