# 559: a week on one deployed Durable Object

**Goal.** Run the published `1.0.0-rc.1` on one deployed object for seven days, and prove that every
acknowledged event is there once, in order. The decision is ADR-0133.

**Where.** `harness/workerd`, which already builds a Worker over the adapter and deploys it. The Rust half is a
thin route (`src/soak.rs`, `src/object/soaking.rs`). The schedule, the ledger and the judge are JavaScript
(`soak/`), because they run on a GitHub runner and must not share code with what they judge.

**Signatures.**

- `soak::append(&CloudflareEventStore, &Batch<'_>) -> Result<Appended, CostError>`; `Batch` borrows its text from
  the request, `Appended` is `Landed(SequencePosition) | Violated | Full`.
- `soak::page(&CloudflareEventStore, &Window) -> Result<String, CostError>`
- `soak::count(&CloudflareEventStore, Query) -> Result<usize, CostError>`

**Errors.** `read_cost::CostError`, unchanged: the same five things can fail.

**Invariants.**

- The object refuses to grow past `MAX_POSITION`, whatever the runner asks.
- The runner writes a batch to its ledger before it sends it, so a batch whose answer never came is known to be in
  doubt rather than forgotten.

**Tests.** The judge against a lost, a duplicated, a reordered, a torn, an altered and a foreign event; a whole
short run on local `workerd`; a guard that must refuse; an answer that never arrives; the row ceiling.

**Decisions for the owner.** All of it: the PR is not merged or deployed before the owner has read it.
