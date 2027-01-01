#!/usr/bin/env bash
# Checks that a checkout of a release tag holds the source crates.io serves for
# it, so that the week-long run (#559) tests what a user installs.
#
#   soak/published.sh <checkout> <version>
#
# The Worker is built from the tag and not from the registry, because one build
# cannot take `happenstance-core` from both: the harness's other dependencies
# are path dependencies, and the two copies would be two different crates.
set -euo pipefail

tree=$1
version=$2
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

for crate in happenstance-core happenstance-sync happenstance-cloudflare; do
  curl -sSfL --retry 3 --max-time 60 -o "$work/$crate.crate" \
    "https://static.crates.io/crates/$crate/$crate-$version.crate"
  tar -xzf "$work/$crate.crate" -C "$work"
  diff -r "$work/$crate-$version/src" "$tree/crates/$crate/src"
  # cargo rewrites the manifest on publish, and keeps the one it was given.
  diff "$work/$crate-$version/Cargo.toml.orig" "$tree/crates/$crate/Cargo.toml"
  echo "$crate $version is the published source"
done
