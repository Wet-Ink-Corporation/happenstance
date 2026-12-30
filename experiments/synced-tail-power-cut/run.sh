#!/usr/bin/env bash
#
# Re-derives `results/power-cut.txt` and `results/append-cost.md`. Linux and root only: it mounts a loopback ext4 image.
# About a minute after the build. Not a gate step and must not become one (CF-34).
#
# The power cut is real as far as the file system is concerned. The device's
# file lives on an ext4 image, and the script copies the image's backing file
# while the device is still running. What was only written is in the mounted file
# system's page cache and is not in the copy; what was synced is. Mounting the
# copy replays the ext4 journal, which is what a machine does when the power
# comes back.

set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$here"
cargo build --release --quiet
bin="$here/target/release"
work="$(mktemp -d)"
trap 'umount "$work/live" "$work/cut" 2>/dev/null || true; rm -rf "$work"' EXIT
arms=("$@"); [ "${#arms[@]}" -gt 0 ] || arms=(shipped normal full)
mkdir -p results "$work/live" "$work/cut"

power_cut() {
  local arm="$1"
  echo "## $arm"
  truncate -s 64M "$work/disk.img"
  mkfs.ext4 -q -F "$work/disk.img"
  mount -o loop "$work/disk.img" "$work/live"
  coproc DEVICE { "$bin/device" before "$arm" "$work/live/device.db" "$work/hub.db"; }
  local out="${DEVICE[0]}" in="${DEVICE[1]}" pid="$DEVICE_PID" line
  read -r line <&"$out"
  sync -f "$work/live"          # the base event is old enough to be on disk
  echo >&"$in"
  read -r line <&"$out"
  echo "before the cut: $line"
  cp "$work/disk.img" "$work/cut.img"   # the power goes here
  echo >&"$in"
  wait "$pid"
  umount "$work/live"
  mount -o loop "$work/cut.img" "$work/cut"
  "$bin/device" after "$arm" "$work/cut/device.db" "$work/hub.db"
  umount "$work/cut"
  rm -f "$work"/hub.db* "$work"/*.img
  echo
}

{
  echo "# Power cut, at $(git rev-parse --short HEAD) plus this tree"
  echo
  for arm in "${arms[@]}"; do power_cut "$arm"; done
} | tee results/power-cut.txt

{
  echo "# Append cost: $(uname -sr), $(nproc) cores, $(stat -f -c %T "$work")"
  echo
  "$bin/append_cost" "$work"
} | tee results/append-cost.md
