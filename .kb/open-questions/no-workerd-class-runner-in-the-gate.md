---
id: kb-open-question-workerd-runner-absent-001
title: The gate executes every Cloudflare rule on a shim, and nothing owns the runner it is not
kind: open_question
status: superseded
authority_tier: note
summary: >-
  Phase 9 runs the whole conformance suite against a real Durable Object SqlStorage mapping on
  wasm32-unknown-unknown, under wasm-bindgen-test-runner over Node against a node:sqlite-backed
  DurableObjectState shim shipped in crates/happenstance-cloudflare/src/host.rs, inside one
  cargo xtask ci. A workerd-class runner inside the gate was considered and is not rejected on
  merit — it is an escalated blocking finding: workerd is an external binary with no
  Windows-native story, versioned by a Node lockfile this repository does not own, where every
  other gate tool is either rustup-pinned or cargo installed from Cargo.lock. What is true today
  is that the harness proves the mapping and proves nothing about the platform: no isolate, no
  eviction, no hibernation, no I/O gate, no event loop re-entering the object mid-await, and none
  of the platform's own storage ceilings. Three consequences are already observed rather than
  feared. ADR-0023 states the exclusion list in its own body rather than leaving it to be
  discovered. WF-11's memory-ceiling falsifier could not be made to fire at all — a Node
  isolate has no per-isolate memory cap, which is exactly the property the falsifier needs, so
  the verdict is that the condition is not constructible on this runtime. And ADR-0052's two
  query-partition constants were adopted unchanged by happenstance-cloudflare because no
  measurement locates the wall for SQL text inside a Durable Object isolate, so a narrower
  width would be invented rather than measured. What is not decided is
  whether a workerd-class runner ever enters cargo xtask ci, what it would cost the gate's
  single-command property to admit one, and what stays unproven for as long as it does not.
  Forced by the next clause that needs a platform behaviour rather than a storage behaviour, and
  by phase 12, where first publish turns "conformant on Cloudflare" into a promise.
  Resolved 2026-09-29 by kb-decision-0066, on the owner's decision: a workerd-class runner does not
  enter cargo xtask ci. It lands before 1.0 as a sibling CI job shaped like live-postgres and
  live-neon, and building it is phase 17's work. happenstance-cloudflare's 1.0 claim is conformance on
  the real runtime. The SQL-text wall and ADR-0052's partition widths are measured on workerd before
  they are promised. Sub-questions 2 and 4 go to phase 17 with the job, and sub-question 3 goes to
  phase 13.
depends_on: []
related:
  - kb-decision-0010
  - kb-decision-0016
  - kb-decision-0023
  - kb-decision-0052
  - kb-reference-wf-11-memory-ceiling-verdict-001
  - kb-open-question-human-readable-encoding-limits-001
  - kb-open-question-cloudflare-feature-gate-001
  - kb-decision-0066
source_paths:
  - .kb/_intake/0023-the-sqlstorage-mapping-and-the-off-tokio-harness.md
  - .kb/_intake/wf-11-human-readable-encoding-measured-on-this-runtime.md
  - .kb/_intake/remediation-2026-09-04-briefs/query-partition-public-surface.md
  - references/adr/0023-the-sqlstorage-mapping-and-the-off-tokio-harness.md
  - crates/happenstance-cloudflare/src/host.rs
  - crates/happenstance-cloudflare/tests/wf11_memory_ceiling.rs
  - xtask/src/proof.rs
  - .github/workflows/ci.yml
  - runbook/README.md
  - runbook/phases/17-breaking-window.md
last_reviewed: 2026-09-29
---

# The gate executes every Cloudflare rule on a shim, and nothing owns the runner it is not

## What is true today

`happenstance-cloudflare`'s conformance suite — the full `event_store_conformance!`
suite, the fixture-contract cases, and the four `!Send` probes — executes on
`wasm32-unknown-unknown` under `wasm-bindgen-test-runner`, against a `node:sqlite`-backed
`DurableObjectState` shim shipped in `crates/happenstance-cloudflare/src/host.rs`. One
row in `xtask/src/proof.rs`'s executed-target registry drives it, inside one
`cargo xtask ci`. This is a finding rather than a choice: what the runbook queued —
*"the `SqlStorage` mapping and the `workerd` harness (`vitest-pool-workers` as its own
CI job)"* — was reconciled against the initiative's AC-004, which requires the run to
be in the same run as the rest of the gate, and a separate CI job cannot satisfy that.

A `workerd`-class runner inside `cargo xtask ci` was the shape the queue row assumed,
and ADR-0023 records that it is **not rejected on merit**. It is an escalated blocking
finding: `workerd` is an external binary with no Windows-native story, versioned by a
Node lockfile this repository does not own, where every other gate tool this project
carries is either `rustup`-pinned or `cargo install`ed from `Cargo.lock`.

What the shim-based harness does not prove is stated in ADR-0023's own body rather than
left to be discovered: no isolate, no eviction, no hibernation, no I/O gate, no event
loop re-entering the object mid-`await`, and none of the platform's own storage
ceilings. Three consequences of that gap are already observed, not merely predicted.
First, ADR-0023 itself states the exclusion list as a scope note in its decision body.
Second, WF-11's memory-ceiling falsifier was fired at directly and could not be made to
land: the staircase asked the host for 2,047 pages and was granted every one, taking
linear memory to 142,147,584 bytes — past Cloudflare's own documented 128 MiB
per-isolate limit — refusing nothing, because a Node isolate has no per-isolate memory
cap. `kb-reference-wf-11-memory-ceiling-verdict-001` records the verdict: the condition
this falsifier needs is not constructible on the runtime that was supposed to supply
it, and that is a second, independent consequence of the same absent runner rather than
a new problem.

Third, the absent runner is what stopped `happenstance-cloudflare` declaring *narrower*
query widths than its SQLite sibling. `kb-decision-0052` froze two public partition
constants on `SqliteEventStore` — an arm width and a bound-parameter budget — and
`happenstance-cloudflare` publishes the same pair, on the argument that both are
properties of the SQLite underneath a Durable Object's storage rather than of either
adapter. Whether a Durable Object's isolate deserves smaller numbers is a real question
with no answer available here, and for exactly WF-11's reason: the same run that granted
2,047 pages locates no wall for SQL *text* either, so a smaller width would be invented
rather than measured. What the lane did instead was bound the *merge* — residency is one
page plus one chunk rather than `chunks × page` — which is free and needs no number. So
the width question is parked against this atom rather than against ADR-0052, and it is a
third instance of the same absence rather than a new one. It stops being free at
`0.2.0`, when both numbers become promises on a published surface.

## What is not decided

Whether a `workerd`-class runner ever enters `cargo xtask ci`, in any shape — a gated
step, a separate mandatory job, or something else. What it would cost the gate's
single-command property to admit one. And, for as long as it does not, which specific
platform-shaped clauses stay unproven by a green gate — the list ADR-0023 already
names is a floor, not a ceiling, and the next clause that needs a platform behaviour
rather than a storage behaviour will hit it again.

## What forces it

Phase 12, where first publish turns "conformant on Cloudflare" from an internal working
assumption into a claim made to a consumer. Sooner than that: the next fixture-contract
or wire-format clause that depends on isolate-level behaviour — memory ceilings,
eviction, hibernation — rather than on `SqlStorage`'s own shape, since that clause
cannot be discharged by this harness at all.

## Ordered sub-questions

1. Does a `workerd`-class runner belong in the mandatory gate, a probed step with a
   compensating mandatory assertion, or a separate CI job accepted as a claim about CI
   rather than about the gate — reopening the alternative ADR-0023 rejected, now with
   the cost measured rather than feared?
2. If no runner is ever admitted, does the exclusion list ADR-0023 states become a
   living clause-tagged inventory — so a reader can ask "is clause X proven here" —
   rather than a paragraph in one decision's body?
3. Does WF-11's finding that the memory-ceiling condition is unreachable on this
   runtime change what `replication-identity-and-ingest` (HS-P0017) is obligated to
   assume about a forwarding peer's actual ceiling?
4. Would a `workerd`-class runner locate a wall for SQL text inside a Durable Object
   isolate — and if it does, do `happenstance-cloudflare`'s declared query widths move
   below the sibling's, splitting a pair `kb-decision-0052` left identical? The window
   closes at `0.2.0`, after which lowering either number is a break no signature change
   announces.

## Closed — 2026-09-29

`kb-decision-0066`, the 1.0 charter, answers sub-question 1 on the owner's decision of 2026-09-29,
and phase 17 builds what it decides.

1. **A separate CI job, and it lands before 1.0.** ADR-0023's objection was that a separate job
   cannot satisfy "in the same run as the rest of the gate". That objection now has a precedent
   against it in this repository. `live-postgres` and `live-neon` are sibling jobs, "never a step
   inside" the gate (`.github/workflows/ci.yml:344-357`, `:923-924`), and they carry each database
   adapter's conformance claim. A `workerd` job takes the same shape. `cargo xtask ci` keeps its
   single-command, Windows-capable, Node-free property. And "conformant on Cloudflare" becomes a
   claim about the real runtime rather than about the `node:sqlite` shim, which is what the charter
   promises for `happenstance-cloudflare` at 1.0.
2. **Narrowed, not answered.** Once the job exists, ADR-0023's exclusion list turns into a
   different question: which of those exclusions does the job actually exercise? Phase 17 builds
   the job, so phase 17 owns stating which of them it discharges. Until then the list stays a floor.
3. **Not answered here.** Whether WF-11's unconstructible memory ceiling changes what replication
   may assume about a forwarding peer is a replication question, and phase 13 owns it.
4. **Decided in principle, measured in phase 17.** The SQL-text wall and ADR-0052's two partition
   widths are measured on `workerd` before 1.0 promises them. If the measurement finds a narrower
   wall, `happenstance-cloudflare`'s constants move while the crate is still `0.x`, which is the only
   window in which lowering them is not a silent break.

One false line followed from this atom's first paragraph. `runbook/README.md:90` gave phase 9's
proof artefact as "every rule green under `workerd`", but the rules run against the `node:sqlite`
shim; phase 16 corrected the line. Closed by hand in phase 16.
No accepted decision was edited.
