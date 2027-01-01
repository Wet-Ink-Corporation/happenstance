#!/usr/bin/env bash
# Runs a `cargo publish` command without the crates the registry already has.
#
#   scripts/publish-remaining.sh 0.9.0 cargo publish --locked -p a -p b
#
# `cargo publish` uploads the crates one at a time, so it can stop with some of
# them live, and running it again fails on the first one that is. A version on
# crates.io cannot be replaced, so the only thing left to do is publish the
# rest. `release.yml` publishes through this script, which is what makes
# "re-run failed jobs" finish a release that stopped halfway (#581).
#
# Each `-p NAME` whose VERSION is in the registry's index is dropped, and every
# other argument is passed through as it came. With no crate left it runs
# nothing and succeeds. An answer from the index that is neither the crate's
# entry nor "no such crate" stops it before anything is uploaded.
#
# A release of one crate passes its tag, `happenstance-neon-v1.2.0`, where a
# release of all of them passes the number. Every other `-p` is then dropped
# first, so the workflow names the nine crates once for both (ADR-0119). A tag
# for a crate the command does not name stops it.
#
# INDEX is the sparse index to read, https://index.crates.io by default.
set -euo pipefail

usage="usage: publish-remaining.sh [NAME-v]X.Y.Z cargo publish [flags] -p NAME..."
version="${1:?$usage}"
shift
only=""
case "$version" in
  happenstance*-v[0-9]*)
    only="${version%-v*}"
    version="${version##*-v}"
    ;;
  [0-9]*) ;;
  *)
    echo "$usage" >&2
    exit 2
    ;;
esac
[ "$#" -gt 0 ] || { echo "$usage" >&2; exit 2; }

index="${INDEX:-https://index.crates.io}"
entry="$(mktemp)"
trap 'rm -f "$entry"' EXIT

# Succeeds when the index lists $1 at $version, yanked or not: a yanked version
# is still taken.
is_published() {
  local name="$1" status
  # The index's directory for a name of four characters or more, which every
  # crate here has.
  status="$(curl --silent --show-error --location --retry 3 --max-time 30 \
    --output "$entry" --write-out '%{http_code}' \
    "$index/${name:0:2}/${name:2:2}/$name")" || exit 1
  case "$status" in
    200) grep -qF "\"vers\":\"$version\"" "$entry" ;;
    404) return 1 ;;
    *)
      echo "publish-remaining.sh: the index answered $status for $name" >&2
      exit 1
      ;;
  esac
}

command=()
named=0
remaining=0
while [ "$#" -gt 0 ]; do
  if [ "$1" != "-p" ]; then
    command+=("$1")
    shift
    continue
  fi
  name="${2:?-p needs a crate name}"
  shift 2
  if [ -n "$only" ] && [ "$name" != "$only" ]; then
    continue
  fi
  named=$((named + 1))
  if is_published "$name"; then
    echo "$name $version is already published, skipping it" >&2
  else
    command+=(-p "$name")
    remaining=$((remaining + 1))
  fi
done

# `--package` and `--workspace` name crates this does not read. Without a `-p`
# it would otherwise report a release that published nothing as finished.
if [ "$named" -eq 0 ]; then
  [ -z "$only" ] || echo "publish-remaining.sh: the command does not name $only" >&2
  echo "$usage" >&2
  exit 2
fi

if [ "$remaining" -eq 0 ]; then
  echo "every crate is already published at $version" >&2
  exit 0
fi

"${command[@]}"
