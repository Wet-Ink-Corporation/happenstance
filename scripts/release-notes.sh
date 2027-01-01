#!/usr/bin/env bash
# Prints the GitHub release notes for one tag: that version's section of
# CHANGELOG.md, without its heading, and a footer.
#
#   scripts/release-notes.sh v0.5.1 [CHANGELOG.md] > notes.md
#   scripts/release-notes.sh happenstance-neon-v1.2.0 [CHANGELOG.md] > notes.md
#
# The first form is a release of every crate under one number, whose section is
# headed `## [0.5.1]`. The second is a release of one crate, which is how they
# version after 1.0.0 (ADR-0119), and its section is headed
# `## [happenstance-neon 1.2.0]`.
#
# `release.yml` runs it to write the body of the GitHub release it creates
# after publishing, and the same script backfills a tag that has none. One
# definition, so a backfilled release and a new one read alike.
#
# It fails, printing nothing to stdout, when the changelog has no
# heading for the tag or the section under it is empty: a release
# whose notes say nothing is worse than a release job that goes red.
set -euo pipefail

tag="${1:?usage: release-notes.sh [NAME-]vX.Y.Z [CHANGELOG.md]}"
changelog="${2:-CHANGELOG.md}"

# A crate's name cannot hold `-v` followed by a digit here, so the last `-v`
# is where the version starts.
case "$tag" in
  v[0-9]*) section="${tag#v}" ;;
  happenstance*-v[0-9]*) section="${tag%-v*} ${tag##*-v}" ;;
  *)
    echo "release-notes.sh: '${tag}' is neither vX.Y.Z nor NAME-vX.Y.Z" >&2
    exit 2
    ;;
esac

# From the line after `## [section]` up to, not including, the next `## [`,
# with the blank lines at either end trimmed. `index(...) == 1` matches the
# heading literally, so the dots in a version are not regex wildcards and
# `0.5.1` does not also match `0.5.10`'s heading (the `]` closes the name).
# Plain POSIX awk, no `tac`, so it runs on a macOS checkout as it does in CI.
body="$(awk -v heading="## [${section}]" '
  index($0, heading) == 1 { found = 1; next }
  found && /^## \[/ { exit }
  found { lines[++n] = $0; if ($0 ~ /[^[:space:]]/) { if (!first) first = n; last = n } }
  END { for (i = first; first && i <= last; i++) print lines[i] }
' "$changelog")"

if [ -z "$body" ]; then
  echo "release-notes.sh: no '## [${section}]' section with content in ${changelog}" >&2
  exit 1
fi

printf '%s\n\n---\n\n' "$body"
case "$section" in
  *' '*) printf 'This release is one crate, `%s`. The others are released on their own tags. ' "${section% *}" ;;
  *) printf 'Every crate in this release is published to crates.io under the same number. ' ;;
esac
printf 'The whole history is in [`CHANGELOG.md`](https://github.com/Wet-Ink-Corporation/happenstance/blob/%s/CHANGELOG.md).\n' "$tag"
