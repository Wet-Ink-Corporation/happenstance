#!/usr/bin/env bash
# Opens one issue for each advisory in a `cargo deny` report that has none open.
#
#   cargo deny --format json check advisories 2> report.json
#   scripts/advisory-issues.sh report.json
#
# The weekly `advisories` job in `ci.yml` runs it. The gate checks advisories
# only on a change to the dependencies (`xtask/src/advisories.rs`), so without
# this an advisory against an unchanged tree would show only as a red run on
# the Actions page (#611).
#
# An open issue whose title names the advisory counts, whoever wrote it, so a
# second run files nothing new. An advisory `deny.toml` ignores is not in the
# report as an error, and files nothing.
#
# Needs `jq` and `gh`, with GH_TOKEN and GH_REPO set.
set -euo pipefail

report="${1:?usage: advisory-issues.sh REPORT.json}"

# One line per finding: the text to look for, a tab, the title to file under.
# A yanked crate has no advisory id, so its name and version stand in for one.
# `fromjson?` skips any line of the report that is not JSON.
findings="$(jq -Rr '
  fromjson? | select(.type == "diagnostic" and .fields.severity == "error") | .fields
  | (.graphs[0].Krate // {}) as $crate
  | if .advisory.id then
      [.advisory.id, "\(.advisory.id): \(.advisory.title) (\(.advisory.package))"]
    else
      ["\($crate.name // "a crate") \($crate.version // "")",
       "cargo deny: \($crate.name // "a crate") \($crate.version // "") — \(.message)"]
    end
  | @tsv
' "$report" | sort -u)"

if [ -z "$findings" ]; then
  echo "no advisory in ${report}; nothing to file"
  exit 0
fi

while IFS=$'\t' read -r key title; do
  open="$(gh issue list --state open --limit 100 --search "\"${key}\" in:title" \
    --json number,title --jq "[.[] | select(.title | contains(\"${key}\"))][0].number // empty")"
  if [ -n "$open" ]; then
    echo "${key}: already open as #${open}"
    continue
  fi
  gh issue create --title "$title" \
    --label "status:needs-triage" --label "area:ci" --label "source:afk" \
    --body "The weekly \`advisories\` job found this in \`main\`'s dependencies: ${GITHUB_SERVER_URL:-https://github.com}/${GH_REPO}/actions/runs/${GITHUB_RUN_ID:-0}

It does not block a pull request that leaves the dependencies alone. It does block one that changes a manifest, \`Cargo.lock\` or \`deny.toml\`, and so the next release.

Either move to a version without it, or add an \`ignore\` entry in \`deny.toml\` that names this issue and says why."
done <<<"$findings"
