#!/usr/bin/env bash
# Checks that a release tag names the version its crates carry.
#
#   scripts/check-release-tag.sh v1.0.0 happenstance-core happenstance ...
#   scripts/check-release-tag.sh happenstance-neon-v1.2.0 happenstance-core ...
#
# The first form is a release of every crate named after the tag, and each has
# to be at that version. The second is a release of one of them, and only that
# one is looked at (ADR-0119): the others are at numbers of their own. A tag for
# a crate that is not in the list is refused, because nothing would publish it.
#
# METADATA is a file holding `cargo metadata`'s JSON, for the tests. Without it
# the script asks cargo.
set -euo pipefail

usage="usage: check-release-tag.sh [NAME-]vX.Y.Z NAME..."
tag="${1:?$usage}"
shift
[ "$#" -gt 0 ] || { echo "$usage" >&2; exit 2; }

case "$tag" in
  v[0-9]*)
    want="${tag#v}"
    crates=("$@")
    ;;
  happenstance*-v[0-9]*)
    want="${tag##*-v}"
    only="${tag%-v*}"
    crates=()
    for name in "$@"; do
      if [ "$name" = "$only" ]; then crates=("$name"); fi
    done
    if [ "${#crates[@]}" -eq 0 ]; then
      echo "::error::$tag names $only, which is not a published crate" >&2
      exit 1
    fi
    ;;
  *)
    echo "::error::$tag is neither vX.Y.Z nor NAME-vX.Y.Z" >&2
    exit 2
    ;;
esac

if [ -n "${METADATA:-}" ]; then
  meta="$(cat "$METADATA")"
else
  meta="$(cargo metadata --format-version 1 --no-deps --locked)"
fi

for name in "${crates[@]}"; do
  got="$(jq -r --arg c "$name" '.packages[] | select(.name == $c) | .version' <<<"$meta")"
  if [ "$got" != "$want" ]; then
    echo "::error::$name is at '${got:-missing}', the tag says $want" >&2
    exit 1
  fi
done
echo "$tag names the version of ${crates[*]}"
